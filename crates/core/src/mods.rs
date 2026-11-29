//! What is in the Mods folder, grouped by the folder each file sits in.

use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};

use rust_i18n::t;

use crate::dbpf::{self, types};
use crate::script;

/// The game only loads `*.package` and `*.ts4script`, so this suffix turns a file off.
pub const DISABLED_SUFFIX: &str = ".disabled";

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
	Script { modules: usize, roots: Vec<String> },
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
	/// Relative to the Mods folder, as on disk: with the suffix when disabled.
	pub path: PathBuf,
	pub enabled: bool,
	/// `None` when the file is broken.
	pub kind: Option<FileKind>,
	pub size: u64,
	/// Seconds since the Unix epoch.
	pub modified: i64,
	pub problem: Option<Problem>,
}

impl ModFile {
	pub fn is_script(&self) -> bool {
		is_script(&active_path(&self.path))
	}

	/// The file name without the disabled suffix.
	pub fn name(&self) -> String {
		active_path(&self.path)
			.file_name()
			.map(|n| n.to_string_lossy().into_owned())
			.unwrap_or_default()
	}
}

/// The path without the disabled suffix.
pub fn active_path(path: &Path) -> PathBuf {
	match path
		.to_str()
		.and_then(|p| strip_suffix_ignore_case(p, DISABLED_SUFFIX))
	{
		Some(active) => PathBuf::from(active),
		None => path.to_path_buf(),
	}
}

fn strip_suffix_ignore_case<'a>(text: &'a str, suffix: &str) -> Option<&'a str> {
	let split = text.len().checked_sub(suffix.len())?;
	let (head, tail) = (text.get(..split)?, text.get(split..)?);
	tail.eq_ignore_ascii_case(suffix).then_some(head)
}

fn is_disabled(path: &Path) -> bool {
	active_path(path) != path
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

	pub fn kind(&self) -> ModKind {
		kind_of(&self.files)
	}
}

/// Scripts and packages together count as mixed; packages take the kind most of them have.
pub fn kind_of<'a>(files: impl IntoIterator<Item = &'a ModFile>) -> ModKind {
	let mut total = 0;
	let mut scripts = 0;
	let mut counts: BTreeMap<PackageKind, usize> = BTreeMap::new();
	for file in files {
		total += 1;
		if file.is_script() {
			scripts += 1;
		} else if let Some(FileKind::Package { kind, .. }) = file.kind {
			*counts.entry(kind).or_default() += 1;
		}
	}
	if total == 0 {
		return ModKind::Package(PackageKind::Empty);
	}
	if scripts == total {
		return ModKind::Script;
	}
	if scripts > 0 {
		return ModKind::Mixed;
	}
	let kind = counts
		.into_iter()
		.max_by(|a, b| a.1.cmp(&b.1).then(b.0.cmp(&a.0)))
		.map_or(PackageKind::Other, |(kind, _)| kind);
	ModKind::Package(kind)
}

/// The text the game writes to a new Mods folder.
pub const DEFAULT_RESOURCE_CFG: &str = "Priority 500\r\nPackedFile *.package\r\nPackedFile */*.package\r\nPackedFile */*/*.package\r\nPackedFile */*/*/*.package\r\nPackedFile */*/*/*/*.package\r\nPackedFile */*/*/*/*/*.package\r\n";

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ResourceCfg {
	#[default]
	Default,
	/// The game writes a new one at start.
	Missing,
	/// Someone edited it; packages may load from other depths.
	Changed,
}

fn check_resource_cfg(mods_dir: &Path) -> ResourceCfg {
	let Ok(text) = std::fs::read_to_string(mods_dir.join("Resource.cfg")) else {
		return ResourceCfg::Missing;
	};
	let lines = |text: &str| -> Vec<String> {
		text.lines()
			.map(|l| l.split_whitespace().collect::<Vec<_>>().join(" "))
			.filter(|l| !l.is_empty())
			.map(|l| l.to_lowercase())
			.collect()
	};
	if lines(&text) == lines(DEFAULT_RESOURCE_CFG) {
		ResourceCfg::Default
	} else {
		ResourceCfg::Changed
	}
}

