//! What is in the Mods folder, grouped by the folder each file sits in.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::dbpf::{self, types};
use crate::script;

/// The default Resource.cfg loads packages up to five folders deep.
pub const MAX_PACKAGE_DEPTH: usize = 5;
/// The game loads scripts from Mods and from one folder below it.
pub const MAX_SCRIPT_DEPTH: usize = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum PackageKind {
	Cas,
	Objects,
	Animations,
	Other,
	Empty,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileKind {
	Package { kind: PackageKind, resources: usize },
	Script { modules: usize },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Problem {
	/// The game does not load the file from this deep.
	TooDeep { depth: usize, max: usize },
	/// The file could not be read as a package or a script.
	Broken(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModFile {
	/// Relative to the Mods folder.
	pub path: PathBuf,
	/// `None` when the file is broken.
	pub kind: Option<FileKind>,
	pub size: u64,
	/// Seconds since the Unix epoch.
	pub modified: i64,
	pub problem: Option<Problem>,
}

impl ModFile {
	pub fn is_script(&self) -> bool {
		is_script(&self.path)
	}
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ModKind {
	Script,
	Mixed,
	Package(PackageKind),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mod {
	pub name: String,
	/// The folder relative to Mods; empty for a loose file in Mods itself.
	pub folder: PathBuf,
	pub files: Vec<ModFile>,
}

impl Mod {
	pub fn size(&self) -> u64 {
		self.files.iter().map(|f| f.size).sum()
	}

	pub fn modified(&self) -> i64 {
		self.files.iter().map(|f| f.modified).max().unwrap_or(0)
	}

	pub fn problems(&self) -> usize {
		self.files.iter().filter(|f| f.problem.is_some()).count()
	}

	/// Scripts and packages together count as mixed; packages take the kind most of them have.
	pub fn kind(&self) -> ModKind {
		let scripts = self.files.iter().filter(|f| f.is_script()).count();
		if scripts == self.files.len() {
			return ModKind::Script;
		}
		if scripts > 0 {
			return ModKind::Mixed;
		}
		let mut counts: BTreeMap<PackageKind, usize> = BTreeMap::new();
		for file in &self.files {
			if let Some(FileKind::Package { kind, .. }) = file.kind {
				*counts.entry(kind).or_default() += 1;
			}
		}
		let kind = counts
			.into_iter()
			.max_by(|a, b| a.1.cmp(&b.1).then(b.0.cmp(&a.0)))
			.map_or(PackageKind::Other, |(kind, _)| kind);
		ModKind::Package(kind)
	}
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ModList {
	pub mods: Vec<Mod>,
	/// Files that are neither packages nor scripts: configs, logs, readmes.
	pub other_files: usize,
}

impl ModList {
	pub fn files(&self) -> usize {
		self.mods.iter().map(|m| m.files.len()).sum()
	}

	pub fn problems(&self) -> usize {
		self.mods.iter().map(Mod::problems).sum()
	}
}

fn has_extension(path: &Path, extension: &str) -> bool {
	path.extension()
		.is_some_and(|e| e.eq_ignore_ascii_case(extension))
}

fn is_script(path: &Path) -> bool {
	has_extension(path, "ts4script")
}

fn is_package(path: &Path) -> bool {
	has_extension(path, "package")
}

/// Reads every package index and script file list under `mods_dir`.
pub fn scan(mods_dir: &Path) -> std::io::Result<ModList> {
	std::fs::read_dir(mods_dir)?;
	let mut files = Vec::new();
	let mut other_files = 0;
	walk(mods_dir, mods_dir, 0, &mut files, &mut other_files);

	let mut groups: BTreeMap<PathBuf, Vec<ModFile>> = BTreeMap::new();
	let mut loose = Vec::new();
	for file in files {
		match file.path.parent() {
			Some(folder) if !folder.as_os_str().is_empty() => {
				groups.entry(folder.to_path_buf()).or_default().push(file);
			}
			_ => loose.push(file),
		}
	}
	let mut mods: Vec<Mod> = groups
		.into_iter()
		.map(|(folder, files)| Mod {
			name: folder
				.file_name()
				.map(|n| n.to_string_lossy().into_owned())
				.unwrap_or_default(),
			folder,
			files,
		})
		.collect();
	mods.extend(loose.into_iter().map(|file| {
		Mod {
			name: file
				.path
				.file_stem()
				.map(|n| n.to_string_lossy().into_owned())
				.unwrap_or_default(),
			folder: PathBuf::new(),
			files: vec![file],
		}
	}));
	mods.sort_by_cached_key(|m| (m.name.to_lowercase(), m.folder.clone()));
	Ok(ModList { mods, other_files })
}

/// Symlinked folders are followed, so a loop must end somewhere.
const MAX_WALK_DEPTH: usize = 32;

fn walk(root: &Path, dir: &Path, depth: usize, files: &mut Vec<ModFile>, other_files: &mut usize) {
	if depth > MAX_WALK_DEPTH {
		return;
	}
	let Ok(read) = std::fs::read_dir(dir) else {
		tracing::warn!("could not read {}", dir.display());
		return;
	};
	let mut entries: Vec<_> = read.flatten().collect();
	entries.sort_by_key(|e| e.file_name());
	for entry in entries {
		let path = entry.path();
		let Ok(meta) = std::fs::metadata(&path) else {
			continue;
		};
		if meta.is_dir() {
			walk(root, &path, depth + 1, files, other_files);
		} else if is_package(&path) || is_script(&path) {
			let relative = path.strip_prefix(root).unwrap_or(&path).to_path_buf();
			files.push(read_file(&path, relative, &meta));
		} else if !path
			.file_name()
			.is_some_and(|n| n.eq_ignore_ascii_case("Resource.cfg"))
		{
			*other_files += 1;
		}
	}
}

fn read_file(path: &Path, relative: PathBuf, meta: &std::fs::Metadata) -> ModFile {
	let modified = meta
		.modified()
		.ok()
		.and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
		.map_or(0, |d| d.as_secs() as i64);
	let depth = relative.components().count().saturating_sub(1);
	let script = is_script(path);
	let read = if script {
		script::read_contents(path)
			.map(|c| FileKind::Script { modules: c.modules })
			.map_err(|e| e.to_string())
	} else {
		dbpf::read_index(path)
			.map(|keys| FileKind::Package {
				kind: package_kind(&keys),
				resources: keys.len(),
			})
			.map_err(|e| e.to_string())
	};
	let max = if script {
		MAX_SCRIPT_DEPTH
	} else {
		MAX_PACKAGE_DEPTH
	};
	let (kind, mut problem) = match read {
		Ok(kind) => (Some(kind), None),
		Err(error) => (None, Some(Problem::Broken(error))),
	};
	if depth > max {
		problem = Some(Problem::TooDeep { depth, max });
	}
	ModFile {
		path: relative,
		kind,
		size: meta.len(),
		modified,
		problem,
	}
}

fn package_kind(keys: &[dbpf::ResourceKey]) -> PackageKind {
	let has = |type_id: u32| keys.iter().any(|k| k.type_id == type_id);
	if keys.is_empty() {
		PackageKind::Empty
	} else if has(types::CAS_PART) {
		PackageKind::Cas
	} else if has(types::OBJECT_DEFINITION) || has(types::OBJECT_CATALOG) {
		PackageKind::Objects
	} else if has(types::ANIMATION_CLIP) {
		PackageKind::Animations
	} else {
		PackageKind::Other
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::dbpf::ResourceKey;

	fn key(type_id: u32) -> ResourceKey {
		ResourceKey {
			type_id,
			group: 0,
			instance: 1,
		}
	}

	fn write(path: &Path, data: &[u8]) {
		std::fs::create_dir_all(path.parent().unwrap()).unwrap();
		std::fs::write(path, data).unwrap();
	}

	#[test]
	fn groups_and_checks_files() {
		let temp = tempfile::tempdir().unwrap();
		let mods = temp.path();
		let cas = crate::dbpf::tests::package(&[key(types::CAS_PART)]);
		let object = crate::dbpf::tests::package(&[key(types::OBJECT_DEFINITION)]);
		let script = crate::script::tests::script(&["a/__init__.pyc"]);
		write(&mods.join("Resource.cfg"), b"Priority 500");
		write(&mods.join("loose.package"), &object);
		write(&mods.join("Hair/one.package"), &cas);
		write(&mods.join("Hair/two.PACKAGE"), &cas);
		write(&mods.join("Hair/readme.txt"), b"hi");
		write(&mods.join("Tool/tool.ts4script"), &script);
		write(&mods.join("Tool/tool.package"), &object);
		write(&mods.join("a/b/deep.ts4script"), &script);
		write(&mods.join("a/b/c/d/e/f/deep.package"), &cas);
		write(&mods.join("broken.package"), b"nope");

		let list = scan(mods).unwrap();
		let names: Vec<&str> = list.mods.iter().map(|m| m.name.as_str()).collect();
		assert_eq!(names, ["b", "broken", "f", "Hair", "loose", "Tool"]);
		assert_eq!(list.other_files, 1);
		assert_eq!(list.files(), 8);

		let find = |name: &str| list.mods.iter().find(|m| m.name == name).unwrap();
		assert_eq!(find("Hair").kind(), ModKind::Package(PackageKind::Cas));
		assert_eq!(find("Hair").files.len(), 2);
		assert_eq!(find("Tool").kind(), ModKind::Mixed);
		assert_eq!(find("loose").kind(), ModKind::Package(PackageKind::Objects));
		assert_eq!(find("loose").folder, PathBuf::new());
		assert_eq!(
			find("b").files[0].problem,
			Some(Problem::TooDeep { depth: 2, max: 1 })
		);
		assert_eq!(
			find("f").files[0].problem,
			Some(Problem::TooDeep { depth: 6, max: 5 })
		);
		assert!(matches!(
			find("broken").files[0].problem,
			Some(Problem::Broken(_))
		));
		assert_eq!(list.problems(), 3);
	}

	#[test]
	fn missing_folder_is_an_error() {
		let temp = tempfile::tempdir().unwrap();
		assert!(scan(&temp.path().join("Mods")).is_err());
	}
}
