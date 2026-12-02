use std::path::PathBuf;
use std::sync::Arc;

use rust_i18n::t;

use super::{Context, Event, RequestId, TaskKind, TaskState};
use crate::curseforge::{Api, File, Mod};
use crate::installed::{self, Record, Source};

fn api(key: String) -> Result<Api, String> {
	Api::new(key).map_err(|e| e.to_string())
}

pub(super) async fn search(
	context: Context,
	request: RequestId,
	key: String,
	search: crate::curseforge::Search,
	index: u32,
) {
	let result = match api(key) {
		Ok(api) if !search.query.trim().is_empty() => api
			.smart_search(&search)
			.await
			.map(Arc::new)
			.map_err(|e| e.to_string()),
		Ok(api) => api
			.search(&search, index)
			.await
			.map(Arc::new)
			.map_err(|e| e.to_string()),
		Err(e) => Err(e),
	};
	context.sink.emit(Event::CfPage {
		request,
		index,
		result,
	});
}

pub(super) async fn mod_page(context: Context, request: RequestId, key: String, mod_id: u64) {
	let result = match api(key) {
		Ok(api) => api
			.mod_page(mod_id)
			.await
			.map(Arc::new)
			.map_err(|e| e.to_string()),
		Err(e) => Err(e),
	};
	context.sink.emit(Event::CfModPage { request, result });
}

pub(super) async fn changelog(
	context: Context,
	request: RequestId,
	key: String,
	mod_id: u64,
	file_id: u64,
) {
	let result = match api(key) {
		Ok(api) => api
			.changelog(mod_id, file_id)
			.await
			.map_err(|e| e.to_string()),
		Err(e) => Err(e),
	};
	context.sink.emit(Event::CfChangelog { request, result });
}

pub(super) async fn author(context: Context, request: RequestId, key: String, author: u64) {
	let result = match api(key) {
		Ok(api) => api
			.author_mods(author)
			.await
			.map(Arc::new)
			.map_err(|e| e.to_string()),
		Err(e) => Err(e),
	};
	context.sink.emit(Event::CfAuthor { request, result });
}

pub(super) async fn categories(context: Context, request: RequestId, key: String) {
	let result = match api(key) {
		Ok(api) => api
			.categories()
			.await
			.map(Arc::new)
			.map_err(|e| e.to_string()),
		Err(e) => Err(e),
	};
	context.sink.emit(Event::CfCategories { request, result });
}

pub(super) async fn mods(context: Context, request: RequestId, key: String, ids: Vec<u64>) {
	let result = match api(key) {
		Ok(api) => api
			.mods(&ids)
			.await
			.map(Arc::new)
			.map_err(|e| e.to_string()),
		Err(e) => Err(e),
	};
	context.sink.emit(Event::CfMods { request, result });
}

pub(super) async fn fetch_image(context: Context, request: RequestId, url: String) {
	let result = match crate::net::Client::new() {
		Ok(client) => client
			.fetch_bytes(&url)
			.await
			.map(Arc::new)
			.map_err(|e| e.to_string()),
		Err(e) => Err(e.to_string()),
	};
	context.sink.emit(Event::Image { request, result });
}

pub(super) fn load_installed(context: &Context, user_dir: PathBuf) {
	let records = installed::load(&context.paths, &user_dir);
	context.sink.emit(Event::InstalledRecords {
		user_dir,
		records: Arc::new(records),
	});
}

/// Downloads the mod's main file, installs it and keeps a record for update checks.
pub(super) async fn install(context: Context, key: String, user_dir: PathBuf, item: Box<Mod>) {
	let task = Arc::new(context.tasks.start(
		TaskKind::Install,
		t!("task.install", name = item.name).into_owned(),
	));
	let result = install_inner(&context, &task, key, &user_dir, &item).await;
	match result {
		Ok(()) => task.finish(TaskState::Succeeded),
		Err(e) if task.is_cancelled() => {
			task.line(e);
			task.finish(TaskState::Cancelled);
		}
		Err(e) => task.fail(e),
	}
	load_installed(&context, user_dir);
	context
		.sink
		.emit(Event::FilesChanged { errors: Vec::new() });
}

async fn install_inner(
	context: &Context,
	task: &Arc<super::task::Task>,
	key: String,
	user_dir: &std::path::Path,
	item: &Mod,
) -> Result<(), String> {
	let api = api(key)?;
	let file = match item.main_file() {
		Some(file) => file.clone(),
		None => return Err(t!("cf.no_file").into_owned()),
	};
	let url = match file.download_url.clone() {
		Some(url) if !url.is_empty() => url,
		_ => api
			.download_url(item.id, file.id)
			.await
			.map_err(|_| t!("cf.site_only", url = item.links.website_url).into_owned())?,
	};
	let work_dir = context
		.scratch_dir(&format!("cf-{}", task.id()))
		.map_err(|e| e.to_string())?;
	let archive = work_dir.join(&file.file_name);
	task.line(t!("cf.downloading", name = file.file_name));
	let progress = |received: u64, total: Option<u64>| {
		if let Some(total) = total.filter(|&t| t > 0) {
			task.progress(received as f32 / total as f32);
		}
	};
	api.client()
		.download(&url, &archive, progress, task.cancelled())
		.await
		.map_err(|e| e.to_string())?;

	let result = place(context, task, user_dir, item, &file, &archive, &work_dir).await;
	let _ = std::fs::remove_dir_all(&work_dir);
	result
}