/// Writes the default Resource.cfg; an edited one is kept as Resource.cfg.bak.
pub fn restore_resource_cfg(mods_dir: &Path) -> std::io::Result<()> {
	let path = mods_dir.join("Resource.cfg");
	if path.exists() {
		std::fs::copy(&path, mods_dir.join("Resource.cfg.bak"))?;
	}
	std::fs::write(&path, DEFAULT_RESOURCE_CFG)
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ModList {
	pub mods: Vec<Mod>,
	pub resource_cfg: ResourceCfg,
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
			name: active_path(&file.path)
				.file_stem()
				.map(|n| n.to_string_lossy().into_owned())
				.unwrap_or_default(),
			folder: PathBuf::new(),
			files: vec![file],
		}
	}));
	mods.sort_by_cached_key(|m| (m.name.to_lowercase(), m.folder.clone()));
	Ok(ModList {
		mods,
		other_files,
		resource_cfg: check_resource_cfg(mods_dir),
	})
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
		} else if is_package(&active_path(&path)) || is_script(&active_path(&path)) {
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
	let enabled = !is_disabled(path);
	let script = is_script(&active_path(path));
	let read = if script {
		script::read_contents(path)
			.map(|c| FileKind::Script {
				modules: c.modules,
				roots: c.roots,
			})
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
	// The game skips a disabled file anyway, so its depth does not matter.
	if enabled && depth > max {
		problem = Some(Problem::TooDeep { depth, max });
	}
	ModFile {
		path: relative,
		enabled,
		kind,
		size: meta.len(),
		modified,
		problem,
	}
}

/// Adds or removes the disabled suffix of each file; returns one message per file that failed.
pub fn set_enabled(mods_dir: &Path, files: &[PathBuf], enabled: bool) -> Vec<String> {
	let mut errors = Vec::new();
	for relative in files {
		if !is_inside(relative) {
			errors.push(t!("toggle.outside", path = relative.display()).into_owned());
			continue;
		}
		let path = mods_dir.join(relative);
		if is_disabled(&path) != enabled {
			continue;
		}
		let target = if enabled {
			active_path(&path)
		} else {
			let mut name = path.clone().into_os_string();
			name.push(DISABLED_SUFFIX);
			PathBuf::from(name)
		};
		if target.exists() {
			errors.push(t!("toggle.exists", path = target.display()).into_owned());
			continue;
		}
		if let Err(e) = std::fs::rename(&path, &target) {
			errors.push(t!("toggle.failed", path = path.display(), error = e).into_owned());
		}
	}
	errors
}

/// Moves files that sit too deep to a depth the game loads; returns one message per file that failed.
pub fn fix_depth(mods_dir: &Path, files: &[PathBuf]) -> Vec<String> {
	let mut errors = Vec::new();
	for relative in files {
		if !is_inside(relative) {
			errors.push(t!("toggle.outside", path = relative.display()).into_owned());
			continue;
		}
		let max = if is_script(&active_path(relative)) {
			MAX_SCRIPT_DEPTH
		} else {
			MAX_PACKAGE_DEPTH
		};
		let target = crate::install::fit_depth(relative, max);
		if target == *relative {
			continue;
		}
		let (from, to) = (mods_dir.join(relative), mods_dir.join(&target));
		if to.exists() {
			errors.push(t!("toggle.exists", path = to.display()).into_owned());
			continue;
		}
		let moved = to
			.parent()
			.map_or(Ok(()), std::fs::create_dir_all)
			.and_then(|()| std::fs::rename(&from, &to));
		if let Err(e) = moved {
			errors.push(t!("toggle.failed", path = from.display(), error = e).into_owned());
		}
	}
	errors
}

/// Sends files and folders to the desktop trash, so they can be brought back.
pub fn trash(mods_dir: &Path, paths: &[PathBuf]) -> Vec<String> {
	let mut errors = Vec::new();
	for relative in paths {
		if !is_inside(relative) {
			errors.push(t!("toggle.outside", path = relative.display()).into_owned());
			continue;
		}
		let path = mods_dir.join(relative);
		if let Err(e) = ::trash::delete(&path) {
			errors.push(t!("trash.failed", path = path.display(), error = e).into_owned());
		}
	}
	errors
}

fn is_inside(relative: &Path) -> bool {
	relative.components().next().is_some()
		&& relative
			.components()
			.all(|c| matches!(c, Component::Normal(_)))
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
	fn disabled_files() {
		let temp = tempfile::tempdir().unwrap();
		let mods = temp.path();
		let cas = crate::dbpf::tests::package(&[key(types::CAS_PART)]);
		write(&mods.join("Hair/one.package"), &cas);
		write(&mods.join("a/b/c/d/e/f/deep.package.DISABLED"), &cas);

		let list = scan(mods).unwrap();
		let deep = &list.mods.iter().find(|m| m.name == "f").unwrap().files[0];
		assert!(!deep.enabled);
		assert_eq!(deep.name(), "deep.package");
		assert_eq!(deep.problem, None);

		let one = PathBuf::from("Hair/one.package");
		assert!(set_enabled(mods, std::slice::from_ref(&one), false).is_empty());
		assert!(mods.join("Hair/one.package.disabled").exists());
		let disabled = PathBuf::from("Hair/one.package.disabled");
		assert!(set_enabled(mods, std::slice::from_ref(&disabled), false).is_empty());
		assert!(set_enabled(mods, std::slice::from_ref(&disabled), true).is_empty());
		assert!(mods.join("Hair/one.package").exists());

		write(&mods.join("Hair/one.package.disabled"), &cas);
		assert_eq!(set_enabled(mods, &[one], false).len(), 1);
		assert_eq!(
			set_enabled(mods, &[PathBuf::from("../x.package")], false).len(),
			1
		);
	}

	#[test]
	fn moves_files_up_and_checks_resource_cfg() {
		let temp = tempfile::tempdir().unwrap();
		let mods = temp.path();
		write(&mods.join("WW/DLC/Pack/Kink/k.ts4script"), b"s");
		let errors = fix_depth(mods, &[PathBuf::from("WW/DLC/Pack/Kink/k.ts4script")]);
		assert!(errors.is_empty(), "{errors:?}");
		assert!(mods.join("Kink/k.ts4script").exists());

		assert_eq!(check_resource_cfg(mods), ResourceCfg::Missing);
		write(
			&mods.join("Resource.cfg"),
			b"Priority 500\nPackedFile *.package\n",
		);
		assert_eq!(check_resource_cfg(mods), ResourceCfg::Changed);
		restore_resource_cfg(mods).unwrap();
		assert_eq!(check_resource_cfg(mods), ResourceCfg::Default);
		assert!(mods.join("Resource.cfg.bak").exists());
	}

	#[test]
	fn missing_folder_is_an_error() {
		let temp = tempfile::tempdir().unwrap();
		assert!(scan(&temp.path().join("Mods")).is_err());
	}
}
