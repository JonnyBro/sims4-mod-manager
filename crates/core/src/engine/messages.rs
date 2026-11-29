use super::task::{TaskId, TaskSnapshot};
use crate::settings::Settings;

#[derive(Debug, Clone)]
pub enum Command {
	SaveSettings(Settings),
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
	TaskUpdated(TaskSnapshot),
	TaskLog { id: TaskId, line: String },
	UpdateAvailable(crate::app_update::Release),
	UpdateInstalled,
}
