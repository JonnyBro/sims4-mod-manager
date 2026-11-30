//! Installing from archives, folders and single files into the Mods folder.

use std::io::Read;
use std::path::{Component, Path, PathBuf};

use rust_i18n::t;

use crate::mods::{self, MAX_PACKAGE_DEPTH, MAX_SCRIPT_DEPTH};

/// Archives inside archives are opened this many levels down.
const MAX_NESTING: usize = 3;

#[derive(Debug, thiserror::Error)]
pub enum Error {
	#[error("{}", t!("err.io", path = .path.display(), source = .source))]
	Io {
		path: PathBuf,
		#[source]
		source: std::io::Error,
	},
	#[error("{}", t!("install.archive", path = .path.display(), error = .error))]
	Archive { path: PathBuf, error: String },
	#[error("{}", t!("install.unsupported", path = .0.display()))]
	Unsupported(PathBuf),
	#[error("{}", t!("install.nothing", path = .0.display()))]
	Nothing(PathBuf),
	#[error("{}", t!("net.cancelled"))]
	Cancelled,
}

fn io(path: &Path) -> impl FnOnce(std::io::Error) -> Error + '_ {
	move |source| Error::Io {
		path: path.to_path_buf(),
		source,
	}
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Report {
	/// New files, relative to Mods.
	pub installed: Vec<PathBuf>,
	/// Files that were there and got the new content.
	pub replaced: Vec<PathBuf>,
	/// Files that were there with the same content.
	pub unchanged: usize,
	/// Files in the source that are not mods: readmes, previews, configs.
	pub skipped: usize,
	/// Every file the install put or found in place, relative to Mods.
	pub files: Vec<PathBuf>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ArchiveKind {
	Zip,
	SevenZip,
	Rar,
}

fn archive_kind(path: &Path) -> Option<ArchiveKind> {
	let extension = path.extension()?.to_string_lossy().to_lowercase();
	match extension.as_str() {
		"zip" => Some(ArchiveKind::Zip),
		"7z" => Some(ArchiveKind::SevenZip),
		"rar" => Some(ArchiveKind::Rar),
		_ => None,
	}
}

/// Whether `path` is something [`install`] takes.
pub fn can_install(path: &Path) -> bool {
	path.is_dir() || archive_kind(path).is_some() || is_mod_file(path)
}

fn is_mod_file(path: &Path) -> bool {
	let active = mods::active_path(path);
	active
		.extension()
		.is_some_and(|e| e.eq_ignore_ascii_case("package") || e.eq_ignore_ascii_case("ts4script"))
}

fn is_script(path: &Path) -> bool {
	mods::active_path(path)
		.extension()
		.is_some_and(|e| e.eq_ignore_ascii_case("ts4script"))
}

/// Puts the mod files of `source` under `mods_dir`; `work_dir` holds unpacked archives and is left for the caller.
pub fn install(
	mods_dir: &Path,
	source: &Path,
	work_dir: &Path,
	log: &mut dyn FnMut(String),
	cancelled: &dyn Fn() -> bool,
) -> Result<Report, Error> {
	if is_mod_file(source) && source.is_file() {
		let name = PathBuf::from(source.file_name().unwrap_or_default());
		let mut report = Report::default();
		place(mods_dir, source, &name, &mut report, log)?;
		return Ok(report);
	}
	let (staging, fallback_name) = if source.is_dir() {
		(source.to_path_buf(), file_name(source))
	} else if let Some(kind) = archive_kind(source) {
		let dir = work_dir.join("unpacked");
		std::fs::create_dir_all(&dir).map_err(io(&dir))?;
		log(t!("install.unpacking", name = file_name(source)).into_owned());
		extract(kind, source, &dir)?;
		open_nested(&dir, 1, log)?;
		(dir, stem(source))
	} else {
		return Err(Error::Unsupported(source.to_path_buf()));
	};

	let (root, wrapper) = strip_wrappers(&staging);
	let name = wrapper.unwrap_or(fallback_name);
	let mut files = Vec::new();
	let mut skipped = 0;
	collect(&root, &root, &mut files, &mut skipped);
	if files.is_empty() {
		return Err(Error::Nothing(source.to_path_buf()));
	}
	files.sort();
	let mut report = Report {
		skipped,
		..Report::default()
	};
	for relative in files {
		if cancelled() {
			return Err(Error::Cancelled);
		}
		let target = destination(&name, &relative);
		place(mods_dir, &root.join(&relative), &target, &mut report, log)?;
	}
	Ok(report)
}

/// Where a file from the source goes, relative to Mods, so the game still loads it.
fn destination(name: &str, relative: &Path) -> PathBuf {
	let target = Path::new(name).join(relative);
	let depth = target.components().count() - 1;
	if is_script(relative) {
		if depth > MAX_SCRIPT_DEPTH {
			return Path::new(name).join(relative.file_name().unwrap_or_default());
		}
		return target;
	}
	fit_depth(&target, MAX_PACKAGE_DEPTH)
}

/// Keeps the first folders and the file's own folder, dropping the ones between.
pub fn fit_depth(relative: &Path, max: usize) -> PathBuf {
	let parts: Vec<_> = relative.components().collect();
	let Some((file, folders)) = parts.split_last() else {
		return relative.to_path_buf();
	};
	if max == 0 {
		return PathBuf::from(file.as_os_str());
	}
	if folders.len() <= max {
		return relative.to_path_buf();
	}
	let mut out: PathBuf = folders[..max - 1].iter().collect();
	if let Some(last) = folders.last() {
		out.push(last);
	}
	out.push(file);
	out
}

/// Copies one file to `target` (relative to Mods); a disabled copy that is already there gets the update.
fn place(
	mods_dir: &Path,
	from: &Path,
	target: &Path,
	report: &mut Report,
	log: &mut dyn FnMut(String),
) -> Result<(), Error> {
	let mut target = target.to_path_buf();
	let mut disabled = target.clone().into_os_string();
	disabled.push(mods::DISABLED_SUFFIX);
	let disabled = PathBuf::from(disabled);
	if !mods_dir.join(&target).exists() && mods_dir.join(&disabled).exists() {
		target = disabled;
	}
	let path = mods_dir.join(&target);
	report.files.push(target.clone());
	if path.exists() {
		if same_content(from, &path).map_err(io(&path))? {
			report.unchanged += 1;
			return Ok(());
		}
		report.replaced.push(target.clone());
		log(t!("install.replaced", path = target.display()).into_owned());
	} else {
		report.installed.push(target.clone());
		log(t!("install.added", path = target.display()).into_owned());
	}
	if let Some(parent) = path.parent() {
		std::fs::create_dir_all(parent).map_err(io(parent))?;
	}
	std::fs::copy(from, &path).map_err(io(&path))?;
	Ok(())
}

fn same_content(a: &Path, b: &Path) -> std::io::Result<bool> {
	if std::fs::metadata(a)?.len() != std::fs::metadata(b)?.len() {
		return Ok(false);
	}
	let (mut a, mut b) = (std::fs::File::open(a)?, std::fs::File::open(b)?);
	let (mut buf_a, mut buf_b) = (vec![0u8; 1 << 16], vec![0u8; 1 << 16]);
	loop {
		let n = a.read(&mut buf_a)?;
		if n == 0 {
			return Ok(true);
		}
		b.read_exact(&mut buf_b[..n])?;
		if buf_a[..n] != buf_b[..n] {
			return Ok(false);
		}
	}
}

/// Goes down through folders that hold nothing but one folder; returns the last one's name.
fn strip_wrappers(dir: &Path) -> (PathBuf, Option<String>) {
	let mut root = dir.to_path_buf();
	let mut name = None;
	loop {
		let entries: Vec<PathBuf> = match std::fs::read_dir(&root) {
			Ok(read) => read
				.flatten()
				.map(|e| e.path())
				.filter(|p| !is_junk(p))
				.collect(),
			Err(_) => break,
		};
		match entries.as_slice() {
			[only] if only.is_dir() => {
				let folder = file_name(only);
				// A zipped Mods folder must not become Mods/Mods.
				if !folder.eq_ignore_ascii_case("mods") {
					name = Some(folder);
				}
				root = only.clone();
			}
			_ => break,
		}
	}
	(root, name)
}

fn collect(root: &Path, dir: &Path, files: &mut Vec<PathBuf>, skipped: &mut usize) {
	let Ok(read) = std::fs::read_dir(dir) else {
		return;
	};
	for entry in read.flatten() {
		let path = entry.path();
		if is_junk(&path) {
			continue;
		}
		if path.is_dir() {
			collect(root, &path, files, skipped);
		} else if is_mod_file(&path) {
			if let Ok(relative) = path.strip_prefix(root) {
				files.push(relative.to_path_buf());
			}
		} else {
			*skipped += 1;
		}
	}
}

fn is_junk(path: &Path) -> bool {
	let name = file_name(path);
	name == "__MACOSX" || name == ".DS_Store" || name.eq_ignore_ascii_case("Thumbs.db")
}

/// Replaces every archive under `dir` with a folder of its contents.
/// Unpacks every archive inside `dir` in place, as [`install`] does for nested ones.
pub fn unpack_archives(dir: &Path, log: &mut dyn FnMut(String)) -> Result<(), Error> {
	open_nested(dir, 1, log)
}

fn open_nested(dir: &Path, level: usize, log: &mut dyn FnMut(String)) -> Result<(), Error> {
	if level > MAX_NESTING {
		return Ok(());
	}
	let mut archives = Vec::new();
	find_archives(dir, &mut archives);
	for archive in archives {
		let Some(kind) = archive_kind(&archive) else {
			continue;
		};
		let target = archive.with_extension("");
		let target = if target.exists() {
			archive.with_extension("unpacked")
		} else {
			target
		};
		std::fs::create_dir_all(&target).map_err(io(&target))?;
		log(t!("install.unpacking", name = file_name(&archive)).into_owned());
		extract(kind, &archive, &target)?;
		std::fs::remove_file(&archive).map_err(io(&archive))?;
		open_nested(&target, level + 1, log)?;
	}
	Ok(())
}

fn find_archives(dir: &Path, out: &mut Vec<PathBuf>) {
	let Ok(read) = std::fs::read_dir(dir) else {
		return;
	};
	for entry in read.flatten() {
		let path = entry.path();
		if path.is_dir() {
			find_archives(&path, out);
		} else if archive_kind(&path).is_some() {
			out.push(path);
		}
	}
}

/// Entry names that would land outside the target folder are refused.
fn safe_relative(name: &Path) -> Option<PathBuf> {
	let mut out = PathBuf::new();
	for component in name.components() {
		match component {
			Component::Normal(part) => out.push(part),
			Component::CurDir => {}
			_ => return None,
		}
	}
	(!out.as_os_str().is_empty()).then_some(out)
}

fn extract(kind: ArchiveKind, archive: &Path, target: &Path) -> Result<(), Error> {
	let fail = |error: String| Error::Archive {
		path: archive.to_path_buf(),
		error,
	};
	match kind {
		ArchiveKind::Zip => {
			let file = std::fs::File::open(archive).map_err(io(archive))?;
			let mut zip = zip::ZipArchive::new(file).map_err(|e| fail(e.to_string()))?;
			for ix in 0..zip.len() {
				let mut entry = zip.by_index(ix).map_err(|e| fail(e.to_string()))?;
				let Some(relative) = entry.enclosed_name().and_then(|p| safe_relative(&p)) else {
					continue;
				};
				if entry.is_dir() {
					continue;
				}
				write_entry(&target.join(relative), &mut entry)?;
			}
		}
		ArchiveKind::SevenZip => {
			let mut reader =
				sevenz_rust2::ArchiveReader::open(archive, sevenz_rust2::Password::empty())
					.map_err(|e| fail(e.to_string()))?;
			let mut failed = None;
			reader
				.for_each_entries(
					&mut |entry: &sevenz_rust2::ArchiveEntry, data: &mut dyn Read| {
						if entry.is_directory() {
							return Ok(true);
						}
						let Some(relative) = safe_relative(Path::new(entry.name())) else {
							return Ok(true);
						};
						if let Err(e) = write_entry(&target.join(relative), data) {
							failed = Some(e);
							return Ok(false);
						}
						Ok(true)
					},
				)
				.map_err(|e| fail(e.to_string()))?;
			if let Some(e) = failed {
				return Err(e);
			}
		}
		ArchiveKind::Rar => {
			let mut open = unrar::Archive::new(archive)
				.open_for_processing()
				.map_err(|e| fail(e.to_string()))?;
			while let Some(header) = open.read_header().map_err(|e| fail(e.to_string()))? {
				let entry = header.entry();
				let relative = safe_relative(&entry.filename);
				open = match relative {
					Some(relative) if entry.is_file() => {
						let path = target.join(relative);
						if let Some(parent) = path.parent() {
							std::fs::create_dir_all(parent).map_err(io(parent))?;
						}
						header.extract_to(&path).map_err(|e| fail(e.to_string()))?
					}
					_ => header.skip().map_err(|e| fail(e.to_string()))?,
				};
			}
		}
	}
	Ok(())
}

fn write_entry(path: &Path, data: &mut dyn Read) -> Result<(), Error> {
	if let Some(parent) = path.parent() {
		std::fs::create_dir_all(parent).map_err(io(parent))?;
	}
	let mut out = std::fs::File::create(path).map_err(io(path))?;
	std::io::copy(data, &mut out).map_err(io(path))?;
	Ok(())
}

fn file_name(path: &Path) -> String {
	path.file_name()
		.map(|n| n.to_string_lossy().into_owned())
		.unwrap_or_default()
}

fn stem(path: &Path) -> String {
	path.file_stem()
		.map(|n| n.to_string_lossy().into_owned())
		.unwrap_or_default()
}

#[cfg(test)]
mod tests {
	use std::io::Write;

	use super::*;

	fn zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
		let mut writer = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
		let options = zip::write::SimpleFileOptions::default();
		for (name, data) in entries {
			writer.start_file(*name, options).unwrap();
			writer.write_all(data).unwrap();
		}
		writer.finish().unwrap().into_inner()
	}

	fn run(mods: &Path, source: &Path) -> Report {
		let work = tempfile::tempdir().unwrap();
		install(mods, source, work.path(), &mut |_| {}, &|| false).unwrap()
	}

	#[test]
	fn installs_from_zip_with_wrapper_and_nested_zip() {
		let temp = tempfile::tempdir().unwrap();
		let mods = temp.path().join("Mods");
		std::fs::create_dir_all(&mods).unwrap();
		let inner = zip(&[("extra.package", b"e")]);
		let archive = temp.path().join("download-123.zip");
		std::fs::write(
			&archive,
			zip(&[
				("CoolMod/readme.txt", b"hi"),
				("CoolMod/a.package", b"a"),
				("CoolMod/Scripts/Deep/cool.ts4script", b"s"),
				("CoolMod/addons.zip", &inner),
				("__MACOSX/CoolMod/._a.package", b"x"),
			]),
		)
		.unwrap();

		let report = run(&mods, &archive);
		assert_eq!(
			report.installed,
			[
				PathBuf::from("CoolMod/cool.ts4script"),
				PathBuf::from("CoolMod/a.package"),
				PathBuf::from("CoolMod/addons/extra.package"),
			]
		);
		assert_eq!(report.skipped, 1);
		assert!(mods.join("CoolMod/cool.ts4script").exists());

		let again = run(&mods, &archive);
		assert!(again.installed.is_empty());
		assert_eq!(again.unchanged, 3);
	}

	#[test]
	fn updates_a_disabled_copy_in_place() {
		let temp = tempfile::tempdir().unwrap();
		let mods = temp.path().join("Mods");
		std::fs::create_dir_all(&mods).unwrap();
		std::fs::write(mods.join("hair.package.disabled"), b"old").unwrap();
		let file = temp.path().join("hair.package");
		std::fs::write(&file, b"new").unwrap();
		let report = run(&mods, &file);
		assert_eq!(report.replaced, [PathBuf::from("hair.package.disabled")]);
		assert_eq!(
			std::fs::read(mods.join("hair.package.disabled")).unwrap(),
			b"new"
		);
		assert!(!mods.join("hair.package").exists());
	}

	#[test]
	fn refuses_what_it_cannot_use() {
		let temp = tempfile::tempdir().unwrap();
		let mods = temp.path().join("Mods");
		let work = tempfile::tempdir().unwrap();
		let text = temp.path().join("notes.txt");
		std::fs::write(&text, b"x").unwrap();
		assert!(matches!(
			install(&mods, &text, work.path(), &mut |_| {}, &|| false),
			Err(Error::Unsupported(_))
		));
		let empty = temp.path().join("empty.zip");
		std::fs::write(&empty, zip(&[("readme.txt", b"x")])).unwrap();
		assert!(matches!(
			install(&mods, &empty, work.path(), &mut |_| {}, &|| false),
			Err(Error::Nothing(_))
		));
	}

	#[test]
	fn depth_fitting() {
		assert_eq!(
			fit_depth(Path::new("a/b/c/d/e/f/g/x.package"), 5),
			Path::new("a/b/c/d/g/x.package")
		);
		assert_eq!(
			fit_depth(Path::new("WW/DLC/Pack/Kink/x.ts4script"), 1),
			Path::new("Kink/x.ts4script")
		);
		assert_eq!(
			fit_depth(Path::new("a/x.ts4script"), 1),
			Path::new("a/x.ts4script")
		);
		assert_eq!(safe_relative(Path::new("../x")), None);
		assert_eq!(
			safe_relative(Path::new("./a/b")),
			Some(PathBuf::from("a/b"))
		);
	}
}
