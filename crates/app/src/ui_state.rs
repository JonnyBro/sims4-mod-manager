//! What the window remembers between runs.

use std::collections::BTreeMap;
use std::path::Path;

use gpui_kit::*;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct UiState {
	pub window: Option<SavedBounds>,
	/// Text and control size, 1 is 100%.
	pub scale: f32,
	pub page: String,
	pub tasks_open: bool,
	pub mods: ModsPrefs,
	pub conflicts: ConflictsPrefs,
	/// Column widths per table, see `views::columns`.
	pub columns: BTreeMap<String, Vec<f32>>,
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
	/// The right panel shows the selected mod instead of the Mods folder.
	pub mod_tab: bool,
}

impl Default for UiState {
	fn default() -> Self {
		Self {
			window: None,
			scale: 1.,
			page: String::new(),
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
