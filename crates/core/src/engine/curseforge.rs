use std::path::PathBuf;
use std::sync::Arc;

use rust_i18n::t;

use super::{Context, Event, RequestId, TaskKind, TaskState};
use crate::curseforge::{Api, Mod, Sort};
use crate::installed::{self, Record, Source};

fn api(key: String) -> Result<Api, String> {
	Api::new(key).map_err(|e| e.to_string())
}

pub(super) async fn search(
	context: Context,
	request: RequestId,
	key: String,
	query: String,
	sort: Sort,
	index: u32,
) {
	let result = match api(key) {
		Ok(api) => api
			.search(&query, sort, index)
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
		let archive = archive.clone();
		let mods_dir = mods_dir.clone();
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
	let _ = std::fs::remove_dir_all(&work_dir);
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
