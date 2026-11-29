//! Mods that fight over the same thing: resources, whole files or script packages.

use std::collections::{BTreeMap, HashMap};
use std::io::Read;
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

use crate::dbpf::{self, ResourceKey};
use crate::mods::{FileKind, ModList};

/// Types that clash between unrelated packages without anyone noticing in game.
const HARMLESS: [u32; 6] = [
	0x3C1A_F1F2, // CAS part thumbnail
	0x5B28_2D45, // thumbnail
	0xCD9D_E247, // thumbnail
	0x3C2A_8647, // build and buy thumbnail
	0x0166_038C, // name map
	0x2205_57DA, // string table: translations often replace them on purpose
];

/// Resources that two or more packages share.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Overlap {
	/// Relative to Mods, sorted.
	pub files: Vec<PathBuf>,
	pub resources: usize,
	/// Distinct types, sorted.
	pub types: Vec<u32>,
	/// Every shared resource has the same size in each file, so they are most likely the same copy.
	pub same_size: bool,
	/// All files sit in one folder: usually parts or variants of one mod, made that way by its author.
	pub same_folder: bool,
}

/// Files with the same content.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Duplicate {
	pub files: Vec<PathBuf>,
	pub size: u64,
}

/// Two script files with the same top-level package: the game loads only one of them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScriptClash {
	pub module: String,
	pub files: Vec<PathBuf>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Report {
	pub scripts: Vec<ScriptClash>,
	pub duplicates: Vec<Duplicate>,
	/// Most shared resources first.
	pub overlaps: Vec<Overlap>,
}

/// Looks at turned-on files only; the game ignores the rest.
pub fn find(mods_dir: &Path, list: &ModList) -> Report {
	let files: Vec<_> = list
		.mods
		.iter()
		.flat_map(|m| &m.files)
		.filter(|f| f.enabled && f.kind.is_some())
		.collect();
	let duplicates = duplicates(mods_dir, &files);
	let copy_of: HashMap<&PathBuf, usize> = duplicates
		.iter()
		.enumerate()
		.flat_map(|(ix, d)| d.files.iter().map(move |f| (f, ix)))
		.collect();
	// Copies of one file share everything; they are already listed as duplicates.
	let overlaps = overlaps(mods_dir, &files)
		.into_iter()
		.filter(|o| {
			let first = copy_of.get(&o.files[0]);
			first.is_none() || !o.files.iter().all(|f| copy_of.get(f) == first)
		})
		.collect();
	Report {
		scripts: script_clashes(&files),
		duplicates,
		overlaps,
	}
}

fn script_clashes(files: &[&crate::mods::ModFile]) -> Vec<ScriptClash> {
	let mut by_module: BTreeMap<&str, Vec<PathBuf>> = BTreeMap::new();
	for file in files {
		if let Some(FileKind::Script { roots, .. }) = &file.kind {
			for root in roots {
				by_module.entry(root).or_default().push(file.path.clone());
			}
		}
	}
	by_module
		.into_iter()
		.filter(|(_, files)| files.len() > 1)
		.map(|(module, files)| ScriptClash {
			module: module.to_owned(),
			files,
		})
		.collect()
}

/// Hashes only files whose size matches another's.
fn duplicates(mods_dir: &Path, files: &[&crate::mods::ModFile]) -> Vec<Duplicate> {
	let mut by_size: HashMap<u64, Vec<&PathBuf>> = HashMap::new();
	for file in files {
		by_size.entry(file.size).or_default().push(&file.path);
	}
	let mut found = Vec::new();
	for (size, paths) in by_size {
		if paths.len() < 2 || size == 0 {
			continue;
		}
		let mut by_hash: HashMap<[u8; 32], Vec<PathBuf>> = HashMap::new();
		for path in paths {
			if let Ok(hash) = hash_file(&mods_dir.join(path)) {
				by_hash.entry(hash).or_default().push(path.clone());
			}
		}
		for (_, mut files) in by_hash {
			if files.len() > 1 {
				files.sort();
				found.push(Duplicate { files, size });
			}
		}
	}
	found.sort_by(|a, b| b.size.cmp(&a.size).then(a.files.cmp(&b.files)));
	found
}

fn hash_file(path: &Path) -> std::io::Result<[u8; 32]> {
	let mut file = std::fs::File::open(path)?;
	let mut hasher = Sha256::new();
	let mut buf = vec![0u8; 1 << 16];
	loop {
		let n = file.read(&mut buf)?;
		if n == 0 {
			break;
		}
		hasher.update(&buf[..n]);
	}
	Ok(hasher.finalize().into())
}

/// A package index and the stored and unpacked sizes of its copy of a resource.
type Holder = (u32, (u32, u32));

