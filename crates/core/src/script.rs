//! .ts4script files: zip archives of Python modules.

use std::path::Path;

use rust_i18n::t;

#[derive(Debug, thiserror::Error)]
pub enum Error {
	#[error("{}", t!("script.io", error = .0))]
	Io(#[from] std::io::Error),
	#[error("{}", t!("script.not_zip"))]
	NotZip,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Contents {
	/// `.pyc` and `.py` files.
	pub modules: usize,
	pub files: usize,
	/// Top-level packages, the names tracebacks show.
	pub roots: Vec<String>,
}

/// Reads only the zip's file list.
pub fn read_contents(path: &Path) -> Result<Contents, Error> {
	let file = std::fs::File::open(path)?;
	let archive = zip::ZipArchive::new(file).map_err(|e| match e {
		zip::result::ZipError::Io(e) => Error::Io(e),
		_ => Error::NotZip,
	})?;
	let mut contents = Contents::default();
	for name in archive.file_names() {
		let Ok(name) = name else {
			continue;
		};
		if name.ends_with('/') {
			continue;
		}
		contents.files += 1;
		let lower = name.to_lowercase();
		if lower.ends_with(".pyc") || lower.ends_with(".py") {
			contents.modules += 1;
			let root = name.split('/').next().unwrap_or_default();
			let root = root
				.strip_suffix(".pyc")
				.or_else(|| root.strip_suffix(".py"))
				.unwrap_or(root);
			if !root.is_empty() && !contents.roots.iter().any(|r| r == root) {
				contents.roots.push(root.to_owned());
			}
		}
	}
	Ok(contents)
}

#[cfg(test)]
pub(crate) mod tests {
	use std::io::Write;

	use super::*;

	/// A zip with empty files of these names.
	pub(crate) fn script(names: &[&str]) -> Vec<u8> {
		let mut writer = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
		let options = zip::write::SimpleFileOptions::default()
			.compression_method(zip::CompressionMethod::Stored);
		for name in names {
			writer.start_file(*name, options).unwrap();
			writer.write_all(b"").unwrap();
		}
		writer.finish().unwrap().into_inner()
	}

	#[test]
	fn counts_modules() {
		let temp = tempfile::tempdir().unwrap();
		let path = temp.path().join("a.ts4script");
		std::fs::write(
			&path,
			script(&["mod/__init__.pyc", "mod/a.py", "readme.txt"]),
		)
		.unwrap();
		assert_eq!(
			read_contents(&path).unwrap(),
			Contents {
				modules: 2,
				files: 3,
				roots: vec!["mod".into()],
			}
		);
		std::fs::write(&path, b"not a zip").unwrap();
		assert!(matches!(read_contents(&path), Err(Error::NotZip)));
	}
}
