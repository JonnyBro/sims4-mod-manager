use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::{Error, IoContext, Result};
use crate::paths::AppPaths;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Theme {
	#[default]
	System,
	Dark,
	Light,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Language {
	#[default]
	System,
	English,
	Russian,
}

impl Language {
	pub fn locale(self) -> &'static str {
		match self {
			Self::English => "en",
			Self::Russian => "ru",
			Self::System => match sys_locale::get_locale() {
				Some(l) if l.starts_with("ru") => "ru",
				_ => "en",
			},
		}
	}
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
	pub language: Language,
	pub theme: Theme,
	/// Scheme names for dark and light; empty means the default.
	#[serde(skip_serializing_if = "String::is_empty")]
	pub dark_scheme: String,
	#[serde(skip_serializing_if = "String::is_empty")]
	pub light_scheme: String,
	/// The user folder of the game the window works with.
	pub current_game: Option<PathBuf>,
	/// User folders added by hand, for installs the scan does not find.
	#[serde(skip_serializing_if = "Vec::is_empty")]
	pub custom_game_dirs: Vec<PathBuf>,
	/// The game version last seen per user folder, to notice an update.
	#[serde(skip_serializing_if = "BTreeMap::is_empty")]
	pub seen_versions: BTreeMap<String, String>,
	/// Where the browser saves files; `None` means the desktop's Downloads folder.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub downloads_dir: Option<PathBuf>,
	/// The user's own CurseForge API key; empty means the one built in.
	#[serde(skip_serializing_if = "String::is_empty")]
	pub curseforge_key: String,
	/// LoversLab sign-in cookies as "name=value; name=value".
	#[serde(skip_serializing_if = "String::is_empty")]
	pub loverslab_cookies: String,
	/// The person's Nexus Mods API key, from their account settings.
	#[serde(skip_serializing_if = "String::is_empty")]
	pub nexus_key: String,
	/// The "session_id" cookie of patreon.com, for posts open to members only.
	#[serde(skip_serializing_if = "String::is_empty")]
	pub patreon_session: String,
	/// Don't ask GitHub for a newer release at start.
	#[serde(skip_serializing_if = "std::ops::Not::not")]
	pub skip_update_check: bool,
}

impl Settings {
	pub fn downloads_dir(&self) -> Option<PathBuf> {
		self.downloads_dir.clone().or_else(|| {
			directories::UserDirs::new().and_then(|d| d.download_dir().map(Path::to_path_buf))
		})
	}

	/// Defaults when the file doesn't exist yet.
	pub fn load(paths: &AppPaths) -> Result<Self> {
		let path = paths.settings_file();
		match std::fs::read_to_string(&path) {
			Ok(text) => {
				toml::from_str(&text).map_err(|source| Error::SettingsParse { path, source })
			}
			Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
			Err(e) => Err(e).at(path),
		}
	}

	/// Written to a temporary file first, so a crash never leaves half a file.
	pub fn save(&self, paths: &AppPaths) -> Result<()> {
		let path = paths.settings_file();
		let text = toml::to_string_pretty(self)?;
		let tmp = path.with_extension("toml.tmp");
		std::fs::write(&tmp, text).at(&tmp)?;
		std::fs::rename(&tmp, &path).at(&path)
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn paths() -> (tempfile::TempDir, AppPaths) {
		let root = tempfile::tempdir().unwrap();
		let paths = AppPaths::under(root.path());
		paths.ensure_exist().unwrap();
		(root, paths)
	}

	#[test]
	fn missing_file_gives_defaults() {
		let (_root, paths) = paths();
		assert_eq!(Settings::load(&paths).unwrap(), Settings::default());
	}

	#[test]
	fn save_and_load_round_trip() {
		let (_root, paths) = paths();
		let settings = Settings {
			language: Language::Russian,
			theme: Theme::Dark,
			dark_scheme: "Nord".into(),
			skip_update_check: true,
			current_game: Some("/games/The Sims 4".into()),
			custom_game_dirs: vec!["/games/The Sims 4".into()],
			..Settings::default()
		};
		settings.save(&paths).unwrap();
		assert_eq!(Settings::load(&paths).unwrap(), settings);
	}

	#[test]
	fn unknown_keys_and_missing_keys_are_fine() {
		let (_root, paths) = paths();
		std::fs::write(paths.settings_file(), "theme = \"light\"\nfuture_key = 1\n").unwrap();
		let settings = Settings::load(&paths).unwrap();
		assert_eq!(settings.theme, Theme::Light);
		assert_eq!(settings.language, Language::System);
	}

	#[test]
	fn broken_file_is_an_error() {
		let (_root, paths) = paths();
		std::fs::write(paths.settings_file(), "theme = [").unwrap();
		assert!(matches!(
			Settings::load(&paths),
			Err(Error::SettingsParse { .. })
		));
	}
}
