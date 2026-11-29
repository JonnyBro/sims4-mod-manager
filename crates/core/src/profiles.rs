//! Named sets of turned-off mods, one list per game.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use rust_i18n::t;
use serde::{Deserialize, Serialize};

use crate::mods::{self, ModList};
use crate::paths::AppPaths;

#[derive(Debug, thiserror::Error)]
pub enum Error {
	#[error("{}", t!("err.io", path = .path.display(), source = .source))]
	Io {
		path: PathBuf,
		#[source]
		source: std::io::Error,
	},
	#[error("{}", t!("profile.parse", path = .path.display(), error = .error))]
	Parse { path: PathBuf, error: String },
	#[error("{}", t!("profile.empty_name"))]
	EmptyName,
	#[error("{}", t!("profile.exists", name = .0))]
	Exists(String),
	#[error("{}", t!("profile.missing", name = .0))]
	Missing(String),
	#[error("{}", t!("profile.last"))]
	Last,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Profile {
	/// Paths relative to Mods, without the disabled suffix.
	pub disabled: BTreeSet<PathBuf>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct GameProfiles {
	pub active: String,
	pub profiles: BTreeMap<String, Profile>,
}

/// Every game's profiles, keyed by the game's user folder.
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct Store {
	games: BTreeMap<String, GameProfiles>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
	Load,
	Switch(String),
	/// A new profile from the current state of the Mods folder, made active.
	Create(String),
	Rename {
		from: String,
		to: String,
	},
	/// Deleting the active profile switches to another one first.
	Delete(String),
}

/// Runs `action` for the game in `user_dir`; also returns messages for files that could not be renamed.
pub fn run(
	paths: &AppPaths,
	user_dir: &Path,
	action: Action,
) -> Result<(GameProfiles, Vec<String>), Error> {
	let file = paths.data_dir().join("profiles.json");
	let mut store = load(&file)?;
	let key = user_dir.display().to_string();
	let mods_dir = user_dir.join("Mods");
	let current = mods::scan(&mods_dir).unwrap_or_default();
	let game = store.games.entry(key).or_default();
	if game.profiles.is_empty() {
		let name = t!("profile.default").into_owned();
		game.profiles.insert(name.clone(), snapshot(&current));
		game.active = name;
	}
	if !game.profiles.contains_key(&game.active) {
		game.active = game.profiles.keys().next().cloned().unwrap_or_default();
	}
	let mut errors = Vec::new();
	match action {
		Action::Load => {}
		Action::Switch(name) => {
			errors = switch(game, &mods_dir, &current, &name)?;
		}
		Action::Create(name) => {
			let name = valid_name(game, &name)?;
			let state = snapshot(&current);
			game.profiles.insert(game.active.clone(), state.clone());
			game.profiles.insert(name.clone(), state);
			game.active = name;
		}
		Action::Rename { from, to } => {
			if from != to.trim() {
				let to = valid_name(game, &to)?;
				let profile = game
					.profiles
					.remove(&from)
					.ok_or_else(|| Error::Missing(from.clone()))?;
				game.profiles.insert(to.clone(), profile);
				if game.active == from {
					game.active = to;
				}
			}
		}
		Action::Delete(name) => {
			if !game.profiles.contains_key(&name) {
				return Err(Error::Missing(name));
			}
			if game.profiles.len() == 1 {
				return Err(Error::Last);
			}
			if game.active == name {
				let other = game
					.profiles
					.keys()
					.find(|k| **k != name)
					.cloned()
					.unwrap_or_default();
				errors = switch(game, &mods_dir, &current, &other)?;
			}
			game.profiles.remove(&name);
		}
	}
	let result = game.clone();
	save(&file, &store)?;
	Ok((result, errors))
}

fn valid_name(game: &GameProfiles, name: &str) -> Result<String, Error> {
	let name = name.trim();
	if name.is_empty() {
		return Err(Error::EmptyName);
	}
	if game.profiles.contains_key(name) {
		return Err(Error::Exists(name.to_owned()));
	}
	Ok(name.to_owned())
}

/// Keeps what is on disk in the active profile, then renames files for `name`.
fn switch(
	game: &mut GameProfiles,
	mods_dir: &Path,
	current: &ModList,
	name: &str,
) -> Result<Vec<String>, Error> {
	let target = game
		.profiles
		.get(name)
		.cloned()
		.ok_or_else(|| Error::Missing(name.to_owned()))?;
	game.profiles.insert(game.active.clone(), snapshot(current));
	game.active = name.to_owned();
	let (enable, disable) = plan(current, &target);
	let mut errors = mods::set_enabled(mods_dir, &enable, true);
	errors.extend(mods::set_enabled(mods_dir, &disable, false));
	Ok(errors)
}

pub fn snapshot(list: &ModList) -> Profile {
	Profile {
		disabled: list
			.mods
			.iter()
			.flat_map(|m| &m.files)
			.filter(|f| !f.enabled)
			.map(|f| mods::active_path(&f.path))
			.collect(),
	}
}

/// Files on disk to turn on and to turn off so the folder matches `profile`.
pub fn plan(list: &ModList, profile: &Profile) -> (Vec<PathBuf>, Vec<PathBuf>) {
	let mut enable = Vec::new();
	let mut disable = Vec::new();
	for file in list.mods.iter().flat_map(|m| &m.files) {
		let wanted_off = profile.disabled.contains(&mods::active_path(&file.path));
		if wanted_off && file.enabled {
			disable.push(file.path.clone());
		} else if !wanted_off && !file.enabled {
			enable.push(file.path.clone());
		}
	}
	(enable, disable)
}

fn load(file: &Path) -> Result<Store, Error> {
	match std::fs::read(file) {
		Ok(bytes) => serde_json::from_slice(&bytes).map_err(|e| Error::Parse {
			path: file.to_path_buf(),
			error: e.to_string(),
		}),
		Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Store::default()),
		Err(source) => Err(Error::Io {
			path: file.to_path_buf(),
			source,
		}),
	}
}

/// Written to a temporary file first, so a crash never leaves half a file.
fn save(file: &Path, store: &Store) -> Result<(), Error> {
	let io = |source| Error::Io {
		path: file.to_path_buf(),
		source,
	};
	let bytes = serde_json::to_vec_pretty(store).map_err(|e| io(std::io::Error::other(e)))?;
	let tmp = file.with_extension("json.tmp");
	std::fs::write(&tmp, bytes).map_err(io)?;
	std::fs::rename(&tmp, file).map_err(io)
}

#[cfg(test)]
mod tests {
	use super::*;

