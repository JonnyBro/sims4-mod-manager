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
		Layers,
		Link,
		ListTodo,
		Lock,
		LockOpen,
		Package,
		Plus,
		RefreshCw,
		Search,
		Swords,
		Trash
	]
);

pub struct AppAssets;

impl AssetSource for AppAssets {
	fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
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
	Mods,
	Conflicts,
	Game,
	Download,
	Tasks,
	Settings,
	Accounts,
}

impl AppIcon {
	fn name(self) -> IconName {
		match self {
			Self::Mods => IconName::Package,
			Self::Conflicts => IconName::Swords,
			Self::Game => IconName::Gamepad2,
			Self::Download => IconName::Download,
			Self::Tasks => IconName::ListTodo,
			Self::Settings => IconName::Settings,
			Self::Accounts => IconName::KeyRound,
		}
	}
}

impl From<AppIcon> for Icon {
	fn from(icon: AppIcon) -> Self {
		Icon::new(icon.name())
	}
}
