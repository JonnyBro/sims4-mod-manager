//! Steam libraries and the Proton prefix of an app.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use crate::vdf::{self, ParseOptions};

/// An app installed through Steam and run with Proton.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SteamApp {
	pub library: PathBuf,
	pub install_dir: Option<PathBuf>,
	/// `compatdata/<id>/pfx`.
	pub prefix: PathBuf,
}

/// Steam roots under `home`, without symlink duplicates.
pub fn find_roots(home: &Path) -> Vec<PathBuf> {
	const CANDIDATES: [&str; 7] = [
		".local/share/Steam",
		".steam/steam",
		".steam/root",
		".steam/debian-installation",
		".var/app/com.valvesoftware.Steam/.local/share/Steam",
		".var/app/com.valvesoftware.Steam/data/Steam",
		"snap/steam/common/.local/share/Steam",
	];
	let mut roots = Vec::new();
	for candidate in CANDIDATES {
		if let Ok(resolved) = home.join(candidate).canonicalize()
			&& !roots.contains(&resolved)
			&& resolved.join("steamapps").is_dir()
		{
			roots.push(resolved);
		}
	}
	roots
}

/// Every library of every root, the root's own library first.
pub fn libraries(roots: &[PathBuf]) -> Vec<PathBuf> {
	let mut result = Vec::new();
	let mut seen = HashSet::new();
	let mut add = |path: &Path| {
		if let Ok(resolved) = path.canonicalize()
			&& resolved.join("steamapps").is_dir()
			&& seen.insert(resolved.clone())
		{
			result.push(resolved);
		}
	};
	for root in roots {
		add(root);
		for file in ["steamapps/libraryfolders.vdf", "config/libraryfolders.vdf"] {
			let Ok(document) = vdf::parse_file(&root.join(file), ParseOptions::default()) else {
				continue;
			};
			let Some(folders) = document.find("libraryfolders") else {
				continue;
			};
			for entry in folders.children() {
				match entry.as_str() {
					None => {
						if let Some(path) = entry.get("path") {
							add(Path::new(path));
						}
					}
					// Pre-2021 format: "1" "/path/to/library" next to unrelated string keys.
					Some(path) if entry.key.parse::<u32>().is_ok() => add(Path::new(path)),
					Some(_) => {}
				}
			}
		}
	}
	result
}

/// Libraries that hold a prefix for `app_id`; a removed game can leave one behind.
pub fn find_app(libraries: &[PathBuf], app_id: u32) -> Vec<SteamApp> {
	libraries
		.iter()
		.filter_map(|library| {
			let steamapps = library.join("steamapps");
			let prefix = steamapps.join(format!("compatdata/{app_id}/pfx"));
			if !prefix.is_dir() {
				return None;
			}
			Some(SteamApp {
				library: library.clone(),
				install_dir: install_dir(&steamapps, app_id),
				prefix,
			})
		})
		.collect()
}

fn install_dir(steamapps: &Path, app_id: u32) -> Option<PathBuf> {
	let manifest = steamapps.join(format!("appmanifest_{app_id}.acf"));
	let document = vdf::parse_file(&manifest, ParseOptions::default()).ok()?;
	let name = document.find("AppState")?.get("installdir")?;
	let dir = steamapps.join("common").join(name);
	(!name.is_empty() && dir.is_dir()).then_some(dir)
}

#[cfg(test)]
mod tests {
	use super::*;

	fn write(path: &Path, content: &str) {
		std::fs::create_dir_all(path.parent().unwrap()).unwrap();
		std::fs::write(path, content).unwrap();
	}

	#[test]
	fn finds_app_in_second_library() {
		let temp = tempfile::tempdir().unwrap();
		let root = temp.path().canonicalize().unwrap();
		let steam = root.join("steam");
		let library = root.join("library");
		std::fs::create_dir_all(steam.join("steamapps")).unwrap();
		write(
			&steam.join("steamapps/libraryfolders.vdf"),
			&format!(
				"\"libraryfolders\" {{ \"0\" {{ \"path\" \"{}\" }} \"1\" {{ \"path\" \"{}\" }} }}",
				steam.display(),
				library.display()
			),
		);
		write(
			&library.join("steamapps/appmanifest_10.acf"),
			"\"AppState\" { \"appid\" \"10\" \"installdir\" \"Game\" }",
		);
		std::fs::create_dir_all(library.join("steamapps/common/Game")).unwrap();
		std::fs::create_dir_all(library.join("steamapps/compatdata/10/pfx")).unwrap();

		let libraries = libraries(std::slice::from_ref(&steam));
		assert_eq!(libraries, [steam.clone(), library.clone()]);
		let apps = find_app(&libraries, 10);
		assert_eq!(
			apps,
			[SteamApp {
				library: library.clone(),
				install_dir: Some(library.join("steamapps/common/Game")),
				prefix: library.join("steamapps/compatdata/10/pfx"),
			}]
		);
		assert!(find_app(&libraries, 11).is_empty());
	}
}
