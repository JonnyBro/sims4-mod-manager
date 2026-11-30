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
	let planned = match crate::net::Client::with_cookies() {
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
	let source_link = Source::Link {
		url: url.to_owned(),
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
