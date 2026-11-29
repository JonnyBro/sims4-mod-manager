//! Where The Sims 4 keeps its user folder: Steam's Proton prefix, other Wine prefixes, or a folder the user picked.

use std::path::{Path, PathBuf};

use crate::settings::Settings;
use crate::steam;

pub const STEAM_APP_ID: u32 = 1222670;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
	Steam { library: PathBuf },
	Wine { prefix: PathBuf },
	Custom,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Game {
	/// The folder with Mods, saves and Options.ini.
	pub user_dir: PathBuf,
	pub install_dir: Option<PathBuf>,
	pub source: Source,
	/// From GameVersion.txt, like `1.129.39.1030`.
	pub version: Option<String>,
}

impl Game {
	pub fn mods_dir(&self) -> PathBuf {
		self.user_dir.join("Mods")
	}

	fn at(user_dir: PathBuf, install_dir: Option<PathBuf>, source: Source) -> Self {
		Self {
			version: read_version(&user_dir),
			user_dir,
			install_dir,
			source,
		}
	}
}

#[derive(Debug, Clone, Default)]
pub struct Games {
	pub found: Vec<Game>,
}

impl Games {
	pub fn scan(settings: &Settings) -> Self {
		let mut found = Vec::new();
		let mut add = |game: Game| {
			if !found.iter().any(|g: &Game| g.user_dir == game.user_dir) {
				found.push(game);
			}
		};
		if let Some(dirs) = directories::BaseDirs::new() {
			let home = dirs.home_dir();
			let libraries = steam::libraries(&steam::find_roots(home));
			for app in steam::find_app(&libraries, STEAM_APP_ID) {
				if let Some(user_dir) = user_dir_in_prefix(&app.prefix) {
					add(Game::at(
						user_dir,
						app.install_dir,
						Source::Steam {
							library: app.library,
						},
					));
				}
			}
			for prefix in wine_prefixes(home) {
				if let Some(user_dir) = user_dir_in_prefix(&prefix) {
					add(Game::at(user_dir, None, Source::Wine { prefix }));
				}
			}
		}
		for dir in &settings.custom_game_dirs {
			add(Game::at(user_dir_of(dir), None, Source::Custom));
		}
		Self { found }
	}

	/// The saved choice if it is still there, otherwise the first one found.
	pub fn current(&self, saved: Option<&Path>) -> Option<Game> {
		saved
			.and_then(|dir| self.found.iter().find(|g| g.user_dir == dir))
			.or_else(|| self.found.first())
			.cloned()
	}
}

/// The user folder for a folder the user picked: the Mods folder means its parent.
pub fn user_dir_of(dir: &Path) -> PathBuf {
	match dir.file_name() {
		Some(name) if name.eq_ignore_ascii_case("mods") => dir
			.parent()
			.map_or_else(|| dir.to_path_buf(), Path::to_path_buf),
		_ => dir.to_path_buf(),
	}
}

/// Lutris, Heroic, Bottles and the default prefix.
fn wine_prefixes(home: &Path) -> Vec<PathBuf> {
	const PARENTS: [&str; 4] = [
		"Games",
		"Games/Heroic/Prefixes",
		".local/share/bottles/bottles",
		".var/app/com.usebottles.bottles/data/bottles/bottles",
	];
	let mut prefixes = Vec::new();
	let wine = home.join(".wine");
	if wine.join("drive_c").is_dir() {
		prefixes.push(wine);
	}
	for parent in PARENTS {
		let Ok(read) = std::fs::read_dir(home.join(parent)) else {
			continue;
		};
		let mut dirs: Vec<PathBuf> = read
			.flatten()
			.map(|e| e.path())
			.filter(|p| p.join("drive_c").is_dir())
			.collect();
		dirs.sort();
		prefixes.extend(dirs);
	}
	prefixes
}

/// `drive_c/users/<user>/Documents/Electronic Arts/<game folder>`.
pub fn user_dir_in_prefix(prefix: &Path) -> Option<PathBuf> {
	let users = std::fs::read_dir(prefix.join("drive_c/users")).ok()?;
	let mut users: Vec<PathBuf> = users.flatten().map(|e| e.path()).collect();
	users.sort();
	users.iter().find_map(|user| {
		["Documents", "My Documents"]
			.iter()
			.find_map(|docs| game_folder(&user.join(docs).join("Electronic Arts")))
	})
}

/// The folder name follows the game's language, like "Die Sims 4" in German.
fn game_folder(ea_dir: &Path) -> Option<PathBuf> {
	let english = ea_dir.join("The Sims 4");
	if english.is_dir() {
		return Some(english);
	}
	let read = std::fs::read_dir(ea_dir).ok()?;
	let mut dirs: Vec<PathBuf> = read
		.flatten()
		.map(|e| e.path())
		.filter(|p| {
			p.is_dir()
				&& p.file_name()
					.is_some_and(|n| n.to_string_lossy().to_lowercase().contains("sims 4"))
				&& ["Mods", "saves", "Options.ini"]
					.iter()
					.any(|name| p.join(name).exists())
		})
		.collect();
	dirs.sort();
	dirs.into_iter().next()
}

/// The file is a 4-byte length and then the text.
fn read_version(user_dir: &Path) -> Option<String> {
	let bytes = std::fs::read(user_dir.join("GameVersion.txt")).ok()?;
	let text = match bytes.get(..4) {
		Some(len)
			if u32::from_le_bytes([len[0], len[1], len[2], len[3]]) as usize == bytes.len() - 4 =>
		{
			&bytes[4..]
		}
		_ => &bytes[..],
	};
	let version = String::from_utf8_lossy(text).trim().to_owned();
	(!version.is_empty()).then_some(version)
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn finds_user_dir_in_prefix() {
		let temp = tempfile::tempdir().unwrap();
		let prefix = temp.path();
		let ea = prefix.join("drive_c/users/steamuser/Documents/Electronic Arts");
		std::fs::create_dir_all(ea.join("Die Sims 4/Mods")).unwrap();
		std::fs::create_dir_all(ea.join("Other Game")).unwrap();
		assert_eq!(user_dir_in_prefix(prefix), Some(ea.join("Die Sims 4")));
		std::fs::create_dir_all(ea.join("The Sims 4")).unwrap();
		assert_eq!(user_dir_in_prefix(prefix), Some(ea.join("The Sims 4")));
	}

	#[test]
	fn reads_version() {
		let temp = tempfile::tempdir().unwrap();
		let mut data = 13u32.to_le_bytes().to_vec();
		data.extend_from_slice(b"1.129.39.1030");
		std::fs::write(temp.path().join("GameVersion.txt"), data).unwrap();
		assert_eq!(read_version(temp.path()).as_deref(), Some("1.129.39.1030"));
		std::fs::write(temp.path().join("GameVersion.txt"), "1.2.3\n").unwrap();
		assert_eq!(read_version(temp.path()).as_deref(), Some("1.2.3"));
	}

	#[test]
	fn mods_folder_means_its_parent() {
		assert_eq!(
			user_dir_of(Path::new("/a/The Sims 4/Mods")),
			Path::new("/a/The Sims 4")
		);
		assert_eq!(
			user_dir_of(Path::new("/a/The Sims 4")),
			Path::new("/a/The Sims 4")
		);
	}
}
