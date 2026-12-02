//! Mods kept in a storage folder next to the game and laid out into Mods as copies or links.
//!
//! Only `.package` and `.ts4script` files are managed. Anything else in Mods, like configs and
//! logs that mods write next to themselves, belongs to nobody and is never touched.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path, PathBuf};

use rust_i18n::t;
use serde::{Deserialize, Serialize};

use crate::installed::Source;
use crate::mods;

const LIBRARY_FILE: &str = "library.json";
const DEPLOYED_FILE: &str = "deployed.json";
const MODS_DIR: &str = "mods";

#[derive(Debug, thiserror::Error)]
pub enum Error {
	#[error("{}", t!("err.io", path = .path.display(), source = .source))]
	Io {
		path: PathBuf,
		#[source]
		source: std::io::Error,
	},
	#[error("{}", t!("lib.parse", path = .path.display(), error = .error))]
	Parse { path: PathBuf, error: String },
	#[error("{}", t!("lib.exists", path = .0.display()))]
	Exists(PathBuf),
	#[error("{}", t!("lib.missing_mod", id = .0))]
	MissingMod(String),
	#[error("{}", t!("lib.cannot_link", error = .0))]
	CannotLink(String),
	#[error("{}", .0)]
	Install(String),
	#[error("{}", .0)]
	Profile(String),
}

fn io(path: &Path) -> impl FnOnce(std::io::Error) -> Error + '_ {
	move |source| Error::Io {
		path: path.to_path_buf(),
		source,
	}
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LibMod {
	/// The folder under `mods/`; follows the name when the mod is renamed.
	pub id: String,
	pub name: String,
	pub enabled: bool,
	/// Files of this mod kept out of Mods, relative to Mods.
	#[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
	pub disabled_files: BTreeSet<PathBuf>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub source: Option<Source>,
	#[serde(default, skip_serializing_if = "String::is_empty")]
	pub version: String,
	/// Seconds since the Unix epoch.
	#[serde(default)]
	pub added: i64,
	/// A heading in the order, like the separators of MO2: no folder, no files. The mods
	/// after it, up to the next one, are its group.
	#[serde(default, skip_serializing_if = "std::ops::Not::not")]
	pub separator: bool,
	/// The list shows the group folded.
	#[serde(default, skip_serializing_if = "std::ops::Not::not")]
	pub collapsed: bool,
	/// The group's mods move with the separator when it is dragged.
	#[serde(default, skip_serializing_if = "std::ops::Not::not")]
	pub locked: bool,
}

/// Separator ids start with this; mod folder names never do.
const SEPARATOR_PREFIX: &str = ":separator:";

/// What a profile remembers: which mods are on and which of their files are off.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProfileState {
	pub enabled: BTreeSet<String>,
	#[serde(skip_serializing_if = "BTreeMap::is_empty")]
	pub disabled_files: BTreeMap<String, BTreeSet<PathBuf>>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
