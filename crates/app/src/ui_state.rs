//! What the window remembers between runs.

use std::collections::BTreeMap;
use std::path::Path;

use gpui_kit::*;
use serde::{Deserialize, Serialize};

/// Enough for every column of the mod list in the default window.
pub const DEFAULT_SPLIT: f32 = 0.62;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct UiState {
	pub window: Option<SavedBounds>,
	/// Text and control size, 1 is 100%.
	pub scale: f32,
	/// The key of the side tab; older versions kept their page here.
	pub page: String,
	pub side_hidden: bool,
	/// The mod list's share of the window, from 0 to 1.
	pub split: f32,
	pub tasks_open: bool,
	pub mods: ModsPrefs,
	pub conflicts: ConflictsPrefs,
	/// Column widths per table, see `views::columns`.
	pub columns: BTreeMap<String, Vec<f32>>,
}

/// The tabs to the right of the mod list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SideTab {
	Mod,
	Folder,
	Conflicts,
	CurseForge,
	Game,
}

impl SideTab {
	pub const ALL: [Self; 5] = [
		Self::Mod,
		Self::Folder,
		Self::Conflicts,
		Self::CurseForge,
		Self::Game,
	];

	fn key(self) -> &'static str {
		match self {
			Self::Mod => "mod",
			Self::Folder => "folder",
			Self::Conflicts => "conflicts",
			Self::CurseForge => "curseforge",
			Self::Game => "game",
		}
	}
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ConflictsPrefs {
	/// Also list overlaps whose copies are most likely the same.
	pub show_same: bool,
	/// Also list overlaps between files of one folder.
	pub show_same_folder: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ModsPrefs {
	pub problems_only: bool,
	/// From older versions: what the "mods" page showed on the right.
	#[serde(skip_serializing)]
	mod_tab: bool,
}

impl Default for UiState {
	fn default() -> Self {
		Self {
			window: None,
			scale: 1.,
			page: String::new(),
			side_hidden: false,
			split: DEFAULT_SPLIT,
			tasks_open: true,
			mods: ModsPrefs::default(),
			conflicts: ConflictsPrefs::default(),
			columns: BTreeMap::new(),
		}
	}
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct SavedBounds {
	pub x: f32,
	pub y: f32,
	pub width: f32,
	pub height: f32,
	pub maximized: bool,
}

impl SavedBounds {
	pub fn from_window(bounds: WindowBounds) -> Self {
		let (b, maximized) = match bounds {
			WindowBounds::Windowed(b) => (b, false),
			WindowBounds::Maximized(b) | WindowBounds::Fullscreen(b) => (b, true),
		};
		Self {
			x: b.origin.x.as_f32(),
			y: b.origin.y.as_f32(),
			width: b.size.width.as_f32(),
			height: b.size.height.as_f32(),
			maximized,
		}
	}

	pub fn to_window(self) -> WindowBounds {
		let b = Bounds::new(
			point(px(self.x), px(self.y)),
			size(px(self.width), px(self.height)),
		);
		if self.maximized {
			WindowBounds::Maximized(b)
		} else {
			WindowBounds::Windowed(b)
		}
	}
}

impl UiState {
	pub fn side_tab(&self) -> SideTab {
		let fallback = if self.mods.mod_tab {
			SideTab::Mod
		} else {
			SideTab::Folder
		};
		SideTab::ALL
			.into_iter()
			.find(|tab| tab.key() == self.page)
			.unwrap_or(fallback)
	}

	pub fn set_side_tab(&mut self, tab: SideTab) {
		self.page = tab.key().into();
	}

	pub fn load(path: &Path) -> Self {
		std::fs::read(path)
			.ok()
			.and_then(|bytes| serde_json::from_slice(&bytes).ok())
			.unwrap_or_default()
	}

	pub fn save(&self, path: &Path) {
		let result = serde_json::to_vec_pretty(self)
			.map_err(std::io::Error::other)
			.and_then(|bytes| std::fs::write(path, bytes));
		if let Err(e) = result {
			tracing::warn!("could not save {}: {e}", path.display());
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	// gpui_kit's prelude has a `test` attribute of its own.
	use ::core::prelude::v1::test;

	fn tab(json: &str) -> SideTab {
		serde_json::from_str::<UiState>(json).unwrap().side_tab()
	}

	#[test]
	fn old_pages_open_a_tab() {
		assert_eq!(tab(r#"{"page":"conflicts"}"#), SideTab::Conflicts);
		assert_eq!(tab(r#"{"page":"mods"}"#), SideTab::Folder);
		assert_eq!(
			tab(r#"{"page":"mods","mods":{"mod_tab":true}}"#),
			SideTab::Mod
		);
		assert_eq!(tab(r#"{"page":"settings"}"#), SideTab::Folder);
	}
}
