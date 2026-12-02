use std::path::{Path, PathBuf};
use std::sync::Arc;

use rust_i18n::t;

use super::task::Task;
use super::{Context, Event, TaskKind, TaskState};
use crate::installed::{self, Record, Source};
use crate::links::{self, Plan, Resolved};

/// Downloads what a link points to and installs it as one mod.
///
/// A mod site page with several files and no `pick` that fits is answered with
/// [`Event::LinkChoices`] instead.
pub(super) async fn install(
	context: Context,
	user_dir: PathBuf,
	url: String,
	pick: Option<String>,
) {
	let url = url.trim().to_owned();
	let planned = match client(&context) {
		Ok(client) => links::plan(&client, &url, pick.as_deref())
			.await
			.map(|plan| (client, plan))
			.map_err(|e| e.to_string()),
		Err(e) => Err(e.to_string()),
	};
	let (client, target) = match planned {
		Ok((client, Plan::Go(target))) => (client, target),
		Ok((_, Plan::Choose { title, choices })) => {
			context.sink.emit(Event::LinkChoices {
				user_dir,
				url,
				title,
				choices: Arc::new(choices),
			});
			return;
		}
		Err(error) => {
			context.sink.emit(Event::FilesChanged {
				errors: vec![error],
			});
			return;
		}
	};
	let label = links::host_of(&url)
		.map(links::Host::label)
		.filter(|l| !l.is_empty())
		.map_or_else(|| url.clone(), str::to_owned);
	let task = Arc::new(context.tasks.start(
		TaskKind::Install,
		t!("task.install", name = label).into_owned(),
	));
	let job = Job {
		client: &client,
		url: &url,
		target: &target,
		user_dir: &user_dir,
	};
	let result = match context.scratch_dir(&format!("link-{}", task.id())) {
		Ok(work_dir) => {
			let result = install_inner(&context, &task, &job, &work_dir).await;
			let _ = std::fs::remove_dir_all(&work_dir);
			result
		}
		Err(e) => Err(e.to_string()),
	};
	match result {
		Ok(()) => task.finish(TaskState::Succeeded),
		Err(e) if task.is_cancelled() => {
			task.line(e);
			task.finish(TaskState::Cancelled);
		}
		Err(e) => task.fail(e),
	}
	super::curseforge::load_installed(&context, user_dir);
	context
		.sink
		.emit(Event::FilesChanged { errors: Vec::new() });
}

struct Job<'a> {
	client: &'a crate::net::Client,
	url: &'a str,
	target: &'a links::Target,
	user_dir: &'a Path,
}

