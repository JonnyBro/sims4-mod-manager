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
	/// Renames files under `mods_dir`; answered with [`Event::EnabledChanged`].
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
	/// One message per file that could not be renamed.
	EnabledChanged {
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
