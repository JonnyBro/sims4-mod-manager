//! State every page shares: engine, settings, the game, its mods, tasks.

use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui_kit::*;
use s4mm_core::conflicts::Report as ConflictReport;
use s4mm_core::engine::{RequestId, TaskId, TaskSnapshot, TaskState};
use s4mm_core::installed::{Record as InstalledRecord, Source};
use s4mm_core::library::{Action as LibraryAction, Snapshot};
use s4mm_core::maintenance::{Action as GameAction, GameState};
use s4mm_core::mods::ModList;
use s4mm_core::profiles::{Action, GameProfiles};
use s4mm_core::{AppPaths, Command, Engine, Event, Game, Games, Settings};

use crate::ui_state::{SideTab, UiState};

const MAX_LOG_LINES: usize = 50_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Severity {
	Normal,
	Warning,
	Error,
}

#[derive(Debug, Clone)]
pub struct LogLine {
	pub text: SharedString,
	pub severity: Severity,
}

impl LogLine {
	pub fn new(text: String) -> Self {
		Self {
			severity: severity_of(&text),
			text: text.into(),
		}
	}
}

fn severity_of(line: &str) -> Severity {
	let text = line.trim_start().to_uppercase();
	if ["ERROR", "ОШИБКА", "FATAL"]
		.iter()
		.any(|p| text.starts_with(p))
	{
		Severity::Error
	} else if ["WARNING", "ВНИМАНИЕ"].iter().any(|p| text.starts_with(p)) {
		Severity::Warning
	} else {
		Severity::Normal
	}
}

pub struct TaskView {
	pub snapshot: TaskSnapshot,
	pub log: Vec<LogLine>,
	started: Instant,
}

/// An engine event that only the pages know what to do with.
pub struct EngineEvent(pub Event);

/// A mod tied to a site, for the CurseForge page.
#[derive(Debug, Clone)]
pub struct SiteMod {
	pub name: String,
	pub version: String,
	pub mod_id: u64,
	/// 0 when the mod was tied by hand and the installed file is not known.
	pub file_id: u64,
	pub files: usize,
}

pub struct TaskFinished {
	pub snapshot: TaskSnapshot,
	pub took: Duration,
}

/// The last conflict check; a new check keeps the old result on screen until it ends.
pub enum Conflicts {
	NotChecked,
	Checking,
	Ready(Arc<ConflictReport>),
	Failed(String),
}

/// The scan of the current game's Mods folder.
pub enum Mods {
	None,
	Scanning,
	Ready(Arc<ModList>),
	Failed(String),
}

pub struct Model {
	pub engine: Rc<Engine>,
	pub paths: AppPaths,
	pub settings: Settings,
	pub games: Arc<Games>,
	pub games_loaded: bool,
	pub game: Option<Game>,
	pub mods: Mods,
	pub profiles: Option<Arc<GameProfiles>>,
	/// Mods of the current game that came from a site, when it has no library.
	pub installed: Arc<Vec<InstalledRecord>>,
	/// The current game's mod library; `None` until loaded or when there is none.
	pub library: Option<Arc<Snapshot>>,
	pub library_loaded: bool,
	/// Files the browser should download for CurseForge mods that allow no other way.
	pub awaiting: Arc<Vec<s4mm_core::engine::Awaited>>,
	pub game_state: Option<Arc<GameState>>,
	pub conflicts: Conflicts,
	conflicts_request: Option<RequestId>,
	/// The version the game had before an update noticed at start; cleared once seen.
	pub updated_from: Option<String>,
	scan_request: Option<RequestId>,
	/// A scan is running; the last list stays on screen meanwhile.
	pub scanning: bool,
	next_request: RequestId,
	pub tasks: Vec<TaskView>,
	pub ui: UiState,
	/// The library mod picked in the list, or [`OUTSIDE`] for the files it does not own.
	pub selected_mod: Option<String>,
}

/// Stands for the files in Mods that no library mod owns, like "Overwrite" in MO2.
pub const OUTSIDE: &str = "";

impl EventEmitter<EngineEvent> for Model {}
impl EventEmitter<TaskFinished> for Model {}