/// Installs a downloaded file of `item` and keeps a record of it.
async fn place(
	context: &Context,
	task: &Arc<super::task::Task>,
	user_dir: &std::path::Path,
	item: &Mod,
	file: &File,
	archive: &std::path::Path,
	work_dir: &std::path::Path,
) -> Result<(), String> {
	let mods_dir = user_dir.join("Mods");
	let unpack_dir = work_dir.join("unpack");
	let site = (
		Source::Curseforge {
			mod_id: item.id,
			file_id: file.id,
		},
		item.name.clone(),
		file.display_name.clone(),
	);
	let report = {
		let task = task.clone();
		let archive = archive.to_path_buf();
		tokio::task::spawn_blocking(move || {
			let mut log = |line: String| task.line(line);
			crate::library::install_any(
				&mods_dir,
				&archive,
				&unpack_dir,
				&mut log,
				&|| task.is_cancelled(),
				Some(site),
			)
		})
		.await
		.map_err(|e| e.to_string())??
	};
	task.line(t!(
		"task.installed",
		added = report.installed.len(),
		updated = report.replaced.len(),
		same = report.unchanged,
		skipped = report.skipped
	));
	let now = std::time::SystemTime::now()
		.duration_since(std::time::UNIX_EPOCH)
		.map_or(0, |d| d.as_secs() as i64);
	installed::record(
		&context.paths,
		user_dir,
		Record {
			source: Source::Curseforge {
				mod_id: item.id,
				file_id: file.id,
			},
			name: item.name.clone(),
			version: file.display_name.clone(),
			files: report.files,
			installed: now,
		},
	)
	.map_err(|e| e.to_string())
}

/// A file the browser downloaded for an awaited mod; it stays in the downloads folder.
pub(super) async fn install_file(
	context: Context,
	expected: super::browser::Expected,
	path: std::path::PathBuf,
) {
	let task = Arc::new(context.tasks.start(
		TaskKind::Install,
		t!("task.install", name = expected.item.name).into_owned(),
	));
	task.line(t!("cf.from_browser", path = path.display()));
	let result = match context.scratch_dir(&format!("cf-{}", task.id())) {
		Ok(work_dir) => {
			let result = place(
				&context,
				&task,
				&expected.user_dir,
				&expected.item,
				&expected.file,
				&path,
				&work_dir,
			)
			.await;
			let _ = std::fs::remove_dir_all(&work_dir);
			result
		}
		Err(e) => Err(e.to_string()),
	};
	match result {
		Ok(()) => task.finish(TaskState::Succeeded),
		Err(e) => task.fail(e),
	}
	load_installed(&context, expected.user_dir);
	context
		.sink
		.emit(Event::FilesChanged { errors: Vec::new() });
}

/// Ties a library mod to a CurseForge mod; the first update check then offers its newest file.
pub(super) async fn link(
	context: Context,
	key: String,
	user_dir: PathBuf,
	id: String,
	text: String,
) {
	let found = match api(key) {
		Ok(api) => api.find(&text).await.map_err(|e| e.to_string()),
		Err(e) => Err(e),
	};
	let action = match found {
		Ok(Some(item)) => crate::library::Action::SetSource {
			id,
			source: Some(Source::Curseforge {
				mod_id: item.id,
				file_id: 0,
			}),
			version: String::new(),
		},
		Ok(None) => {
			context.sink.emit(Event::FilesChanged {
				errors: vec![t!("cf.not_found", text = text).into_owned()],
			});
			return;
		}
		Err(e) => {
			context.sink.emit(Event::FilesChanged { errors: vec![e] });
			return;
		}
	};
	let paths = context.paths.clone();
	let sink = context.sink.clone();
	let _ = tokio::task::spawn_blocking(move || {
		let outcome = crate::library::run(&paths, &user_dir, action);
		sink.emit(Event::Library {
			user_dir,
			snapshot: outcome.snapshot.map(Arc::new),
			blocked: outcome.blocked,
		});
		if !outcome.errors.is_empty() {
			sink.emit(Event::FilesChanged {
				errors: outcome.errors,
			});
		}
	})
	.await;
}