	fn setup() -> (tempfile::TempDir, AppPaths, PathBuf) {
		let root = tempfile::tempdir().unwrap();
		let paths = AppPaths::under(root.path().join("app"));
		paths.ensure_exist().unwrap();
		let user_dir = root.path().join("The Sims 4");
		for file in [
			"Mods/a.package",
			"Mods/b.package",
			"Mods/c.ts4script.disabled",
		] {
			let path = user_dir.join(file);
			std::fs::create_dir_all(path.parent().unwrap()).unwrap();
			std::fs::write(path, b"x").unwrap();
		}
		(root, paths, user_dir)
	}

	fn on(user_dir: &Path, name: &str) -> bool {
		user_dir.join("Mods").join(name).exists()
	}

	#[test]
	fn switching_keeps_each_profiles_state() {
		let (_root, paths, user_dir) = setup();
		let (game, _) = run(&paths, &user_dir, Action::Load).unwrap();
		assert_eq!(game.profiles.len(), 1);
		let main = game.active.clone();
		assert_eq!(
			game.profiles[&main].disabled,
			BTreeSet::from([PathBuf::from("c.ts4script")])
		);

		run(&paths, &user_dir, Action::Create("Builds".into())).unwrap();
		mods::set_enabled(&user_dir.join("Mods"), &[PathBuf::from("a.package")], false);
		mods::set_enabled(
			&user_dir.join("Mods"),
			&[PathBuf::from("c.ts4script.disabled")],
			true,
		);

		let (game, errors) = run(&paths, &user_dir, Action::Switch(main.clone())).unwrap();
		assert!(errors.is_empty(), "{errors:?}");
		assert_eq!(game.active, main);
		assert!(on(&user_dir, "a.package"));
		assert!(on(&user_dir, "c.ts4script.disabled"));

		run(&paths, &user_dir, Action::Switch("Builds".into())).unwrap();
		assert!(on(&user_dir, "a.package.disabled"));
		assert!(on(&user_dir, "c.ts4script"));
		assert!(on(&user_dir, "b.package"));
	}

	#[test]
	fn names_and_deleting() {
		let (_root, paths, user_dir) = setup();
		let (game, _) = run(&paths, &user_dir, Action::Load).unwrap();
		let main = game.active.clone();
		assert!(matches!(
			run(&paths, &user_dir, Action::Create("  ".into())),
			Err(Error::EmptyName)
		));
		assert!(matches!(
			run(&paths, &user_dir, Action::Delete(main.clone())),
			Err(Error::Last)
		));
		run(&paths, &user_dir, Action::Create("Second".into())).unwrap();
		assert!(matches!(
			run(&paths, &user_dir, Action::Create(main.clone())),
			Err(Error::Exists(_))
		));
		let (game, _) = run(
			&paths,
			&user_dir,
			Action::Rename {
				from: "Second".into(),
				to: "Story".into(),
			},
		)
		.unwrap();
		assert_eq!(game.active, "Story");
		let (game, _) = run(&paths, &user_dir, Action::Delete("Story".into())).unwrap();
		assert_eq!(game.active, main);
		assert_eq!(game.profiles.len(), 1);
	}
}