impl Model {
	pub fn new(engine: Rc<Engine>, paths: AppPaths, settings: Settings) -> Self {
		let ui = UiState::load(&paths.ui_state_file());
		Self {
			engine,
			paths,
			settings,
			games: Arc::default(),
			games_loaded: false,
			game: None,
			mods: Mods::None,
			profiles: None,
			installed: Arc::default(),
			library: None,
			library_loaded: false,
			awaiting: Arc::default(),
			game_state: None,
			conflicts: Conflicts::NotChecked,
			conflicts_request: None,
			updated_from: None,
			scan_request: None,
			scanning: false,
			next_request: 0,
			tasks: Vec::new(),
			ui,
			selected_mod: None,
		}
	}

	pub fn request_id(&mut self) -> RequestId {
		self.next_request += 1;
		self.next_request
	}

	pub fn set_game(&mut self, game: Option<Game>, cx: &mut Context<Self>) {
		let dir = game.as_ref().map(|g| g.user_dir.clone());
		let changed = self.game.as_ref().map(|g| &g.user_dir) != dir.as_ref();
		if changed {
			self.mods = Mods::None;
			self.profiles = None;
			self.installed = Arc::default();
			self.library = None;
			self.library_loaded = false;
			self.game_state = None;
			self.conflicts = Conflicts::NotChecked;
			self.conflicts_request = None;
			self.updated_from = None;
			self.selected_mod = None;
		}
		self.game = game;
		if changed {
			self.profile(Action::Load);
			self.game_action(GameAction::Read);
			if let Some(game) = &self.game {
				self.send(Command::LoadInstalled {
					user_dir: game.user_dir.clone(),
				});
			}
			self.library_action(LibraryAction::Load);
			self.check_version(cx);
		}
		if self.settings.current_game != dir {
			self.update_settings(|s| s.current_game = dir, cx);
		}
		self.rescan(cx);
	}

	/// Reads the Mods folder again; answers to earlier scans are dropped.
	pub fn rescan(&mut self, cx: &mut Context<Self>) {
		let Some(mods_dir) = self.game.as_ref().map(Game::mods_dir) else {
			self.scan_request = None;
			self.scanning = false;
			self.mods = Mods::None;
			cx.notify();
			return;
		};
		let request = self.request_id();
		self.scan_request = Some(request);
		self.scanning = true;
		if !matches!(self.mods, Mods::Ready(_)) {
			self.mods = Mods::Scanning;
		}
		self.send(Command::ScanMods { request, mods_dir });
		cx.notify();
	}

	/// Turns files of the current game on or off, then reads the Mods folder again.
	/// Library files are turned off in the library; others get the disabled suffix.
	pub fn set_enabled(&mut self, files: Vec<PathBuf>, enabled: bool) {
		let (managed, loose): (Vec<_>, Vec<_>) =
			files.into_iter().partition(|f| self.is_managed(f));
		if !managed.is_empty() {
			self.library_action(LibraryAction::SetFilesEnabled {
				paths: managed,
				enabled,
			});
		}
		let files = loose;
		if files.is_empty() {
			return;
		}
		if let Some(game) = &self.game {
			self.send(Command::SetEnabled {
				mods_dir: game.mods_dir(),
				files,
				enabled,
			});
		}
	}

	/// Installs into the current game; `false` when there is no game to install into.
	pub fn install(&mut self, sources: Vec<PathBuf>) -> bool {
		let Some(game) = &self.game else {
			return false;
		};
		if !sources.is_empty() {
			self.send(Command::Install {
				mods_dir: game.mods_dir(),
				sources,
			});
		}
		true
	}

	/// Remembers the version on first sight; a different one later means the game updated.
	fn check_version(&mut self, cx: &mut Context<Self>) {
		let Some(game) = &self.game else {
			return;
		};
		let Some(version) = game.version.clone() else {
			return;
		};
		let key = game.user_dir.display().to_string();
		match self.settings.seen_versions.get(&key) {
			Some(seen) if *seen == version => {}
			Some(seen) => self.updated_from = Some(seen.clone()),
			None => self.update_settings(
				|s| {
					s.seen_versions.insert(key, version);
				},
				cx,
			),
		}
	}