/// A library mod and the CurseForge file most of its files come from.
#[derive(Debug, Clone, PartialEq)]
pub struct Suggestion {
	pub lib_id: String,
	pub lib_name: String,
	pub item: Mod,
	pub file: File,
	/// Files of the library mod found in that CurseForge file.
	pub matched: usize,
	pub total: usize,
}

/// Fingerprints go to the API in batches of this many.
const BATCH: usize = 500;

/// Finds the CurseForge mods behind library mods by their files' fingerprints.
pub(super) async fn identify(
	context: Context,
	request: RequestId,
	key: String,
	user_dir: PathBuf,
	only: Option<Vec<String>>,
) {
	let task = Arc::new(
		context
			.tasks
			.start(TaskKind::Identify, t!("cf.identify_task").into_owned()),
	);
	let result = identify_inner(&task, key, &user_dir, only).await;
	match &result {
		Ok(found) => {
			task.line(t!("cf.identified", n = found.len()));
			task.finish(TaskState::Succeeded);
		}
		Err(_) if task.is_cancelled() => task.finish(TaskState::Cancelled),
		Err(e) => task.fail(e),
	}
	context.sink.emit(Event::CfIdentified {
		request,
		result: result.map(Arc::new),
	});
}

type Owners = std::collections::HashMap<u32, Vec<String>>;

async fn identify_inner(
	task: &Arc<super::task::Task>,
	key: String,
	user_dir: &std::path::Path,
	only: Option<Vec<String>>,
) -> Result<Vec<Suggestion>, String> {
	let api = api(key)?;
	let root = crate::library::default_root(user_dir);
	let library = crate::library::Library::open(&root).map_err(|e| e.to_string())?;
	let mods: Vec<(String, String, Vec<PathBuf>)> = library
		.mods
		.iter()
		.filter(|m| only.as_ref().is_none_or(|ids| ids.contains(&m.id)))
		.map(|m| (m.id.clone(), m.name.clone(), library.files(&m.id)))
		.collect();
	let total: usize = mods.iter().map(|(_, _, files)| files.len()).sum();
	task.line(t!("cf.hashing", n = total));

	let owners: Owners = {
		let task = task.clone();
		let mods = mods.clone();
		let dir = root.join("mods");
		tokio::task::spawn_blocking(move || {
			let mut owners = Owners::default();
			let mut done = 0;
			for (id, _, files) in &mods {
				for file in files {
					if task.is_cancelled() {
						return owners;
					}
					if let Ok(fp) = crate::curseforge::fingerprint_file(&dir.join(id).join(file)) {
						owners.entry(fp).or_default().push(id.clone());
					}
					done += 1;
					task.progress(done as f32 / total.max(1) as f32 * 0.9);
				}
			}
			owners
		})
		.await
		.map_err(|e| e.to_string())?
	};
	if task.is_cancelled() {
		return Err(t!("net.cancelled").into_owned());
	}

	let fingerprints: Vec<u32> = owners.keys().copied().collect();
	let mut matches = Vec::new();
	for chunk in fingerprints.chunks(BATCH) {
		matches.extend(api.fingerprints(chunk).await.map_err(|e| e.to_string())?);
	}

	// Per library mod: which CurseForge file holds how many of its files.
	let mut counts: std::collections::HashMap<String, Vec<(usize, usize)>> = Default::default();
	for (ix, found) in matches.iter().enumerate() {
		let mut per_mod: std::collections::HashMap<&String, usize> = Default::default();
		for fp in &found.fingerprints {
			for id in owners.get(fp).into_iter().flatten() {
				*per_mod.entry(id).or_default() += 1;
			}
		}
		for (id, n) in per_mod {
			counts.entry(id.clone()).or_default().push((ix, n));
		}
	}
	let mut picked = Vec::new();
	for (id, name, files) in &mods {
		let best = counts.get(id).and_then(|c| {
			c.iter().max_by(|a, b| {
				a.1.cmp(&b.1).then(
					matches[a.0]
						.file
						.file_date
						.cmp(&matches[b.0].file.file_date),
				)
			})
		});
		if let Some(&(ix, matched)) = best {
			picked.push((id.clone(), name.clone(), files.len(), ix, matched));
		}
	}

	let mut ids: Vec<u64> = picked.iter().map(|p| matches[p.3].mod_id).collect();
	ids.sort_unstable();
	ids.dedup();
	let details = api.mods(&ids).await.map_err(|e| e.to_string())?;
	task.progress(1.0);
	Ok(picked
		.into_iter()
		.filter_map(|(lib_id, lib_name, total, ix, matched)| {
			let found = &matches[ix];
			let item = details.iter().find(|m| m.id == found.mod_id)?.clone();
			Some(Suggestion {
				lib_id,
				lib_name,
				item,
				file: found.file.clone(),
				matched,
				total,
			})
		})
		.collect())
}
