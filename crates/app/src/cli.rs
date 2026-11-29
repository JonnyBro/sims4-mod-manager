//! Commands that run without a window.

use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Parser, Subcommand};
use rust_i18n::t;
use s4mm_core::game::Source;
use s4mm_core::mods::{ModKind, PackageKind, Problem};
use s4mm_core::profiles::Action;
use s4mm_core::{AppPaths, Games, Settings};

#[derive(Parser)]
#[command(
	name = "sims4-mod-manager",
	version,
	about = "Install and manage The Sims 4 mods"
)]
pub struct Cli {
	/// Archives, folders or mod files to install in the open window.
	pub files: Vec<PathBuf>,
	#[command(subcommand)]
	pub command: Option<Command>,
}

#[derive(Subcommand)]
pub enum Command {
	/// Found game folders, the current one first.
	Games,
	/// Mods of the current game, or of the user folder given.
	List {
		/// The game's user folder or its Mods folder.
		folder: Option<PathBuf>,
		/// Show only files the game will not load.
		#[arg(long)]
		problems: bool,
	},
	/// Profiles of the current game: lists them, or switches to or creates the one named.
	Profile {
		#[command(subcommand)]
		action: Option<ProfileCommand>,
	},
	/// Turned-on mods of the current game that clash with each other.
	Conflicts {
		/// Also list overlaps whose copies are most likely the same, and those inside one folder.
		#[arg(long)]
		all: bool,
	},
	/// Installs archives, folders or mod files into the current game.
	Install {
		#[arg(required = true)]
		sources: Vec<PathBuf>,
	},
}

#[derive(Subcommand)]
pub enum ProfileCommand {
	Switch { name: String },
	Create { name: String },
}

pub fn run(command: Command) -> ExitCode {
	let paths = AppPaths::detect().and_then(|p| p.ensure_exist().map(|()| p));
	let settings = paths
		.as_ref()
		.ok()
		.and_then(|paths| Settings::load(paths).ok())
		.unwrap_or_default();
	rust_i18n::set_locale(settings.language.locale());
	match command {
		Command::Games => games(&settings),
		Command::List { folder, problems } => list(&settings, folder, problems),
		Command::Install { sources } => install(&settings, &sources),
		Command::Conflicts { all } => conflicts(&settings, all),
		Command::Profile { action } => match paths {
			Ok(paths) => profile(&paths, &settings, action),
			Err(e) => {
				eprintln!("{e}");
				ExitCode::FAILURE
			}
		},
	}
}

fn profile(paths: &AppPaths, settings: &Settings, action: Option<ProfileCommand>) -> ExitCode {
	let Some(game) = Games::scan(settings).current(settings.current_game.as_deref()) else {
		eprintln!("{}", t!("cli.no_games"));
		return ExitCode::FAILURE;
	};
	let action = match action {
		None => Action::Load,
		Some(ProfileCommand::Switch { name }) => Action::Switch(name),
		Some(ProfileCommand::Create { name }) => Action::Create(name),
	};
	match s4mm_core::profiles::run(paths, &game.user_dir, action) {
		Ok((profiles, errors)) => {
			for (name, profile) in &profiles.profiles {
				let mark = if *name == profiles.active { "*" } else { " " };
				println!(
					"{mark} {name}  ({})",
					t!("cli.profile_off", n = profile.disabled.len())
				);
			}
			for error in &errors {
				eprintln!("{error}");
			}
			if errors.is_empty() {
				ExitCode::SUCCESS
			} else {
				ExitCode::FAILURE
			}
		}
		Err(e) => {
			eprintln!("{e}");
			ExitCode::FAILURE
		}
	}
}

fn conflicts(settings: &Settings, all: bool) -> ExitCode {
	let Some(game) = Games::scan(settings).current(settings.current_game.as_deref()) else {
		eprintln!("{}", t!("cli.no_games"));
		return ExitCode::FAILURE;
	};
	let mods_dir = game.mods_dir();
	let list = match s4mm_core::mods::scan(&mods_dir) {
		Ok(list) => list,
		Err(e) => {
			eprintln!("{}: {e}", mods_dir.display());
			return ExitCode::FAILURE;
		}
	};
	let report = s4mm_core::conflicts::find(&mods_dir, &list);
	for clash in &report.scripts {
		println!("{}", t!("cli.conflict_script", module = clash.module));
		for file in &clash.files {
			println!("    {}", file.display());
		}
	}
	for dupe in &report.duplicates {
		println!("{}", t!("cli.conflict_copies", n = dupe.files.len()));
		for file in &dupe.files {
			println!("    {}", file.display());
		}
	}
	let mut hidden = 0;
	for overlap in &report.overlaps {
		if (overlap.same_size || overlap.same_folder) && !all {
			hidden += 1;
			continue;
		}
		println!("{}", t!("cli.conflict_shared", n = overlap.resources));
		for file in &overlap.files {
			println!("    {}", file.display());
		}
	}
	println!(
		"{}",
		t!(
			"cli.conflict_summary",
			scripts = report.scripts.len(),
			copies = report.duplicates.len(),
			shared = report.overlaps.len() - hidden,
			hidden = hidden
		)
	);
	ExitCode::SUCCESS
}