	pub fn acknowledge_update(&mut self, cx: &mut Context<Self>) {
		self.updated_from = None;
		if let Some(game) = &self.game
			&& let Some(version) = game.version.clone()
		{
			let key = game.user_dir.display().to_string();
			self.update_settings(
				|s| {
					s.seen_versions.insert(key, version);
				},
				cx,
			);
		}
	}

	pub fn find_conflicts(&mut self, cx: &mut Context<Self>) {
		let Some(mods_dir) = self.game.as_ref().map(Game::mods_dir) else {
			return;
		};
		let request = self.request_id();
		self.conflicts_request = Some(request);
		if !matches!(self.conflicts, Conflicts::Ready(_)) {
			self.conflicts = Conflicts::Checking;
		}
		self.send(Command::FindConflicts { request, mods_dir });
		cx.notify();
	}

	pub fn checking_conflicts(&self) -> bool {
		self.conflicts_request.is_some()
	}

	pub fn library_action(&mut self, action: LibraryAction) {
		if let Some(game) = &self.game {
			self.send(Command::Library {
				user_dir: game.user_dir.clone(),
				action,
			});
		}
	}

	/// Installs the mod's main file: through the API when the author allows it, otherwise the
	/// browser opens its page and the downloads folder is watched for the file.
	pub fn cf_install(&self, item: s4mm_core::curseforge::Mod, cx: &App) {
		let Some(key) = s4mm_core::curseforge::key(&self.settings.curseforge_key) else {
			return;
		};
		let Some(game) = &self.game else {
			return;
		};
		let user_dir = game.user_dir.clone();
		if item.downloads_allowed() {
			self.send(Command::CfInstall {
				key,
				user_dir,
				item: Box::new(item),
			});
			return;
		}
		if let Some(file) = item.main_file() {
			cx.open_url(&item.download_page(file.id));
		}
		self.send(Command::CfWait {
			key,
			user_dir,
			item: Box::new(item),
		});
	}

	/// Downloads and installs what a link points to; `pick` is the file a mod site page had chosen before.
	pub fn install_link(&mut self, url: String, pick: Option<String>) -> bool {
		let Some(game) = &self.game else {
			return false;
		};
		self.send(Command::InstallLink {
			user_dir: game.user_dir.clone(),
			url,
			pick,
		});
		true
	}

	/// Mods tied to a CurseForge mod: from the library when there is one.
	pub fn site_mods(&self) -> Vec<SiteMod> {
		match &self.library {
			Some(library) => library
				.mods
				.iter()
				.filter_map(|m| match m.source {
					Some(Source::Curseforge { mod_id, file_id }) => Some(SiteMod {
						name: m.name.clone(),
						version: m.version.clone(),
						mod_id,
						file_id,
						files: m.files,
					}),
					_ => None,
				})
				.collect(),
			None => self
				.installed
				.iter()
				.filter_map(|r| match r.source {
					Source::Curseforge { mod_id, file_id } => Some(SiteMod {
						name: r.name.clone(),
						version: r.version.clone(),
						mod_id,
						file_id,
						files: r.files.len(),
					}),
					Source::Link { .. } => None,
				})
				.collect(),
		}
	}

	/// The tab on the right; without a library there is no mod to show.
	pub fn side_tab(&self) -> SideTab {
		match self.ui.side_tab() {
			SideTab::Mod if self.library_loaded && self.library.is_none() => SideTab::Folder,
			tab => tab,
		}
	}

	pub fn show_tab(&mut self, tab: SideTab, cx: &mut Context<Self>) {
		// The game may have run since the tab was last shown.
		if tab == SideTab::Game && self.side_tab() != tab {
			self.game_action(GameAction::Read);
		}
		if self.ui.side_tab() != tab {
			self.ui.set_side_tab(tab);
			self.save_ui();
		}
		cx.notify();
	}

	/// Picks a mod in the list; `show` also opens its tab.
	pub fn select_mod(&mut self, id: Option<String>, show: bool, cx: &mut Context<Self>) {
		if show && id.is_some() {
			self.show_tab(SideTab::Mod, cx);
		}
		self.selected_mod = id;
		cx.notify();
	}