fn overlaps(mods_dir: &Path, files: &[&crate::mods::ModFile]) -> Vec<Overlap> {
	let packages: Vec<&PathBuf> = files
		.iter()
		.filter(|f| matches!(f.kind, Some(FileKind::Package { .. })))
		.map(|f| &f.path)
		.collect();
	// Per resource: which packages have it, and the sizes of each copy.
	let mut owners: HashMap<ResourceKey, Vec<Holder>> = HashMap::new();
	for (ix, path) in packages.iter().enumerate() {
		let Ok(entries) = dbpf::read_entries(&mods_dir.join(path)) else {
			continue;
		};
		for entry in entries {
			if HARMLESS.contains(&entry.key.type_id) {
				continue;
			}
			let list = owners.entry(entry.key).or_default();
			// A package can list a resource twice; one is enough.
			if list.last().is_none_or(|(last, _)| *last != ix as u32) {
				list.push((ix as u32, (entry.size, entry.uncompressed)));
			}
		}
	}
	let mut groups: HashMap<Vec<u32>, (usize, Vec<u32>, bool)> = HashMap::new();
	for (key, list) in owners {
		if list.len() < 2 {
			continue;
		}
		let same = list.windows(2).all(|w| w[0].1 == w[1].1);
		let ids: Vec<u32> = list.iter().map(|(ix, _)| *ix).collect();
		let group = groups.entry(ids).or_insert((0, Vec::new(), true));
		group.0 += 1;
		if !group.1.contains(&key.type_id) {
			group.1.push(key.type_id);
		}
		group.2 &= same;
	}
	let mut found: Vec<Overlap> = groups
		.into_iter()
		.map(|(ids, (resources, mut types, same_size))| {
			types.sort_unstable();
			let mut files: Vec<PathBuf> = ids
				.iter()
				.map(|&ix| packages[ix as usize].clone())
				.collect();
			files.sort();
			let same_folder = files.windows(2).all(|w| w[0].parent() == w[1].parent());
			Overlap {
				files,
				resources,
				types,
				same_size,
				same_folder,
			}
		})
		.collect();
	// Clashes between different folders are the ones nobody planned, so they come first.
	found.sort_by(|a, b| {
		a.same_folder
			.cmp(&b.same_folder)
			.then(b.resources.cmp(&a.resources))
			.then(a.files.cmp(&b.files))
	});
	found
}

/// A short name for the resource types people meet most; others show as hex.
pub fn type_name(type_id: u32) -> Option<&'static str> {
	Some(match type_id {
		0x034A_EECB => "CAS part",
		0xC0DB_5AE7 => "object",
		0x319E_4F1D => "catalog",
		0x6B20_C4F3 => "animation",
		0x545A_C67A => "SimData",
		0x00B2_D882 => "DDS image",
		0x3453_CF95 => "RLE image",
		0xBA85_6C78 => "RLES image",
		0x015A_1849 => "mesh",
		0x0166_1233 => "model",
		0x01D1_0F34 => "model LOD",
		0x0354_796A => "skin tone",
		_ => return None,
	})
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::dbpf::tests::package;
	use crate::dbpf::types;

	fn key(type_id: u32, instance: u64) -> ResourceKey {
		ResourceKey {
			type_id,
			group: 0,
			instance,
		}
	}

	fn write(path: &Path, data: &[u8]) {
		std::fs::create_dir_all(path.parent().unwrap()).unwrap();
		std::fs::write(path, data).unwrap();
	}

	#[test]
	fn finds_all_three_kinds() {
		let temp = tempfile::tempdir().unwrap();
		let mods = temp.path();
		write(
			&mods.join("a/one.package"),
			&package(&[
				key(types::CAS_PART, 1),
				key(types::CAS_PART, 2),
				key(0x3C1A_F1F2, 9),
			]),
		);
		write(
			&mods.join("b/two.package"),
			&package(&[
				key(types::CAS_PART, 1),
				key(types::CAS_PART, 2),
				key(types::CAS_PART, 3),
			]),
		);
		write(
			&mods.join("c/three.package"),
			&package(&[key(types::OBJECT_DEFINITION, 5)]),
		);
		write(
			&mods.join("c/copy.package"),
			&package(&[key(types::OBJECT_DEFINITION, 5)]),
		);
		let script = crate::script::tests::script(&["lib/__init__.pyc"]);
		write(&mods.join("Libs/lib.ts4script"), &script);
		write(
			&mods.join("Old/lib_old.ts4script"),
			&crate::script::tests::script(&["lib/x.pyc", "lib/__init__.pyc"]),
		);
		write(
			&mods.join("off/one.package.disabled"),
			&package(&[key(types::CAS_PART, 1)]),
		);

		let list = crate::mods::scan(mods).unwrap();
		let report = find(mods, &list);

		assert_eq!(report.scripts.len(), 1);
		assert_eq!(report.scripts[0].module, "lib");
		assert_eq!(report.scripts[0].files.len(), 2);

		let dupes: Vec<Vec<PathBuf>> = report.duplicates.iter().map(|d| d.files.clone()).collect();
		assert_eq!(
			dupes,
			[vec![
				PathBuf::from("c/copy.package"),
				PathBuf::from("c/three.package")
			]]
		);

		let first = &report.overlaps[0];
		assert_eq!(
			first.files,
			[
				PathBuf::from("a/one.package"),
				PathBuf::from("b/two.package")
			]
		);
		assert_eq!(first.resources, 2);
		assert_eq!(first.types, [types::CAS_PART]);
		assert!(first.same_size);
		assert!(!first.same_folder);
		assert_eq!(report.overlaps.len(), 1);
	}
}
