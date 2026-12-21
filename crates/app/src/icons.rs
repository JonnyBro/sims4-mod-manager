use std::borrow::Cow;

use gpui_kit::assets::{Assets, IconName, icon_assets};
use gpui_kit::component::Icon;
use gpui_kit::{AssetSource, Result, SharedString};

// Default Assets hold only gpui-component's icons; any other must be listed or it renders blank.
icon_assets!(
	ExtraIcons,
	[
		ArrowUp,
		ChevronDown,
		ChevronRight,
		Download,
		Eye,
		EyeOff,
		FileCode,
		Folder,
		FolderOpen,
		Funnel,
		Gamepad2,
		Image,
		KeyRound,
		ListTodo,
		Lock,
		LockOpen,
		Package,
		Plus,
		RefreshCw,
		Trash
	]
);

/// Served by `AppAssets` next to the icons.
pub const APP_ICON: &str = "sims4-mod-manager.svg";

pub struct AppAssets;

impl AssetSource for AppAssets {
	fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
		if path == APP_ICON {
			let svg = include_bytes!("../assets/desktop/sims4-mod-manager.svg");
			return Ok(Some(Cow::Borrowed(svg)));
		}
		match ExtraIcons.load(path)? {
			Some(bytes) => Ok(Some(bytes)),
			None => Assets.load(path),
		}
	}

	fn list(&self, path: &str) -> Result<Vec<SharedString>> {
		let mut paths = Assets.list(path)?;
		paths.extend(ExtraIcons.list(path)?);
		paths.sort();
		paths.dedup();
		Ok(paths)
	}
}

#[derive(Clone, Copy)]
pub enum AppIcon {
	Game,
	Download,
	Tasks,
	Accounts,
}

impl AppIcon {
	fn name(self) -> IconName {
		match self {
			Self::Game => IconName::Gamepad2,
			Self::Download => IconName::Download,
			Self::Tasks => IconName::ListTodo,
			Self::Accounts => IconName::KeyRound,
		}
	}
}

impl From<AppIcon> for Icon {
	fn from(icon: AppIcon) -> Self {
		Icon::new(icon.name())
	}
}