struct Stored {
	/// Later mods win when two have a file at the same path.
	mods: Vec<LibMod>,
	profiles: BTreeMap<String, ProfileState>,
	active_profile: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Method {
	/// A copy that shares the data until one side changes (btrfs, XFS).
	Reflink,
	Hardlink,
	Symlink,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct DeployedFile {
	mod_id: String,
	method: Method,
	/// Of the storage file when it was laid out, to notice an update.
	size: u64,
	mtime: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DeployReport {
	pub added: usize,
	pub removed: usize,
	/// Paths where a file the manager does not own is in the way.
	pub blocked: Vec<PathBuf>,
	pub errors: Vec<String>,
	pub method: Option<Method>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Library {
	pub root: PathBuf,
	pub mods: Vec<LibMod>,
	pub profiles: BTreeMap<String, ProfileState>,
	pub active_profile: String,
}

/// Inside the game folder next to Mods: same disk, and it moves and backs up with the saves.
/// The game reads only Mods and its own files there, so it never sees this folder.
pub fn default_root(user_dir: &Path) -> PathBuf {
	user_dir.join("Mods Library")
}

fn now() -> i64 {
	std::time::SystemTime::now()
		.duration_since(std::time::UNIX_EPOCH)
		.map_or(0, |d| d.as_secs() as i64)
}

fn mtime(meta: &std::fs::Metadata) -> i64 {
	meta.modified()
		.ok()
		.and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
		.map_or(0, |d| d.as_secs() as i64)
}

fn is_managed(path: &Path) -> bool {
	mods::active_path(path)
		.extension()
		.is_some_and(|e| e.eq_ignore_ascii_case("package") || e.eq_ignore_ascii_case("ts4script"))
}

fn is_inside(relative: &Path) -> bool {
	relative.components().next().is_some()
		&& relative
			.components()
			.all(|c| matches!(c, Component::Normal(_)))
}

impl Library {
	pub fn exists(root: &Path) -> bool {
		root.join(LIBRARY_FILE).is_file()
	}

	pub fn open(root: &Path) -> Result<Self, Error> {
		let path = root.join(LIBRARY_FILE);
		let bytes = std::fs::read(&path).map_err(io(&path))?;
		let stored: Stored = serde_json::from_slice(&bytes).map_err(|e| Error::Parse {
			path: path.clone(),
			error: e.to_string(),
		})?;
		Ok(Self {
			root: root.to_path_buf(),
			mods: stored.mods,
			profiles: stored.profiles,
			active_profile: stored.active_profile,
		})
	}

	pub fn save(&self) -> Result<(), Error> {
		let stored = Stored {
			mods: self.mods.clone(),
			profiles: self.profiles.clone(),
			active_profile: self.active_profile.clone(),
		};
		write_json(&self.root.join(LIBRARY_FILE), &stored)
	}

	pub fn mod_dir(&self, id: &str) -> PathBuf {
		self.root.join(MODS_DIR).join(id)
	}

	pub fn get(&self, id: &str) -> Option<&LibMod> {
		self.mods.iter().find(|m| m.id == id)
	}

	fn get_mut(&mut self, id: &str) -> Result<&mut LibMod, Error> {
		self.mods
			.iter_mut()
			.find(|m| m.id == id)
			.ok_or_else(|| Error::MissingMod(id.to_owned()))
	}

	/// Managed files of a mod, relative to Mods.
	pub fn files(&self, id: &str) -> Vec<PathBuf> {
		let dir = self.mod_dir(id);
		let mut out = Vec::new();
		collect(&dir, &dir, &mut out);
		out.sort();
		out
	}

	/// Which file the game should see at each path, and from which mod.
	fn wanted(&self) -> BTreeMap<PathBuf, String> {
		let mut wanted = BTreeMap::new();
		for m in self.mods.iter().filter(|m| m.enabled) {
			for file in self.files(&m.id) {
				if !m.disabled_files.contains(&file) {
					wanted.insert(file, m.id.clone());
				}
			}
		}
		wanted
	}

	/// The mod whose file the game sees at `relative`, if any.
	pub fn owner_of(&self, relative: &Path) -> Option<String> {
		let relative = mods::active_path(relative);
		self.mods.iter().rev().find_map(|m| {
			self.mod_dir(&m.id)
				.join(&relative)
				.is_file()
				.then(|| m.id.clone())
		})
	}

	/// Makes Mods match the library; files nobody manages stay as they are.
	pub fn deploy(&self, mods_dir: &Path) -> DeployReport {
		let mut report = DeployReport::default();
		let mut deployed = load_deployed(&self.root);
		let wanted = self.wanted();

		let stale: Vec<PathBuf> = deployed
			.iter()
			.filter(|(path, record)| wanted.get(*path) != Some(&record.mod_id))
			.map(|(path, _)| path.clone())
			.collect();
		for path in stale {
			let target = mods_dir.join(&path);
			match std::fs::symlink_metadata(&target) {
				Ok(_) => match std::fs::remove_file(&target) {
					Ok(()) => {
						report.removed += 1;
						remove_empty_parents(&target, mods_dir);
						deployed.remove(&path);
					}
					Err(e) => report
						.errors
						.push(t!("err.io", path = target.display(), source = e).into_owned()),
				},
				Err(_) => {
					deployed.remove(&path);
				}
			}
		}

		for (path, id) in &wanted {
			let source = self.mod_dir(id).join(path);
			let Ok(meta) = std::fs::metadata(&source) else {
				continue;
			};
			let target = mods_dir.join(path);
			let ours = deployed.get(path);
			let present = std::fs::symlink_metadata(&target).is_ok();
			if let Some(record) = ours
				&& present
				&& record.size == meta.len()
				&& record.mtime == mtime(&meta)
			{
				continue;
			}
			if present {
				if ours.is_none() {
					report.blocked.push(path.clone());
					continue;
				}
				if let Err(e) = std::fs::remove_file(&target) {
					report
						.errors
						.push(t!("err.io", path = target.display(), source = e).into_owned());
					continue;
				}
			}
			match place(&source, &target) {
				Ok(method) => {
					report.added += 1;
					report.method.get_or_insert(method);
					deployed.insert(
						path.clone(),
						DeployedFile {
							mod_id: id.clone(),
							method,
							size: meta.len(),
							mtime: mtime(&meta),
						},
					);
				}
				Err(e) => report
					.errors
					.push(t!("err.io", path = target.display(), source = e).into_owned()),
			}
		}
		if let Err(e) = write_json(&self.root.join(DEPLOYED_FILE), &deployed) {
			report.errors.push(e.to_string());
		}
		report
	}

	/// Paths in Mods the manager laid out.
	pub fn deployed_paths(&self) -> BTreeSet<PathBuf> {
		load_deployed(&self.root).into_keys().collect()
	}

	pub fn set_enabled(&mut self, id: &str, enabled: bool) -> Result<(), Error> {
		self.get_mut(id)?.enabled = enabled;
		Ok(())
	}

	/// Switching every file of a mod switches the mod itself, so a folder turned off in
	/// Mods shows as an off mod in the library rather than one with all files off.
	pub fn set_files_enabled(
		&mut self,
		id: &str,
		paths: &[PathBuf],
		enabled: bool,
	) -> Result<(), Error> {
		let covered: BTreeSet<PathBuf> = paths.iter().map(|p| mods::active_path(p)).collect();
		let files = self.files(id);
		let whole = !files.is_empty()
			&& files
				.iter()
				.all(|f| covered.contains(&mods::active_path(f)));
		if whole {
			self.set_enabled(id, enabled)?;
			if !enabled {
				return Ok(());
			}
		}
		paths
			.iter()
			.try_for_each(|path| self.set_file_enabled(id, path, enabled))
	}

	/// `relative` is the file's path in Mods, with or without the disabled suffix.
	pub fn set_file_enabled(
		&mut self,
		id: &str,
		relative: &Path,
		enabled: bool,
	) -> Result<(), Error> {
		let relative = mods::active_path(relative);
		let m = self.get_mut(id)?;
		if enabled {
			m.disabled_files.remove(&relative);
		} else {
			m.disabled_files.insert(relative);
		}
		Ok(())
	}

	pub fn rename(&mut self, id: &str, name: &str) -> Result<(), Error> {
		let name = name.trim();
		if !name.is_empty() {
			self.get_mut(id)?.name = name.to_owned();
		}
		Ok(())
	}

	/// Renames the mod and its folders: the one in the library and, when all its files sit
	/// in one folder, that folder in Mods. Deploy afterwards moves the files in Mods.
	pub fn rename_with_folders(&mut self, id: &str, name: &str) -> Result<String, Error> {
		self.rename(id, name)?;
		let name = name.trim();
		let wanted = folder_name(name);
		if name.is_empty() || self.get(id).is_some_and(|m| m.separator) {
			return Ok(id.to_owned());
		}
		let dir = self.mod_dir(id);
		if let Some(top) = single_folder(&dir)
			&& top != wanted
			&& !dir.join(&wanted).exists()
		{
			std::fs::rename(dir.join(&top), dir.join(&wanted)).map_err(io(&dir.join(&top)))?;
			let moved = |path: &PathBuf| match path.strip_prefix(&top) {
				Ok(rest) => Path::new(&wanted).join(rest),
				Err(_) => path.clone(),
			};
			let m = self.get_mut(id)?;
			m.disabled_files = m.disabled_files.iter().map(moved).collect();
			for profile in self.profiles.values_mut() {
				if let Some(files) = profile.disabled_files.get_mut(id) {
					*files = files.iter().map(moved).collect();
				}
			}
		}
		if wanted == id {
			return Ok(id.to_owned());
		}
		let new = self.new_id(name);
		std::fs::rename(&dir, self.mod_dir(&new)).map_err(io(&dir))?;
		self.get_mut(id)?.id = new.clone();
		for profile in self.profiles.values_mut() {
			if profile.enabled.remove(id) {
				profile.enabled.insert(new.clone());
			}
			if let Some(files) = profile.disabled_files.remove(id) {
				profile.disabled_files.insert(new.clone(), files);
			}
		}
		Ok(new)
	}

	/// Moves a mod to `index` in the order; later mods win.
	pub fn move_to(&mut self, id: &str, index: usize) -> Result<(), Error> {
		let from = self
			.mods
			.iter()
			.position(|m| m.id == id)
			.ok_or_else(|| Error::MissingMod(id.to_owned()))?;
		let m = self.mods.remove(from);
		let index = index.min(self.mods.len());
		self.mods.insert(index, m);
		Ok(())
	}

	/// The rows the block passes over keep their order; `slot` past the end puts it last.
	pub fn move_many_to(&mut self, ids: &[String], slot: usize) -> Result<(), Error> {
		if let Some(id) = ids.iter().find(|id| self.get(id).is_none()) {
			return Err(Error::MissingMod(id.clone()));
		}
		// What the block lands before, found again once the block is out.
		let anchor = self
			.mods
			.iter()
			.skip(slot)
			.find(|m| !ids.contains(&m.id))
			.map(|m| m.id.clone());
		let (block, rest): (Vec<LibMod>, Vec<LibMod>) = std::mem::take(&mut self.mods)
			.into_iter()
			.partition(|m| ids.contains(&m.id));
		self.mods = rest;
		let at = anchor
			.and_then(|a| self.mods.iter().position(|m| m.id == a))
			.unwrap_or(self.mods.len());
		self.mods.splice(at..at, block);
		Ok(())
	}

	pub fn set_source(
		&mut self,
		id: &str,
		source: Option<Source>,
		version: String,
	) -> Result<(), Error> {
		let m = self.get_mut(id)?;
		m.source = source;
		m.version = version;
		Ok(())
	}

	/// A new separator at `index` in the order, or at the end.
	pub fn add_separator(&mut self, name: &str, index: Option<usize>) -> String {
		let id = (1..)
			.map(|n| format!("{SEPARATOR_PREFIX}{n}"))
			.find(|id| self.get(id).is_none())
			.unwrap_or_default();
		let entry = LibMod {
			id: id.clone(),
			name: name.trim().to_owned(),
			enabled: true,
			disabled_files: BTreeSet::new(),
			source: None,
			version: String::new(),
			added: now(),
			separator: true,
			collapsed: false,
			locked: false,
		};
		let index = index.unwrap_or(self.mods.len()).min(self.mods.len());
		self.mods.insert(index, entry);
		id
	}

	/// The mods after separator `id`, up to the next separator.
	pub fn group(&self, id: &str) -> Vec<String> {
		self.mods
			.iter()
			.skip_while(|m| m.id != id)
			.skip(1)
			.take_while(|m| !m.separator)
			.map(|m| m.id.clone())
			.collect()
	}

	pub fn set_group_enabled(&mut self, id: &str, enabled: bool) -> Result<(), Error> {
		for member in self.group(id) {
			self.set_enabled(&member, enabled)?;
		}
		Ok(())
	}

	/// Puts mod `id` at the end of separator `group`'s mods, or at the very top for `None`.
	pub fn move_to_group(&mut self, id: &str, group: Option<&str>) -> Result<(), Error> {
		let m = self
			.mods
			.iter()
			.position(|m| m.id == id)
			.map(|ix| self.mods.remove(ix))
			.ok_or_else(|| Error::MissingMod(id.to_owned()))?;
		let index = match group {
			None => 0,
			Some(group) => {
				let start = self
					.mods
					.iter()
					.position(|m| m.id == group)
					.ok_or_else(|| Error::MissingMod(group.to_owned()))?;
				start
					+ 1
					+ self.mods[start + 1..]
						.iter()
						.take_while(|m| !m.separator)
						.count()
			}
		};
		self.mods.insert(index, m);
		Ok(())
	}

	/// Moves a separator and its group as one block so it lands before what is at `slot` now;
	/// `slot` past the end puts it last.
	pub fn move_group_to(&mut self, id: &str, slot: usize) -> Result<(), Error> {
		let start = self
			.mods
			.iter()
			.position(|m| m.id == id)
			.ok_or_else(|| Error::MissingMod(id.to_owned()))?;
		let len = 1 + self.group(id).len();
		if (start..=start + len).contains(&slot) {
			return Ok(());
		}
		let block: Vec<LibMod> = self.mods.drain(start..start + len).collect();
		let at = if slot > start { slot - len } else { slot }.min(self.mods.len());
		self.mods.splice(at..at, block);
		Ok(())
	}

	/// Orders the mods of separator `id`'s group by name, or the mods above the first
	/// separator for `None`. Separators and other groups stay where they are.
	pub fn sort_group(&mut self, id: Option<&str>) -> Result<(), Error> {
		let start = match id {
			Some(id) => {
				self.mods
					.iter()
					.position(|m| m.id == id)
					.ok_or_else(|| Error::MissingMod(id.to_owned()))?
					+ 1
			}
			None => 0,
		};
		let len = self.mods[start..]
			.iter()
			.take_while(|m| !m.separator)
			.count();
		self.mods[start..start + len].sort_by_cached_key(|m| m.name.to_lowercase());
		Ok(())
	}

	/// Every group sorted on its own, the mods above the first separator too.
	pub fn sort_all_groups(&mut self) {
		let separators: Vec<String> = self
			.mods
			.iter()
			.filter(|m| m.separator)
			.map(|m| m.id.clone())
			.collect();
		let _ = self.sort_group(None);
		for id in separators {
			let _ = self.sort_group(Some(&id));
		}
	}

	pub fn set_locked(&mut self, id: &str, locked: bool) -> Result<(), Error> {
		self.get_mut(id)?.locked = locked;
		Ok(())
	}

	pub fn set_collapsed(&mut self, id: &str, collapsed: bool) -> Result<(), Error> {
		self.get_mut(id)?.collapsed = collapsed;
		Ok(())
	}

	/// Sends the mod's folder to the trash; deploy afterwards takes its files out of Mods.
	pub fn remove(&mut self, id: &str) -> Result<(), Error> {
		let dir = self.mod_dir(id);
		if dir.exists() {
			::trash::delete(&dir).map_err(|e| Error::Io {
				path: dir.clone(),
				source: std::io::Error::other(e.to_string()),
			})?;
		}
		self.mods.retain(|m| m.id != id);
		for profile in self.profiles.values_mut() {
			profile.enabled.remove(id);
			profile.disabled_files.remove(id);
		}
		Ok(())
	}

	/// A folder name from `name` that no other mod uses.
	fn new_id(&self, name: &str) -> String {
		let base = folder_name(name);
		let taken = |id: &str| self.mods.iter().any(|m| m.id == id) || self.mod_dir(id).exists();
		if !taken(&base) {
			return base;
		}
		(2..)
			.map(|n| format!("{base} ({n})"))
			.find(|id| !taken(id))
			.unwrap_or(base)
	}

	/// Puts a new mod with these files under management, moving them out of Mods.
	///
	/// `files` are paths in Mods, a disabled suffix included where it is on disk.
	pub fn adopt(
		&mut self,
		mods_dir: &Path,
		name: &str,
		files: &[PathBuf],
	) -> Result<String, Error> {
		let id = self.new_id(name);
		let dir = self.mod_dir(&id);
		let mut disabled = BTreeSet::new();
		let mut moved = 0;
		for relative in files.iter().filter(|f| is_inside(f) && is_managed(f)) {
			let active = mods::active_path(relative);
			if active != *relative {
				disabled.insert(active.clone());
			}
			let target = dir.join(&active);
			if let Some(parent) = target.parent() {
				std::fs::create_dir_all(parent).map_err(io(parent))?;
			}
			let from = mods_dir.join(relative);
			move_file(&from, &target).map_err(io(&from))?;
			remove_empty_parents(&from, mods_dir);
			moved += 1;
		}
		if moved == 0 {
			return Err(Error::MissingMod(name.to_owned()));
		}
		self.mods.push(LibMod {
			id: id.clone(),
			name: name.to_owned(),
			enabled: true,
			disabled_files: disabled,
			source: None,
			version: String::new(),
			added: now(),
			separator: false,
			collapsed: false,
			locked: false,
		});
		Ok(id)
	}

	/// Saves the current state into the active profile, then turns `name` on.
	pub fn switch_profile(&mut self, name: &str) -> Result<(), Error> {
		let target = self
			.profiles
			.get(name)
			.cloned()
			.ok_or_else(|| Error::MissingMod(name.to_owned()))?;
		let current = self.state();
		self.profiles.insert(self.active_profile.clone(), current);
		for m in &mut self.mods {
			m.enabled = target.enabled.contains(&m.id);
			m.disabled_files = target
				.disabled_files
				.get(&m.id)
				.cloned()
				.unwrap_or_default();
		}
		self.active_profile = name.to_owned();
		Ok(())
	}

	pub fn state(&self) -> ProfileState {
		ProfileState {
			enabled: self
				.mods
				.iter()
				.filter(|m| m.enabled)
				.map(|m| m.id.clone())
				.collect(),
			disabled_files: self
				.mods
				.iter()
				.filter(|m| !m.disabled_files.is_empty())
				.map(|m| (m.id.clone(), m.disabled_files.clone()))
				.collect(),
		}
	}

	/// Puts every managed file back into Mods as an ordinary file and drops the library.
	pub fn undo(self, mods_dir: &Path) -> Vec<String> {
		let mut errors = Vec::new();
		let deployed = load_deployed(&self.root);
		let wanted = self.wanted();
		for m in &self.mods {
			for relative in self.files(&m.id) {
				let source = self.mod_dir(&m.id).join(&relative);
				let shown = wanted.get(&relative) == Some(&m.id);
				let result = if shown {
					let target = mods_dir.join(&relative);
					match deployed.get(&relative).map(|d| d.method) {
						// The file in Mods is already a full file of its own.
						Some(Method::Reflink | Method::Hardlink) if target.is_file() => {
							std::fs::remove_file(&source)
						}
						_ => std::fs::remove_file(&target)
							.or_else(|e| match e.kind() {
								std::io::ErrorKind::NotFound => Ok(()),
								_ => Err(e),
							})
							.and_then(|()| move_file(&source, &target)),
					}
				} else {
					let mut name = mods_dir.join(&relative).into_os_string();
					name.push(mods::DISABLED_SUFFIX);
					let target = PathBuf::from(name);
					if target.exists() {
						Err(std::io::Error::other(t!("lib.taken").into_owned()))
					} else {
						move_file(&source, &target)
					}
				};
				if let Err(e) = result {
					errors.push(t!("err.io", path = source.display(), source = e).into_owned());
				}
			}
		}
		if errors.is_empty() {
			let _ = std::fs::remove_file(self.root.join(DEPLOYED_FILE));
			let _ = std::fs::remove_file(self.root.join(LIBRARY_FILE));
			remove_empty_tree(&self.root.join(MODS_DIR));
			let _ = std::fs::remove_dir(&self.root);
		}
		errors
	}
}

impl Library {
	/// Installs `source` as a new mod, or over `replace` keeping its place, state and name.
	pub fn install(
		&mut self,
		source: &Path,
		work_dir: &Path,
		log: &mut dyn FnMut(String),
		cancelled: &dyn Fn() -> bool,
		replace: Option<&str>,
	) -> Result<(String, crate::install::Report), Error> {
		let name = source
			.file_stem()
			.map(|n| n.to_string_lossy().into_owned())
			.unwrap_or_default();
		let staging = self
			.root
			.join(format!(".installing-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&staging);
		std::fs::create_dir_all(&staging).map_err(io(&staging))?;
		let report = crate::install::install(&staging, source, work_dir, log, cancelled)
			.map_err(|e| Error::Install(e.to_string()));
		let report = match report {
			Ok(report) => report,
			Err(e) => {
				let _ = std::fs::remove_dir_all(&staging);
				return Err(e);
			}
		};
		let id = match replace {
			Some(id) if self.get(id).is_some() => {
				let dir = self.mod_dir(id);
				let _ = std::fs::remove_dir_all(&dir);
				id.to_owned()
			}
			_ => {
				let folder = report
					.files
					.first()
					.and_then(|f| f.components().next())
					.filter(|_| report.files.iter().all(|f| f.components().count() > 1))
					.map(|c| c.as_os_str().to_string_lossy().into_owned())
					.unwrap_or(name);
				let id = self.new_id(&folder);
				self.mods.push(LibMod {
					id: id.clone(),
					name: folder,
					enabled: true,
					disabled_files: BTreeSet::new(),
					source: None,
					version: String::new(),
					added: now(),
					separator: false,
					collapsed: false,
					locked: false,
				});
				id
			}
		};
		let dir = self.mod_dir(&id);
		if let Some(parent) = dir.parent() {
			std::fs::create_dir_all(parent).map_err(io(parent))?;
		}
		std::fs::rename(&staging, &dir).map_err(io(&dir))?;
		Ok((id, report))
	}

	/// A new profile from the current state, made active.
	pub fn create_profile(&mut self, name: &str) -> Result<(), Error> {
		let name = self.free_profile_name(name)?;
		let state = self.state();
		self.profiles
			.insert(self.active_profile.clone(), state.clone());
		self.profiles.insert(name.clone(), state);
		self.active_profile = name;
		Ok(())
	}

	pub fn rename_profile(&mut self, from: &str, to: &str) -> Result<(), Error> {
		if from == to.trim() {
			return Ok(());
		}
		let to = self.free_profile_name(to)?;
		if self.active_profile == from {
			self.active_profile = to.clone();
		}
		if let Some(state) = self.profiles.remove(from) {
			self.profiles.insert(to, state);
		}
		Ok(())
	}

	/// Deleting the active profile switches to another one first.
	pub fn delete_profile(&mut self, name: &str) -> Result<(), Error> {
		let others: Vec<String> = self
			.profile_names()
			.into_iter()
			.filter(|n| n != name)
			.collect();
		let Some(other) = others.first() else {
			return Err(Error::Profile(t!("profile.last").into_owned()));
		};
		if self.active_profile == name {
			self.switch_profile(other)?;
		}
		self.profiles.remove(name);
		Ok(())
	}

	/// The active profile is listed even before it was ever saved.
	pub fn profile_names(&self) -> Vec<String> {
		let mut names: BTreeSet<String> = self.profiles.keys().cloned().collect();
		names.insert(self.active_profile.clone());
		names.into_iter().collect()
	}

	fn free_profile_name(&self, name: &str) -> Result<String, Error> {
		let name = name.trim();
		if name.is_empty() {
			return Err(Error::Profile(t!("profile.empty_name").into_owned()));
		}
		if self.profile_names().iter().any(|n| n == name) {
			return Err(Error::Profile(
				t!("profile.exists", name = name).into_owned(),
			));
		}
		Ok(name.to_owned())
	}
}

/// Takes the whole Mods folder under management: each top-level folder becomes a mod, and each loose file one of its own.
pub fn import(
	root: &Path,
	mods_dir: &Path,
	profiles: Option<&crate::profiles::GameProfiles>,
	records: &[crate::installed::Record],
) -> Result<(Library, DeployReport), Error> {
	if Library::exists(root) {
		return Err(Error::Exists(root.to_path_buf()));
	}
	std::fs::create_dir_all(root.join(MODS_DIR)).map_err(io(root))?;
	check_links(root, mods_dir)?;
	let list = mods::scan(mods_dir).map_err(io(mods_dir))?;
	let mut groups: BTreeMap<String, Vec<PathBuf>> = BTreeMap::new();
	for file in list.mods.iter().flat_map(|m| &m.files) {
		let mut parts = file.path.components();
		let first = parts
			.next()
			.map(|c| c.as_os_str().to_string_lossy().into_owned());
		let name = match (first, parts.next()) {
			(Some(folder), Some(_)) => folder,
			_ => mods::active_path(&file.path)
				.file_stem()
				.map(|n| n.to_string_lossy().into_owned())
				.unwrap_or_default(),
		};
		groups.entry(name).or_default().push(file.path.clone());
	}
	let mut library = Library {
		root: root.to_path_buf(),
		mods: Vec::new(),
		profiles: BTreeMap::new(),
		active_profile: t!("profile.default").into_owned(),
	};
	for (name, files) in &groups {
		library.adopt(mods_dir, name, files)?;
	}
	library.carry_over(profiles, records);
	library.save()?;
	let report = library.deploy(mods_dir);
	Ok((library, report))
}

impl Library {
	/// Brings the old rename-based profiles and the CurseForge records into the library.
	fn carry_over(
		&mut self,
		profiles: Option<&crate::profiles::GameProfiles>,
		records: &[crate::installed::Record],
	) {
		for record in records {
			let owner = record.files.iter().find_map(|f| self.owner_of(f));
			if let Some(id) = owner
				&& let Some(m) = self.mods.iter_mut().find(|m| m.id == id)
			{
				m.source = Some(record.source.clone());
				m.version = record.version.clone();
				m.name = record.name.clone();
			}
		}
		let Some(old) = profiles else {
			return;
		};
		self.active_profile = old.active.clone();
		for (name, profile) in &old.profiles {
			if *name == old.active {
				continue;
			}
			let mut state = ProfileState::default();
			for m in &self.mods {
				let files = self.files(&m.id);
				let off: BTreeSet<PathBuf> = files
					.iter()
					.filter(|f| profile.disabled.contains(*f))
					.cloned()
					.collect();
				if off.len() == files.len() && !files.is_empty() {
					continue;
				}
				state.enabled.insert(m.id.clone());
				if !off.is_empty() {
					state.disabled_files.insert(m.id.clone(), off);
				}
			}
			self.profiles.insert(name.clone(), state);
		}
		// A mod with every file off becomes a turned-off mod.
		for m in &mut self.mods {
			let count = {
				let dir = self.root.join(MODS_DIR).join(&m.id);
				let mut all = Vec::new();
				collect(&dir, &dir, &mut all);
				all.len()
			};
			if count > 0 && m.disabled_files.len() == count {
				m.enabled = false;
				m.disabled_files.clear();
			}
		}
	}
}

/// Refuses early when neither a clone nor a hard link works, before any file moves.
fn check_links(root: &Path, mods_dir: &Path) -> Result<Method, Error> {
	let probe = root.join(".s4mm-probe");
	let target = mods_dir.join(".s4mm-probe");
	std::fs::write(&probe, b"probe").map_err(io(&probe))?;
	let result = place(&probe, &target);
	let _ = std::fs::remove_file(&target);
	let _ = std::fs::remove_file(&probe);
	result.map_err(|e| Error::CannotLink(e.to_string()))
}

/// Tries a clone, then a hard link, then a symbolic link.
fn place(source: &Path, target: &Path) -> std::io::Result<Method> {
	if let Some(parent) = target.parent() {
		std::fs::create_dir_all(parent)?;
	}
	if reflink(source, target).is_ok() {
		return Ok(Method::Reflink);
	}
	let _ = std::fs::remove_file(target);
	if std::fs::hard_link(source, target).is_ok() {
		return Ok(Method::Hardlink);
	}
	std::os::unix::fs::symlink(source, target).map(|()| Method::Symlink)
}

fn reflink(source: &Path, target: &Path) -> std::io::Result<()> {
	let from = std::fs::File::open(source)?;
	let to = std::fs::OpenOptions::new()
		.write(true)
		.create_new(true)
		.open(target)?;
	rustix::fs::ioctl_ficlone(&to, &from).map_err(std::io::Error::from)?;
	let meta = from.metadata()?;
	if let Ok(modified) = meta.modified() {
		let _ = to.set_modified(modified);
	}
	Ok(())
}

fn move_file(from: &Path, to: &Path) -> std::io::Result<()> {
	if let Some(parent) = to.parent() {
		std::fs::create_dir_all(parent)?;
	}
	match std::fs::rename(from, to) {
		Err(e) if e.kind() == std::io::ErrorKind::CrossesDevices => {
			std::fs::copy(from, to)?;
			std::fs::remove_file(from)
		}
		other => other,
	}
}

/// `name` as a folder name: no slashes or control characters, not hidden, never empty.
fn folder_name(name: &str) -> String {
	let base: String = name
		.chars()
		.map(|c| {
			if c == '/' || c == '\\' || c.is_control() {
				'_'
			} else {
				c
			}
		})
		.collect::<String>()
		.trim()
		.trim_start_matches('.')
		.to_owned();
	if base.is_empty() {
		"mod".to_owned()
	} else {
		base
	}
}

/// The name of the only thing in `dir`, when that is a folder.
fn single_folder(dir: &Path) -> Option<String> {
	let mut entries = std::fs::read_dir(dir).ok()?.flatten();
	let only = entries.next()?;
	if entries.next().is_some() || !only.path().is_dir() {
		return None;
	}
	Some(only.file_name().to_string_lossy().into_owned())
}

fn collect(root: &Path, dir: &Path, out: &mut Vec<PathBuf>) {
	let Ok(read) = std::fs::read_dir(dir) else {
		return;
	};
	for entry in read.flatten() {
		let path = entry.path();
		if path.is_dir() {
			collect(root, &path, out);
		} else if is_managed(&path)
			&& let Ok(relative) = path.strip_prefix(root)
		{
			out.push(relative.to_path_buf());
		}
	}
}

/// Folders emptied by taking files out go too, up to Mods itself.
fn remove_empty_parents(path: &Path, stop: &Path) {
	let mut dir = path.parent();
	while let Some(current) = dir {
		if current == stop || !current.starts_with(stop) || std::fs::remove_dir(current).is_err() {
			break;
		}
		dir = current.parent();
	}
}

fn remove_empty_tree(dir: &Path) {
	if let Ok(read) = std::fs::read_dir(dir) {
		for entry in read.flatten() {
			if entry.path().is_dir() {
				remove_empty_tree(&entry.path());
			}
		}
	}
	let _ = std::fs::remove_dir(dir);
}

fn load_deployed(root: &Path) -> BTreeMap<PathBuf, DeployedFile> {
	std::fs::read(root.join(DEPLOYED_FILE))
		.ok()
		.and_then(|bytes| serde_json::from_slice(&bytes).ok())
		.unwrap_or_default()
}

/// Written to a temporary file first, so a crash never leaves half a file.
fn write_json<T: Serialize>(path: &Path, value: &T) -> Result<(), Error> {
	let bytes = serde_json::to_vec_pretty(value).map_err(|e| Error::Io {
		path: path.to_path_buf(),
		source: std::io::Error::other(e),
	})?;
	let tmp = path.with_extension("json.tmp");
	std::fs::write(&tmp, bytes).map_err(io(&tmp))?;
	std::fs::rename(&tmp, path).map_err(io(path))
}

#[cfg(test)]
mod tests {
	use super::*;

	fn write(path: &Path, data: &[u8]) {
		std::fs::create_dir_all(path.parent().unwrap()).unwrap();
		std::fs::write(path, data).unwrap();
	}

	fn setup() -> (tempfile::TempDir, PathBuf, PathBuf) {
		let temp = tempfile::tempdir().unwrap();
		let mods = temp.path().join("The Sims 4/Mods");
		let root = temp.path().join("The Sims 4 Mods");
		write(&mods.join("Hair/a.package"), b"a");
		write(&mods.join("Hair/b.package.disabled"), b"b");
		write(&mods.join("Libs/lib.ts4script"), b"s");
		write(&mods.join("Libs/lib.config"), b"keep");
		write(&mods.join("loose.package"), b"l");
		write(&mods.join("Resource.cfg"), b"Priority 500");
		(temp, mods, root)
	}

	#[test]
	fn renames_folders_with_the_mod() {
		let (_temp, mods, root) = setup();
		let (mut library, _) = import(&root, &mods, None, &[]).unwrap();
		let disabled: Vec<PathBuf> = library
			.get("Hair")
			.unwrap()
			.disabled_files
			.iter()
			.cloned()
			.collect();
		let id = library.rename_with_folders("Hair", "Long Hair").unwrap();
		assert_eq!(id, "Long Hair");
		let m = library.get(&id).unwrap();
		assert_eq!(m.name, "Long Hair");
		assert!(m.disabled_files.iter().all(|p| p.starts_with("Long Hair")));
		assert_eq!(m.disabled_files.len(), disabled.len());
		assert!(library.mod_dir(&id).join("Long Hair/a.package").is_file());
		assert!(!library.mod_dir("Hair").exists());
		let report = library.deploy(&mods);
		assert!(report.errors.is_empty(), "{:?}", report.errors);
		assert!(mods.join("Long Hair/a.package").exists());
		assert!(!mods.join("Hair/a.package").exists());

		// Loose files have no folder of their own in Mods; only the library one moves.
		let id = library.rename_with_folders("loose", "Loose One").unwrap();
		assert!(library.mod_dir(&id).join("loose.package").is_file());
		library.deploy(&mods);
		assert!(mods.join("loose.package").exists());
	}

	#[test]
	fn separators_group_mods() {
		let (_temp, mods, root) = setup();
		let (mut library, _) = import(&root, &mods, None, &[]).unwrap();
		let tools = library.add_separator("Tools", Some(1));
		let other = library.add_separator("Other", None);
		let order = |l: &Library| l.mods.iter().map(|m| m.name.clone()).collect::<Vec<_>>();
		assert_eq!(order(&library), ["Hair", "Tools", "Libs", "loose", "Other"]);
		assert_eq!(library.group(&tools), ["Libs", "loose"]);

		library.move_to_group("Hair", Some(&other)).unwrap();
		assert_eq!(order(&library), ["Tools", "Libs", "loose", "Other", "Hair"]);
		library.move_to_group("loose", None).unwrap();
		assert_eq!(order(&library), ["loose", "Tools", "Libs", "Other", "Hair"]);

		library.set_group_enabled(&other, false).unwrap();
		assert!(!library.get("Hair").unwrap().enabled);
		let report = library.deploy(&mods);
		assert!(report.errors.is_empty(), "{:?}", report.errors);
		assert!(!mods.join("Hair/a.package").exists());
		// Groups go between groups; above "loose" it would take that mod into the group.
		library.move_group_to(&other, 1).unwrap();
		assert_eq!(order(&library), ["loose", "Other", "Hair", "Tools", "Libs"]);
		library.move_group_to(&other, 5).unwrap();
		assert_eq!(order(&library), ["loose", "Tools", "Libs", "Other", "Hair"]);
		library.move_to("Hair", 2).unwrap();
		assert_eq!(order(&library), ["loose", "Tools", "Hair", "Libs", "Other"]);
		library.sort_group(Some(&tools)).unwrap();
		assert_eq!(order(&library), ["loose", "Tools", "Hair", "Libs", "Other"]);
		library.move_to("Libs", 2).unwrap();
		library.sort_all_groups();
		assert_eq!(order(&library), ["loose", "Tools", "Hair", "Libs", "Other"]);
		library.remove(&tools).unwrap();
		assert_eq!(order(&library), ["loose", "Hair", "Libs", "Other"]);
	}

	#[test]
	fn moves_many_as_a_block() {
		let (_temp, mods, root) = setup();
		let (mut library, _) = import(&root, &mods, None, &[]).unwrap();
		let order = |l: &Library| l.mods.iter().map(|m| m.name.clone()).collect::<Vec<_>>();
		assert_eq!(order(&library), ["Hair", "Libs", "loose"]);
		let ids = |names: &[&str]| names.iter().map(|n| (*n).to_owned()).collect::<Vec<_>>();
		library.move_many_to(&ids(&["Hair", "Libs"]), 3).unwrap();
		assert_eq!(order(&library), ["loose", "Hair", "Libs"]);
		library.move_many_to(&ids(&["loose", "Libs"]), 2).unwrap();
		assert_eq!(order(&library), ["Hair", "loose", "Libs"]);
		library.move_many_to(&ids(&["Libs", "loose"]), 0).unwrap();
		assert_eq!(order(&library), ["loose", "Libs", "Hair"]);
		assert!(library.move_many_to(&ids(&["nope"]), 0).is_err());
	}

	#[test]
	fn imports_deploys_and_undoes() {
		let (_temp, mods, root) = setup();
		let (mut library, report) = import(&root, &mods, None, &[]).unwrap();
		assert!(report.errors.is_empty(), "{:?}", report.errors);
		let names: Vec<&str> = library.mods.iter().map(|m| m.name.as_str()).collect();
		assert_eq!(names, ["Hair", "Libs", "loose"]);
		assert!(mods.join("Hair/a.package").is_file());
		assert!(!mods.join("Hair/b.package").exists());
		assert!(!mods.join("Hair/b.package.disabled").exists());
		assert!(root.join("mods/Hair/Hair/b.package").is_file());
		assert_eq!(
			std::fs::read(mods.join("Libs/lib.config")).unwrap(),
			b"keep"
		);
		assert!(mods.join("Resource.cfg").exists());

		library.set_enabled("Hair", false).unwrap();
		let report = library.deploy(&mods);
		assert_eq!(report.removed, 1);
		assert!(!mods.join("Hair").exists());
		assert!(root.join("mods/Hair/Hair/a.package").is_file());

		library.set_enabled("Hair", true).unwrap();
		library
			.set_file_enabled("Hair", Path::new("Hair/b.package"), true)
			.unwrap();
		library.deploy(&mods);
		assert!(mods.join("Hair/b.package").is_file());

		let errors = library.undo(&mods);
		assert!(errors.is_empty(), "{errors:?}");
		assert_eq!(std::fs::read(mods.join("Hair/a.package")).unwrap(), b"a");
		assert!(mods.join("Libs/lib.ts4script").is_file());
		assert!(!root.exists());
	}

	#[test]
	fn later_mods_win_and_strangers_are_left_alone() {
		let (_temp, mods, root) = setup();
		let (mut library, _) = import(&root, &mods, None, &[]).unwrap();
		write(&root.join("mods/Other/Hair/a.package"), b"other");
		library.mods.push(LibMod {
			id: "Other".into(),
			name: "Other".into(),
			enabled: true,
			disabled_files: BTreeSet::new(),
			source: None,
			version: String::new(),
			added: 0,
			separator: false,
			collapsed: false,
			locked: false,
		});
		library.deploy(&mods);
		assert_eq!(
			std::fs::read(mods.join("Hair/a.package")).unwrap(),
			b"other"
		);
		assert_eq!(
			library.owner_of(Path::new("Hair/a.package")).as_deref(),
			Some("Other")
		);

		library.move_to("Other", 0).unwrap();
		library.deploy(&mods);
		assert_eq!(std::fs::read(mods.join("Hair/a.package")).unwrap(), b"a");

		write(&mods.join("Mine/m.package"), b"m");
		write(&root.join("mods/Third/Mine/m.package"), b"t");
		library.mods.push(LibMod {
			id: "Third".into(),
			name: "Third".into(),
			enabled: true,
			disabled_files: BTreeSet::new(),
			source: None,
			version: String::new(),
			added: 0,
			separator: false,
			collapsed: false,
			locked: false,
		});
		let report = library.deploy(&mods);
		assert_eq!(report.blocked, [PathBuf::from("Mine/m.package")]);
		assert_eq!(std::fs::read(mods.join("Mine/m.package")).unwrap(), b"m");
	}

	#[test]
	fn profiles_switch_mods() {
		let (_temp, mods, root) = setup();
		let (mut library, _) = import(&root, &mods, None, &[]).unwrap();
		let main = library.active_profile.clone();
		library
			.profiles
			.insert("Builds".into(), ProfileState::default());
		library.switch_profile("Builds").unwrap();
		assert!(library.mods.iter().all(|m| !m.enabled));
		library.deploy(&mods);
		assert!(!mods.join("loose.package").exists());
		library.switch_profile(&main).unwrap();
		library.deploy(&mods);
		assert!(mods.join("loose.package").exists());
		assert!(!mods.join("Hair/b.package").exists());
	}
}

/// What the window shows of the library.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Snapshot {
	pub root: PathBuf,
	/// In order: later ones win.
	pub mods: Vec<ModInfo>,
	pub profiles: Vec<String>,
	pub active_profile: String,
	/// Paths in Mods the manager laid out, and the mod each came from.
	pub owners: BTreeMap<PathBuf, String>,
}

impl Snapshot {
	pub fn get(&self, id: &str) -> Option<&ModInfo> {
		self.mods.iter().find(|m| m.id == id)
	}
}

/// One file of a library mod, relative to its folder and to Mods.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileInfo {
	pub path: PathBuf,
	pub enabled: bool,
	/// The later mod whose file the game sees at this path instead.
	pub lost_to: Option<String>,
	/// Earlier mods whose file at this path this one hides.
	pub hides: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModInfo {
	pub id: String,
	pub name: String,
	pub enabled: bool,
	pub files: usize,
	pub disabled_files: usize,
	pub size: u64,
	pub source: Option<Source>,
	pub version: String,
	pub added: i64,
	pub file_list: Vec<FileInfo>,
	pub separator: bool,
	pub collapsed: bool,
	pub locked: bool,
}

impl ModInfo {
	/// Files of this mod that hide another mod's file.
	pub fn wins(&self) -> usize {
		self.file_list
			.iter()
			.filter(|f| !f.hides.is_empty() && f.lost_to.is_none())
			.count()
	}

	/// Files of this mod that another mod's file hides.
	pub fn losses(&self) -> usize {
		self.file_list
			.iter()
			.filter(|f| f.lost_to.is_some())
			.count()
	}
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
	Load,
	Import,
	/// Puts every file back into Mods and drops the library.
	Undo,
	Deploy,
	SetEnabled {
		id: String,
		enabled: bool,
	},
	/// Paths in Mods; the mod that owns each is found from its path.
	SetFilesEnabled {
		paths: Vec<PathBuf>,
		enabled: bool,
	},
	/// A heading in the order; `index` is where it goes, the end when `None`.
	AddSeparator {
		name: String,
		index: Option<usize>,
	},
	/// Every mod in a separator's group.
	SetGroupEnabled {
		id: String,
		enabled: bool,
	},
	/// To the end of a separator's group, or the top for `None`.
	MoveToGroup {
		id: String,
		group: Option<String>,
	},
	SetCollapsed {
		id: String,
		collapsed: bool,
	},
	/// The mods of a separator's group by name; `None` sorts every group.
	SortGroup {
		id: Option<String>,
	},
	SetLocked {
		id: String,
		locked: bool,
	},
	/// A separator with its group, to land before what is at `slot` now.
	MoveGroupTo {
		id: String,
		slot: usize,
	},
	/// Files of one mod, even where another mod's file hides them.
	SetModFilesEnabled {
		id: String,
		paths: Vec<PathBuf>,
		enabled: bool,
	},
	Rename {
		id: String,
		name: String,
	},
	MoveTo {
		id: String,
		index: usize,
	},
	Remove {
		id: String,
	},
	/// Unmanaged files in Mods made into a new mod.
	Adopt {
		name: String,
		files: Vec<PathBuf>,
	},
	SetSource {
		id: String,
		source: Option<Source>,
		version: String,
	},
	/// Many at once, so Mods is laid out once.
	SetSources(Vec<(String, Source, String)>),
	/// Several actions with one save and one layout of Mods.
	Many(Vec<Action>),
	/// Mods in their current order as one block, to land before what is at `slot` now.
	MoveManyTo {
		ids: Vec<String>,
		slot: usize,
	},
	Profile(crate::profiles::Action),
}

/// The answer to an action: the library if there is one, and messages for what failed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Outcome {
	pub snapshot: Option<Snapshot>,
	pub errors: Vec<String>,
	pub blocked: Vec<PathBuf>,
	/// Mods changed on disk, so the folder should be read again.
	pub changed: bool,
}

/// One change at a time: two jobs reading and writing library.json together would lose one's work.
static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn lock() -> std::sync::MutexGuard<'static, ()> {
	LOCK.lock()
		.unwrap_or_else(std::sync::PoisonError::into_inner)
}

pub fn run(paths: &crate::AppPaths, user_dir: &Path, action: Action) -> Outcome {
	let _guard = lock();
	let root = default_root(user_dir);
	let mods_dir = user_dir.join("Mods");
	let mut outcome = Outcome::default();
	let library = match action {
		Action::Import => {
			let profiles = crate::profiles::run(paths, user_dir, crate::profiles::Action::Load)
				.ok()
				.map(|(p, _)| p);
			let records = crate::installed::load(paths, user_dir);
			match import(&root, &mods_dir, profiles.as_ref(), &records) {
				Ok((library, report)) => {
					outcome.changed = true;
					outcome.errors = report.errors;
					outcome.blocked = report.blocked;
					Some(library)
				}
				Err(e) => {
					outcome.errors.push(e.to_string());
					Library::open(&root).ok()
				}
			}
		}
		action if Library::exists(&root) => match Library::open(&root) {
			Ok(library) => apply(library, &mods_dir, action, &mut outcome),
			Err(e) => {
				outcome.errors.push(e.to_string());
				None
			}
		},
		_ => None,
	};
	outcome.snapshot = library.map(|l| l.snapshot());
	outcome
}

fn apply(
	mut library: Library,
	mods_dir: &Path,
	action: Action,
	outcome: &mut Outcome,
) -> Option<Library> {
	if !matches!(action, Action::Load) {
		tracing::info!("library: {action:?}");
	}
	let result = match action {
		Action::Load => return Some(library),
		Action::Undo => {
			outcome.changed = true;
			let errors = library.clone().undo(mods_dir);
			if errors.is_empty() {
				return None;
			}
			outcome.errors = errors;
			return Library::open(&library.root).ok();
		}
		action => change(&mut library, mods_dir, action),
	};
	if let Err(e) = result {
		outcome.errors.push(e.to_string());
	}
	if let Err(e) = library.save() {
		outcome.errors.push(e.to_string());
	}
	let report = library.deploy(mods_dir);
	outcome.changed = true;
	outcome.errors.extend(report.errors);
	outcome.blocked = report.blocked;
	Some(library)
}

fn change(library: &mut Library, mods_dir: &Path, action: Action) -> Result<(), Error> {
	match action {
		Action::Load | Action::Undo => Ok(()),
		Action::Many(list) => {
			let mut first = Ok(());
			for action in list {
				if let Err(e) = change(library, mods_dir, action)
					&& first.is_ok()
				{
					first = Err(e);
				}
			}
			first
		}
		Action::MoveManyTo { ids, slot } => library.move_many_to(&ids, slot),
		Action::Import | Action::Deploy => Ok(()),
		Action::SetEnabled { id, enabled } => library.set_enabled(&id, enabled),
		Action::SetFilesEnabled { paths, enabled } => {
			let mut by_mod: BTreeMap<String, Vec<PathBuf>> = BTreeMap::new();
			let mut missing = None;
			for path in paths {
				match library.owner_of(&path) {
					Some(id) => by_mod.entry(id).or_default().push(path),
					None => missing = Some(Error::MissingMod(path.display().to_string())),
				}
			}
			by_mod
				.into_iter()
				.try_for_each(|(id, paths)| library.set_files_enabled(&id, &paths, enabled))
				.and_then(|()| missing.map_or(Ok(()), Err))
		}
		Action::SetModFilesEnabled { id, paths, enabled } => paths
			.iter()
			.try_for_each(|path| library.set_file_enabled(&id, path, enabled)),
		Action::AddSeparator { name, index } => {
			library.add_separator(&name, index);
			Ok(())
		}
		Action::SetGroupEnabled { id, enabled } => library.set_group_enabled(&id, enabled),
		Action::MoveToGroup { id, group } => library.move_to_group(&id, group.as_deref()),
		Action::SetCollapsed { id, collapsed } => library.set_collapsed(&id, collapsed),
		Action::MoveGroupTo { id, slot } => library.move_group_to(&id, slot),
		Action::SetLocked { id, locked } => library.set_locked(&id, locked),
		Action::SortGroup { id: Some(id) } => library.sort_group(Some(&id)),
		Action::SortGroup { id: None } => {
			library.sort_all_groups();
			Ok(())
		}
		Action::Rename { id, name } => library.rename_with_folders(&id, &name).map(|_| ()),
		Action::MoveTo { id, index } => library.move_to(&id, index),
		Action::Remove { id } => library.remove(&id),
		Action::Adopt { name, files } => library.adopt(mods_dir, &name, &files).map(|_| ()),
		Action::SetSource {
			id,
			source,
			version,
		} => library.set_source(&id, source, version),
		Action::SetSources(list) => list
			.into_iter()
			.try_for_each(|(id, source, version)| library.set_source(&id, Some(source), version)),
		Action::Profile(action) => match action {
			crate::profiles::Action::Load => Ok(()),
			crate::profiles::Action::Switch(name) => library.switch_profile(&name),
			crate::profiles::Action::Create(name) => library.create_profile(&name),
			crate::profiles::Action::Rename { from, to } => library.rename_profile(&from, &to),
			crate::profiles::Action::Delete(name) => library.delete_profile(&name),
		},
	}
}

impl Library {
	pub fn snapshot(&self) -> Snapshot {
		let listed: Vec<(&LibMod, Vec<PathBuf>)> =
			self.mods.iter().map(|m| (m, self.files(&m.id))).collect();
		// Every enabled file by path, in order: the last one is what the game sees.
		let mut by_path: BTreeMap<&Path, Vec<&str>> = BTreeMap::new();
		for (m, files) in listed.iter().filter(|(m, _)| m.enabled) {
			for file in files.iter().filter(|f| !m.disabled_files.contains(*f)) {
				by_path.entry(file).or_default().push(&m.id);
			}
		}
		let mods = listed
			.iter()
			.map(|(m, files)| {
				let dir = self.mod_dir(&m.id);
				let size = files
					.iter()
					.filter_map(|f| std::fs::metadata(dir.join(f)).ok())
					.map(|meta| meta.len())
					.sum();
				let file_list = files
					.iter()
					.map(|path| {
						let enabled = m.enabled && !m.disabled_files.contains(path);
						let holders = by_path.get(path.as_path()).cloned().unwrap_or_default();
						let at = holders.iter().position(|id| *id == m.id);
						let (lost_to, hides) = match at {
							Some(at) => (
								holders
									.last()
									.filter(|_| at + 1 < holders.len())
									.map(|id| (*id).to_owned()),
								holders[..at].iter().map(|id| (*id).to_owned()).collect(),
							),
							None => (None, Vec::new()),
						};
						FileInfo {
							path: path.clone(),
							enabled,
							lost_to,
							hides,
						}
					})
					.collect();
				ModInfo {
					id: m.id.clone(),
					name: m.name.clone(),
					enabled: m.enabled,
					disabled_files: m.disabled_files.len(),
					files: files.len(),
					size,
					source: m.source.clone(),
					version: m.version.clone(),
					added: m.added,
					file_list,
					separator: m.separator,
					collapsed: m.collapsed,
					locked: m.locked,
				}
			})
			.collect();
		Snapshot {
			root: self.root.clone(),
			mods,
			profiles: self.profile_names(),
			active_profile: self.active_profile.clone(),
			owners: load_deployed(&self.root)
				.into_iter()
				.map(|(path, file)| (path, file.mod_id))
				.collect(),
		}
	}
}

/// Installs into the library when the game has one, otherwise straight into Mods.
///
/// `replace_site` finds an earlier install of the same site mod to update in place.
pub fn install_any(
	mods_dir: &Path,
	source: &Path,
	work_dir: &Path,
	log: &mut dyn FnMut(String),
	cancelled: &dyn Fn() -> bool,
	site: Option<(Source, String, String)>,
) -> Result<crate::install::Report, String> {
	let user_dir = mods_dir.parent().unwrap_or(mods_dir);
	let root = default_root(user_dir);
	if !Library::exists(&root) {
		return crate::install::install(mods_dir, source, work_dir, log, cancelled)
			.map_err(|e| e.to_string());
	}
	let _guard = lock();
	let mut library = Library::open(&root).map_err(|e| e.to_string())?;
	let replace = site.as_ref().and_then(|(source, _, _)| {
		library
			.mods
			.iter()
			.find(|m| m.source.as_ref().is_some_and(|s| s.same_mod(source)))
			.map(|m| m.id.clone())
	});
	let (id, report) = library
		.install(source, work_dir, log, cancelled, replace.as_deref())
		.map_err(|e| e.to_string())?;
	if let Some((source, name, version)) = site {
		let _ = library.set_source(&id, Some(source), version);
		if replace.is_none() {
			let _ = library.rename(&id, &name);
		}
	}
	library.save().map_err(|e| e.to_string())?;
	let deployed = library.deploy(mods_dir);
	for path in &deployed.blocked {
		log(t!("lib.blocked", path = path.display()).into_owned());
	}
	for error in &deployed.errors {
		log(error.clone());
	}
	Ok(report)
}
