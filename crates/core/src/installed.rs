//! Which mods came from a site, so they can be checked for updates later.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::paths::AppPaths;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "site", rename_all = "lowercase")]
pub enum Source {
	Curseforge {
		mod_id: u64,
		file_id: u64,
	},
	/// A file host link or a mod site page; updates download it again.
	Link {
		url: String,
		/// Which of a page's files was taken, see [`crate::links::Choice::key`].
		#[serde(default, skip_serializing_if = "Option::is_none")]
		pick: Option<String>,
	},
}

impl Source {
	/// Whether both point to the same mod, whatever the file.
	pub fn same_mod(&self, other: &Self) -> bool {
		match (self, other) {
			(Self::Curseforge { mod_id: a, .. }, Self::Curseforge { mod_id: b, .. }) => a == b,
			(Self::Link { url: a, pick: pa }, Self::Link { url: b, pick: pb }) => {
				// A page's add-on lives beside the page's mod, not in its place.
				let separate = |p: &Option<String>| {
					p.as_deref()
						.is_some_and(|p| p.starts_with(crate::links::SEPARATE))
				};
				a.trim() == b.trim() && (!(separate(pa) || separate(pb)) || pa == pb)
			}
			_ => false,
		}
	}
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Record {
	pub source: Source,
	pub name: String,
	/// The file's name on the site, like "v4.2".
	pub version: String,
	/// Relative to Mods.
	pub files: Vec<PathBuf>,
	/// Seconds since the Unix epoch.
	pub installed: i64,
}

/// Records per game, keyed by the game's user folder.
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct Store {
	games: BTreeMap<String, Vec<Record>>,
}

fn file(paths: &AppPaths) -> PathBuf {
	paths.data_dir().join("installed.json")
}

fn load_store(paths: &AppPaths) -> Store {
	std::fs::read(file(paths))
		.ok()
		.and_then(|bytes| serde_json::from_slice(&bytes).ok())
		.unwrap_or_default()
}

pub fn load(paths: &AppPaths, user_dir: &Path) -> Vec<Record> {
	load_store(paths)
		.games
		.remove(&user_dir.display().to_string())
		.unwrap_or_default()
}

/// Replaces an earlier record of the same mod.
pub fn record(paths: &AppPaths, user_dir: &Path, record: Record) -> std::io::Result<()> {
	let mut store = load_store(paths);
	let records = store
		.games
		.entry(user_dir.display().to_string())
		.or_default();
	records.retain(|r| !r.source.same_mod(&record.source));
	records.push(record);
	records.sort_by_cached_key(|r| r.name.to_lowercase());
	let bytes = serde_json::to_vec_pretty(&store).map_err(std::io::Error::other)?;
	let path = file(paths);
	let tmp = path.with_extension("json.tmp");
	std::fs::write(&tmp, bytes)?;
	std::fs::rename(&tmp, &path)
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn records_replace_the_same_mod() {
		let root = tempfile::tempdir().unwrap();
		let paths = AppPaths::under(root.path());
		paths.ensure_exist().unwrap();
		let game = Path::new("/games/The Sims 4");
		let entry = |file_id| Record {
			source: Source::Curseforge { mod_id: 5, file_id },
			name: "Mod".into(),
			version: format!("v{file_id}"),
			files: vec![PathBuf::from("Mod/a.package")],
			installed: 0,
		};
		record(&paths, game, entry(1)).unwrap();
		record(&paths, game, entry(2)).unwrap();
		let records = load(&paths, game);
		assert_eq!(records, [entry(2)]);
		assert!(load(&paths, Path::new("/other")).is_empty());
	}
}