fn install(settings: &Settings, sources: &[PathBuf]) -> ExitCode {
	let Some(game) = Games::scan(settings).current(settings.current_game.as_deref()) else {
		eprintln!("{}", t!("cli.no_games"));
		return ExitCode::FAILURE;
	};
	let mut failed = false;
	for source in sources {
		let work = match tempfile::tempdir() {
			Ok(work) => work,
			Err(e) => {
				eprintln!("{e}");
				return ExitCode::FAILURE;
			}
		};
		let mut log = |line: String| println!("  {line}");
		match s4mm_core::install::install(&game.mods_dir(), source, work.path(), &mut log, &|| {
			false
		}) {
			Ok(report) => println!(
				"{}",
				t!(
					"cli.installed",
					name = source.display(),
					added = report.installed.len(),
					updated = report.replaced.len(),
					same = report.unchanged
				)
			),
			Err(e) => {
				failed = true;
				eprintln!("{}: {e}", source.display());
			}
		}
	}
	if failed {
		ExitCode::FAILURE
	} else {
		ExitCode::SUCCESS
	}
}

fn games(settings: &Settings) -> ExitCode {
	let games = Games::scan(settings);
	let current = games.current(settings.current_game.as_deref());
	if games.found.is_empty() {
		eprintln!("{}", t!("cli.no_games"));
		return ExitCode::FAILURE;
	}
	for game in &games.found {
		let mark = if current.as_ref() == Some(game) {
			"*"
		} else {
			" "
		};
		let source = match &game.source {
			Source::Steam { library } => t!("game.steam", library = library.display()),
			Source::Wine { prefix } => t!("game.wine", prefix = prefix.display()),
			Source::Custom => t!("game.custom"),
		};
		let version = game.version.as_deref().unwrap_or("?");
		println!("{mark} {}", game.user_dir.display());
		println!("    {source}, {}", t!("cli.version", version = version));
	}
	ExitCode::SUCCESS
}

fn list(settings: &Settings, folder: Option<PathBuf>, only_problems: bool) -> ExitCode {
	let user_dir = match folder {
		Some(folder) => s4mm_core::game::user_dir_of(&folder),
		None => match Games::scan(settings).current(settings.current_game.as_deref()) {
			Some(game) => game.user_dir,
			None => {
				eprintln!("{}", t!("cli.no_games"));
				return ExitCode::FAILURE;
			}
		},
	};
	let list = match s4mm_core::mods::scan(&user_dir.join("Mods")) {
		Ok(list) => list,
		Err(e) => {
			eprintln!("{}: {e}", user_dir.join("Mods").display());
			return ExitCode::FAILURE;
		}
	};
	for m in &list.mods {
		let problems: Vec<_> = m.files.iter().filter(|f| f.problem.is_some()).collect();
		if only_problems && problems.is_empty() {
			continue;
		}
		let folder = if m.folder.as_os_str().is_empty() {
			String::new()
		} else {
			format!("  ({})", m.folder.display())
		};
		println!(
			"{}{folder}  [{}, {}]",
			m.name,
			kind_label(m.kind()),
			t!("cli.files", n = m.files.len())
		);
		for file in problems {
			if let Some(problem) = &file.problem {
				println!("    {}: {}", file.path.display(), problem_text(problem));
			}
		}
	}
	println!(
		"{}",
		t!(
			"cli.summary",
			mods = list.mods.len(),
			files = list.files(),
			problems = list.problems()
		)
	);
	ExitCode::SUCCESS
}

pub fn kind_label(kind: ModKind) -> String {
	match kind {
		ModKind::Script => t!("kind.script"),
		ModKind::Mixed => t!("kind.mixed"),
		ModKind::Package(PackageKind::Cas) => t!("kind.cas"),
		ModKind::Package(PackageKind::Objects) => t!("kind.objects"),
		ModKind::Package(PackageKind::Animations) => t!("kind.animations"),
		ModKind::Package(PackageKind::Other) => t!("kind.other"),
		ModKind::Package(PackageKind::Empty) => t!("kind.empty"),
	}
	.into_owned()
}

pub fn problem_text(problem: &Problem) -> String {
	match problem {
		Problem::TooDeep { depth, max } => t!("problem.too_deep", depth = depth, max = max),
		Problem::Broken(error) => t!("problem.broken", error = error),
	}
	.into_owned()
}
