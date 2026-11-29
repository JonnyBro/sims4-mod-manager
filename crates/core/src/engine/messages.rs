use std::path::PathBuf;
use std::sync::Arc;

use super::task::{TaskId, TaskSnapshot};
use crate::game::Games;
use crate::mods::ModList;
use crate::settings::Settings;

/// Ties an answer to the question; the UI picks the numbers.
pub type RequestId = u64;

#[derive(Debug, Clone)]
pub enum Command {
	SaveSettings(Settings),
	/// Answered with [`Event::GamesLoaded`].
	RefreshGames,
	/// Answered with [`Event::ModsScanned`].
	ScanMods {
		request: RequestId,
		mods_dir: PathBuf,
	},
	/// One task per source, one after another; then [`Event::FilesChanged`].
	Install {
		mods_dir: PathBuf,
		sources: Vec<PathBuf>,
	},
	/// Moves files that sit too deep; answered with [`Event::FilesChanged`].
	FixDepth {
		mods_dir: PathBuf,
		files: Vec<PathBuf>,
	},
	/// Files and folders relative to `mods_dir`; answered with [`Event::FilesChanged`].
	Trash {
		mods_dir: PathBuf,
		paths: Vec<PathBuf>,
	},
	/// Answered with [`Event::FilesChanged`].
	RestoreResourceCfg {
		mods_dir: PathBuf,
	},
	/// Reads the folder again and compares the files; answered with [`Event::Conflicts`].
	FindConflicts {
		request: RequestId,
		mods_dir: PathBuf,
	},
	/// Answered with [`Event::GameState`].
	Game {
		user_dir: PathBuf,
		action: crate::maintenance::Action,
	},
	/// Answered with [`Event::Profiles`], and [`Event::FilesChanged`] when files were renamed.
	Profile {
		user_dir: PathBuf,
		action: crate::profiles::Action,
	},
	/// Renames files under `mods_dir`; answered with [`Event::FilesChanged`].
	SetEnabled {
		mods_dir: PathBuf,
		files: Vec<PathBuf>,
		enabled: bool,
	},
	/// Answered with [`Event::UpdateAvailable`] when a newer release is out.
	CheckUpdate,
	/// Replaces this binary with the release's; a task, then [`Event::UpdateInstalled`].
	InstallUpdate(crate::app_update::Release),
	Cancel(TaskId),
}

#[derive(Debug, Clone)]
pub enum Event {
	SettingsSaved(Settings),
	SettingsSaveFailed(String),
	GamesLoaded(Arc<Games>),
	ModsScanned {
		request: RequestId,
		result: Result<Arc<ModList>, String>,
	},
	Conflicts {
		request: RequestId,
		result: Result<Arc<crate::conflicts::Report>, String>,
	},
	GameState {
		user_dir: PathBuf,
		state: Arc<crate::maintenance::GameState>,
		/// Set when the action failed; the state is read anyway.
		error: Option<String>,
	},
	Profiles {
		user_dir: PathBuf,
		result: Result<Arc<crate::profiles::GameProfiles>, String>,
	},
	/// The Mods folder changed; one message per file that failed.
	FilesChanged {
		errors: Vec<String>,
	},
	TaskUpdated(TaskSnapshot),
	TaskLog {
		id: TaskId,
		line: String,
	},
	UpdateAvailable(crate::app_update::Release),
	UpdateInstalled,
}