	/// Files in Mods that no library mod laid out; empty without a library.
	pub fn outside_files(&self) -> Vec<PathBuf> {
		let (Some(library), Mods::Ready(list)) = (&self.library, &self.mods) else {
			return Vec::new();
		};
		list.mods
			.iter()
			.flat_map(|m| &m.files)
			.filter(|f| !library.owners.contains_key(&f.path))
			.map(|f| f.path.clone())
			.collect()
	}

	/// Whether `path` in Mods was laid out by the library.
	pub fn is_managed(&self, path: &std::path::Path) -> bool {
		self.library
			.as_ref()
			.is_some_and(|l| l.owners.contains_key(path))
	}

	pub fn game_action(&mut self, action: GameAction) {
		if let Some(game) = &self.game {
			self.send(Command::Game {
				user_dir: game.user_dir.clone(),
				action,
			});
		}
	}

	pub fn profile(&mut self, action: Action) {
		if self.library.is_some() {
			self.library_action(LibraryAction::Profile(action));
			return;
		}
		if let Some(game) = &self.game {
			self.send(Command::Profile {
				user_dir: game.user_dir.clone(),
				action,
			});
		}
	}

	/// Script files that are on (`enabled`) or off.
	pub fn scripts(&self, enabled: bool) -> Vec<PathBuf> {
		let Mods::Ready(list) = &self.mods else {
			return Vec::new();
		};
		list.mods
			.iter()
			.flat_map(|m| &m.files)
			.filter(|f| f.is_script() && f.enabled == enabled)
			.map(|f| f.path.clone())
			.collect()
	}

	/// Names of the profiles and the one in use. The library keeps its own; without one
	/// the rename-based ones apply.
	pub fn profile_names(&self) -> Option<(Vec<String>, String)> {
		match (&self.library, &self.profiles) {
			(Some(library), _) => Some((library.profiles.clone(), library.active_profile.clone())),
			(None, Some(profiles)) => Some((
				profiles.profiles.keys().cloned().collect(),
				profiles.active.clone(),
			)),
			(None, None) => None,
		}
	}

	pub fn fix_depth(&mut self, files: Vec<PathBuf>) {
		if let Some(game) = &self.game {
			self.send(Command::FixDepth {
				mods_dir: game.mods_dir(),
				files,
			});
		}
	}

	pub fn trash(&mut self, paths: Vec<PathBuf>) {
		if let Some(game) = &self.game {
			self.send(Command::Trash {
				mods_dir: game.mods_dir(),
				paths,
			});
		}
	}

	pub fn restore_resource_cfg(&mut self) {
		if let Some(game) = &self.game {
			self.send(Command::RestoreResourceCfg {
				mods_dir: game.mods_dir(),
			});
		}
	}

	/// Saves the change, then looks for the game again with it.
	pub fn update_game_settings(
		&mut self,
		change: impl FnOnce(&mut Settings),
		cx: &mut Context<Self>,
	) {
		self.update_settings(change, cx);
		self.send(Command::RefreshGames);
	}

	pub fn send(&self, command: Command) {
		self.engine.send(command);
	}

	pub fn save_ui(&self) {
		self.ui.save(&self.paths.ui_state_file());
	}

	/// Keeps the change here at once and saves it in the background.
	pub fn update_settings(&mut self, change: impl FnOnce(&mut Settings), cx: &mut Context<Self>) {
		change(&mut self.settings);
		self.send(Command::SaveSettings(self.settings.clone()));
		cx.notify();
	}

	pub fn task(&self, id: TaskId) -> Option<&TaskView> {
		self.tasks.iter().find(|t| t.snapshot.id == id)
	}

	pub fn running(&self) -> usize {
		self.tasks
			.iter()
			.filter(|t| t.snapshot.state == TaskState::Running)
			.count()
	}

	pub fn clear_finished(&mut self, cx: &mut Context<Self>) {
		self.tasks.retain(|t| !t.snapshot.state.is_finished());
		cx.notify();
	}