async fn install_inner(
	context: &Context,
	task: &Arc<Task>,
	job: &Job<'_>,
	work_dir: &Path,
) -> Result<(), String> {
	let (client, url, user_dir) = (job.client, job.url, job.user_dir);
	task.line(t!("link.resolving", url = url));
	let resolved = links::resolve(client, job.target)
		.await
		.map_err(|e| e.to_string())?;
	let downloaded = download(client, task, &resolved, &work_dir.join("files")).await?;

	let (source, title) = match downloaded.as_slice() {
		[single] => {
			let title = if resolved.title.is_empty() {
				single
					.file_stem()
					.map(|s| s.to_string_lossy().into_owned())
					.unwrap_or_default()
			} else {
				resolved.title.clone()
			};
			(single.clone(), title)
		}
		_ => {
			let title = if resolved.title.is_empty() {
				resolved.host.label().to_owned()
			} else {
				resolved.title.clone()
			};
			// The folder becomes the mod, named after the shared folder.
			let dir = work_dir.join("folder").join(folder_name(&title));
			if let Some(parent) = dir.parent() {
				std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
			}
			std::fs::rename(work_dir.join("files"), &dir).map_err(|e| e.to_string())?;
			(dir, title)
		}
	};

	let mods_dir = user_dir.join("Mods");
	let unpack_dir = work_dir.join("unpack");
	// A one-time nxm link is no use for updates; its mod page is.
	let source_link = Source::Link {
		url: job.target.source.clone().unwrap_or_else(|| url.to_owned()),
		pick: job.target.pick.clone(),
	};
	let site = (source_link.clone(), title.clone(), resolved.version.clone());
	let report = {
		let task = task.clone();
		tokio::task::spawn_blocking(move || {
			let mut log = |line: String| task.line(line);
			if source.is_dir() {
				crate::install::unpack_archives(&source, &mut log).map_err(|e| e.to_string())?;
			}
			crate::library::install_any(
				&mods_dir,
				&source,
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
			source: source_link,
			name: title,
			version: resolved.version,
			files: report.files,
			installed: now,
		},
	)
	.map_err(|e| e.to_string())
}

/// Every file of the link into `dir`, one after another.
async fn download(
	client: &crate::net::Client,
	task: &Arc<Task>,
	resolved: &Resolved,
	dir: &Path,
) -> Result<Vec<PathBuf>, String> {
	let count = resolved.files.len();
	let sizes: Option<u64> = resolved.files.iter().map(|f| f.size).sum();
	let mut done = 0u64;
	let mut paths = Vec::with_capacity(count);
	for (ix, remote) in resolved.files.iter().enumerate() {
		if task.is_cancelled() {
			return Err(t!("net.cancelled").into_owned());
		}
		let name = remote.name();
		task.line(if count > 1 {
			t!("link.downloading_n", name = name, n = ix + 1, total = count)
		} else if name.is_empty() {
			t!("link.downloading_any")
		} else {
			t!("cf.downloading", name = name)
		});
		let progress = |received: u64, size: Option<u64>| {
			let fraction = match (sizes, size) {
				(Some(all), _) if all > 0 => (done + received) as f32 / all as f32,
				(_, Some(size)) if size > 0 => {
					(ix as f32 + received as f32 / size as f32) / count as f32
				}
				_ => return,
			};
			task.progress(fraction.min(1.0));
		};
		let path = links::fetch(client, remote, dir, progress, task.cancelled())
			.await
			.map_err(|e| e.to_string())?;
		done += std::fs::metadata(&path).map_or(0, |m| m.len());
		paths.push(path);
	}
	Ok(paths)
}

fn folder_name(title: &str) -> String {
	let name: String = title
		.chars()
		.map(|c| {
			if c == '/' || c == '\\' || c.is_control() {
				'_'
			} else {
				c
			}
		})
		.collect();
	let name = name.trim().trim_start_matches('.');
	if name.is_empty() {
		"mod".to_owned()
	} else {
		name.to_owned()
	}
}

/// What a check found for one library mod; mods with nothing new are left out.
#[derive(Debug, Clone, PartialEq)]
pub struct LinkStatus {
	/// The library mod.
	pub id: String,
	pub found: Found,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Found {
	/// The label the link shows now; empty when the host gives none.
	Version(String),
	/// The page changed and no longer has the file picked before.
	Choose,
	/// CurseForge has a newer main file than the one installed.
	Curseforge(Box<crate::curseforge::Mod>),
	Failed(String),
}

/// Reads every source in the library for what is newest there.
pub(super) async fn check(
	context: Context,
	request: super::RequestId,
	user_dir: PathBuf,
	key: Option<String>,
) {
	let task = Arc::new(
		context
			.tasks
			.start(TaskKind::Check, t!("link.check_task").into_owned()),
	);
	let root = crate::library::default_root(&user_dir);
	let library = crate::library::Library::open(&root).ok();
	let sources: Vec<(String, Source)> = library
		.iter()
		.flat_map(|l| l.mods.iter())
		.filter_map(|m| m.source.clone().map(|s| (m.id.clone(), s)))
		.collect();
	let mut found = Vec::new();
	if let Some(key) = key {
		found.extend(check_curseforge(&task, key, &sources).await);
	}
	let links: Vec<(&String, &String, &Option<String>)> = sources
		.iter()
		.filter_map(|(id, s)| match s {
			Source::Link { url, pick } => Some((id, url, pick)),
			Source::Curseforge { .. } => None,
		})
		.collect();
	let client = match client(&context) {
		Ok(client) => Some(client),
		Err(e) => {
			task.line(e.to_string());
			None
		}
	};
	for (n, (id, url, pick)) in links.iter().enumerate() {
		let Some(client) = &client else {
			break;
		};
		if task.is_cancelled() {
			break;
		}
		task.progress(n as f32 / links.len().max(1) as f32);
		let status = match links::latest_version(client, url, pick.as_deref()).await {
			Ok(Some(version)) => Found::Version(version),
			Ok(None) => Found::Choose,
			Err(e) => {
				task.line(t!("link.check_failed", url = url, error = e.to_string()));
				Found::Failed(e.to_string())
			}
		};
		found.push(LinkStatus {
			id: (*id).clone(),
			found: status,
		});
	}
	task.progress(1.0);
	task.line(t!("link.check_done", n = sources.len()));
	task.finish(if task.is_cancelled() {
		TaskState::Cancelled
	} else {
		TaskState::Succeeded
	});
	context.sink.emit(Event::SourceUpdates {
		request,
		user_dir,
		result: Ok(Arc::new(found)),
	});
}

/// One request for all CurseForge mods; a file id of 0 means never downloaded through the manager.
async fn check_curseforge(
	task: &Arc<Task>,
	key: String,
	sources: &[(String, Source)],
) -> Vec<LinkStatus> {
	let tied: Vec<(&String, u64, u64)> = sources
		.iter()
		.filter_map(|(id, s)| match s {
			Source::Curseforge { mod_id, file_id } => Some((id, *mod_id, *file_id)),
			Source::Link { .. } => None,
		})
		.collect();
	if tied.is_empty() {
		return Vec::new();
	}
	let mut ids: Vec<u64> = tied.iter().map(|t| t.1).collect();
	ids.sort_unstable();
	ids.dedup();
	let latest = match crate::curseforge::Api::new(key) {
		Ok(api) => api.mods(&ids).await.map_err(|e| e.to_string()),
		Err(e) => Err(e.to_string()),
	};
	let latest = match latest {
		Ok(latest) => latest,
		Err(e) => {
			task.line(t!("link.check_cf_failed", error = e));
			return Vec::new();
		}
	};
	tied.into_iter()
		.filter_map(|(id, mod_id, file_id)| {
			let item = latest.iter().find(|m| m.id == mod_id)?;
			let newest = item.main_file()?;
			(newest.id != file_id).then(|| LinkStatus {
				id: id.clone(),
				found: Found::Curseforge(Box::new(item.clone())),
			})
		})
		.collect()
}

/// A client that carries the person's Patreon and LoversLab sign-ins, if they gave them.
fn client(context: &Context) -> crate::net::Result<crate::net::Client> {
	let session = context.settings.patreon_session.trim();
	let mut preset: Vec<(&str, String)> = Vec::new();
	if !session.is_empty() {
		preset.push(("https://www.patreon.com", format!("session_id={session}")));
	}
	for pair in context.settings.loverslab_cookies.split(';') {
		let pair = pair.trim();
		if pair.contains('=') {
			preset.push(("https://www.loverslab.com", pair.to_owned()));
		}
	}
	crate::net::Client::with_cookies(&preset).map(|c| c.with_nexus_key(&context.settings.nexus_key))
}
