//! Files the author lets people download only on the website: the browser fetches them, this
//! watches the downloads folder and installs each one once its hash matches.

use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use rust_i18n::t;

use super::{Context, Event};
use crate::curseforge::{File, Mod};

const POLL: Duration = Duration::from_secs(2);
/// A download that started a little before the button was pressed still counts.
const SLACK: Duration = Duration::from_secs(60);
const PARTIAL: [&str; 5] = ["part", "crdownload", "download", "tmp", "opdownload"];

#[derive(Debug, Clone)]
pub(super) struct Expected {
	pub item: Mod,
	pub file: File,
	pub sha1: String,
	pub user_dir: PathBuf,
	since: SystemTime,
}

/// What the window shows of one awaited file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Awaited {
	pub mod_id: u64,
	pub name: String,
	pub file_name: String,
	pub page: String,
}

#[derive(Default)]
pub(super) struct Waiting {
	entries: Mutex<Vec<Expected>>,
	running: AtomicBool,
}

impl Waiting {
	fn lock(&self) -> std::sync::MutexGuard<'_, Vec<Expected>> {
		self.entries
			.lock()
			.unwrap_or_else(std::sync::PoisonError::into_inner)
	}

	fn list(&self) -> Vec<Awaited> {
		self.lock()
			.iter()
			.map(|e| Awaited {
				mod_id: e.item.id,
				name: e.item.name.clone(),
				file_name: e.file.file_name.clone(),
				page: e.item.download_page(e.file.id),
			})
			.collect()
	}

	pub(super) fn is_empty(&self) -> bool {
		self.lock().is_empty()
	}

	/// Takes the entry whose hash is `sha1`, if one waits for it.
	pub(super) fn take(&self, sha1: &str) -> Option<Expected> {
		let mut entries = self.lock();
		let ix = entries.iter().position(|e| e.sha1 == sha1)?;
		Some(entries.remove(ix))
	}

	fn sizes(&self) -> Vec<u64> {
		self.lock().iter().map(|e| e.file.file_length).collect()
	}
}

pub(super) fn emit_list(context: &Context) {
	context
		.sink
		.emit(Event::Awaiting(Arc::new(context.waiting.list())));
}

/// Adds the mod's main file to the list and starts watching if nothing watches yet.
pub(super) async fn wait(context: Context, key: String, user_dir: PathBuf, item: Box<Mod>) {
	let Some(mut file) = item.main_file().cloned() else {
		context.sink.emit(Event::FilesChanged {
			errors: vec![t!("cf.no_file").into_owned()],
		});
		return;
	};
	if file.sha1().is_none() {
		match crate::curseforge::Api::new(key) {
			Ok(api) => {
				if let Ok(full) = api.file(item.id, file.id).await {
					file = full;
				}
			}
			Err(e) => tracing::warn!("CurseForge: {e}"),
		}
	}
	let Some(sha1) = file.sha1() else {
		context.sink.emit(Event::FilesChanged {
			errors: vec![t!("cf.no_hash", name = item.name).into_owned()],
		});
		return;
	};
	{
		let mut entries = context.waiting.lock();
		entries.retain(|e| e.item.id != item.id);
		entries.push(Expected {
			item: *item,
			file,
			sha1,
			user_dir,
			since: SystemTime::now(),
		});
	}
	emit_list(&context);
	if !context.waiting.running.swap(true, Ordering::AcqRel) {
		tokio::spawn(watch(context));
	}
}

pub(super) fn cancel(context: &Context, mod_id: u64) {
	context.waiting.lock().retain(|e| e.item.id != mod_id);
	emit_list(context);
}

async fn watch(context: Context) {
	// Hashes by path, size and time, so a big file is read once.
	let mut seen: HashMap<(PathBuf, u64, SystemTime), String> = HashMap::new();
	loop {
		while !context.waiting.is_empty() {
			tokio::time::sleep(POLL).await;
			look(&context, &mut seen).await;
		}
		context.waiting.running.store(false, Ordering::Release);
		// A file may have been added between the last look and the flag going down.
		if context.waiting.is_empty() || context.waiting.running.swap(true, Ordering::AcqRel) {
			return;
		}
	}
}

async fn look(context: &Context, seen: &mut HashMap<(PathBuf, u64, SystemTime), String>) {
	let Some(dir) = context.settings.downloads_dir() else {
		return;
	};
	let oldest = context
		.waiting
		.lock()
		.iter()
		.map(|e| e.since)
		.min()
		.unwrap_or_else(SystemTime::now)
		.checked_sub(SLACK)
		.unwrap_or(SystemTime::UNIX_EPOCH);
	let sizes = context.waiting.sizes();
	for (path, meta) in candidates(&dir, oldest, &sizes) {
		let key = (
			path.clone(),
			meta.len(),
			meta.modified().unwrap_or(SystemTime::UNIX_EPOCH),
		);
		let sha1 = match seen.get(&key) {
			Some(sha1) => sha1.clone(),
			None => {
				let file = path.clone();
				let Ok(Ok(sha1)) = tokio::task::spawn_blocking(move || sha1_file(&file)).await
				else {
					continue;
				};
				seen.insert(key, sha1.clone());
				sha1
			}
		};
		if let Some(expected) = context.waiting.take(&sha1) {
			emit_list(context);
			tokio::spawn(super::curseforge::install_file(
				context.clone(),
				expected,
				path,
			));
		}
	}
}

/// Finished files new enough and of a size some awaited file has.
fn candidates(dir: &Path, oldest: SystemTime, sizes: &[u64]) -> Vec<(PathBuf, std::fs::Metadata)> {
	let Ok(read) = std::fs::read_dir(dir) else {
		return Vec::new();
	};
	read.flatten()
		.filter_map(|entry| {
			let path = entry.path();
			let partial = path
				.extension()
				.is_some_and(|e| PARTIAL.iter().any(|p| e.eq_ignore_ascii_case(p)));
			let meta = entry.metadata().ok()?;
			let fresh = meta.modified().is_ok_and(|m| m >= oldest);
			let size_fits = sizes.iter().any(|&s| s == 0 || s == meta.len());
			(meta.is_file() && !partial && fresh && size_fits).then_some((path, meta))
		})
		.collect()
}

pub(super) fn sha1_file(path: &Path) -> std::io::Result<String> {
	use sha1::{Digest, Sha1};

	let mut file = std::fs::File::open(path)?;
	let mut hasher = Sha1::new();
	let mut buf = vec![0u8; 1 << 16];
	loop {
		let n = file.read(&mut buf)?;
		if n == 0 {
			break;
		}
		hasher.update(&buf[..n]);
	}
	Ok(hasher
		.finalize()
		.iter()
		.map(|b| format!("{b:02x}"))
		.collect())
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn hashes_and_picks_candidates() {
		let temp = tempfile::tempdir().unwrap();
		let done = temp.path().join("mod.zip");
		std::fs::write(&done, b"abc").unwrap();
		std::fs::write(temp.path().join("other.zip.part"), b"abc").unwrap();
		std::fs::write(temp.path().join("big.zip"), b"abcdef").unwrap();
		assert_eq!(
			sha1_file(&done).unwrap(),
			"a9993e364706816aba3e25717850c26c9cd0d89d"
		);
		let found: Vec<PathBuf> = candidates(temp.path(), SystemTime::UNIX_EPOCH, &[3])
			.into_iter()
			.map(|(p, _)| p)
			.collect();
		assert_eq!(found, [done]);
	}
}