	/// Takes in what the engine reports; what the pages need is passed on.
	pub fn handle(&mut self, event: Event, cx: &mut Context<Self>) {
		match event {
			Event::GamesLoaded(games) => {
				self.games_loaded = true;
				let saved = self
					.game
					.as_ref()
					.map(|g| g.user_dir.clone())
					.or_else(|| self.settings.current_game.clone());
				let game = games.current(saved.as_deref());
				self.games = games.clone();
				self.set_game(game, cx);
				cx.emit(EngineEvent(Event::GamesLoaded(games)));
			}
			Event::ModsScanned { request, result } => {
				if self.scan_request == Some(request) {
					self.scan_request = None;
					self.scanning = false;
					self.mods = match result {
						Ok(list) => Mods::Ready(list),
						Err(error) => Mods::Failed(error),
					};
					// A shown result would go stale after the files changed.
					if matches!(self.conflicts, Conflicts::Ready(_)) {
						self.find_conflicts(cx);
					}
					cx.notify();
				}
			}
			Event::Library {
				user_dir,
				snapshot,
				blocked,
			} => {
				if self.game.as_ref().map(|g| &g.user_dir) == Some(&user_dir) {
					self.library = snapshot.clone();
					self.library_loaded = true;
					if !blocked.is_empty() {
						cx.emit(EngineEvent(Event::Library {
							user_dir,
							snapshot,
							blocked,
						}));
					}
					cx.notify();
				}
			}
			Event::InstalledRecords { user_dir, records } => {
				if self.game.as_ref().map(|g| &g.user_dir) == Some(&user_dir) {
					self.installed = records;
					cx.notify();
				}
			}
			Event::Conflicts { request, result } => {
				if self.conflicts_request == Some(request) {
					self.conflicts_request = None;
					self.conflicts = match result {
						Ok(report) => Conflicts::Ready(report),
						Err(error) => Conflicts::Failed(error),
					};
					cx.notify();
				}
			}
			Event::GameState {
				user_dir,
				state,
				error,
			} => {
				if self.game.as_ref().map(|g| &g.user_dir) == Some(&user_dir) {
					self.game_state = Some(state.clone());
					if error.is_some() {
						cx.emit(EngineEvent(Event::GameState {
							user_dir,
							state,
							error,
						}));
					}
					cx.notify();
				}
			}
			Event::Profiles { user_dir, result } => {
				if self.game.as_ref().map(|g| &g.user_dir) == Some(&user_dir) {
					match result {
						Ok(profiles) => self.profiles = Some(profiles),
						Err(error) => cx.emit(EngineEvent(Event::Profiles {
							user_dir,
							result: Err(error),
						})),
					}
					cx.notify();
				}
			}
			Event::FilesChanged { errors } => {
				cx.emit(EngineEvent(Event::FilesChanged { errors }));
				self.rescan(cx);
				// An install into the library changes it without telling.
				if self.library.is_some() {
					self.library_action(LibraryAction::Load);
				}
			}
			Event::Awaiting(list) => {
				self.awaiting = list;
				cx.notify();
			}
			Event::TaskUpdated(snapshot) => {
				match self.tasks.iter_mut().find(|t| t.snapshot.id == snapshot.id) {
					Some(task) => {
						let finished =
							!task.snapshot.state.is_finished() && snapshot.state.is_finished();
						task.snapshot = snapshot;
						if finished {
							cx.emit(TaskFinished {
								snapshot: task.snapshot.clone(),
								took: task.started.elapsed(),
							});
						}
					}
					None => self.tasks.push(TaskView {
						snapshot,
						log: Vec::new(),
						started: Instant::now(),
					}),
				}
				cx.notify();
			}
			Event::TaskLog { id, line } => {
				if let Some(task) = self.tasks.iter_mut().find(|t| t.snapshot.id == id)
					&& task.log.len() < MAX_LOG_LINES
				{
					task.log.push(LogLine::new(line));
				}
				cx.notify();
			}
			Event::SettingsSaved(settings) => {
				self.settings = settings;
				cx.emit(EngineEvent(Event::SettingsSaved(self.settings.clone())));
				cx.notify();
			}
			other => cx.emit(EngineEvent(other)),
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	// gpui_kit's prelude has a `test` attribute of its own.
	use ::core::prelude::v1::test;

	#[test]
	fn severities() {
		assert_eq!(severity_of("ERROR: x"), Severity::Error);
		assert_eq!(severity_of("  ошибка: x"), Severity::Error);
		assert_eq!(severity_of("WARNING: x"), Severity::Warning);
		assert_eq!(severity_of("Moved"), Severity::Normal);
	}
}
