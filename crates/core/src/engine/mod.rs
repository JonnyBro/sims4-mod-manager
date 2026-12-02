//! The UI sends [`Command`]s; the engine runs them on tokio and answers with [`Event`]s.

mod browser;
mod curseforge;
mod links;
mod messages;
mod task;
mod update;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc as std_mpsc;
use std::thread::JoinHandle;

use rust_i18n::t;
use tokio::sync::mpsc;

use crate::game::Games;
use crate::paths::AppPaths;
use crate::settings::Settings;

pub use browser::Awaited;
pub use curseforge::Suggestion;
pub use links::{Found, LinkStatus};
pub use messages::{Command, Event, RequestId};
pub use task::{TaskId, TaskKind, TaskSnapshot, TaskState};

/// Called after every event so the UI can wake up and repaint.
pub type Notifier = Arc<dyn Fn() + Send + Sync>;

#[derive(Clone)]
pub(crate) struct EventSink {
	tx: std_mpsc::Sender<Event>,
	notify: Notifier,
}

impl EventSink {
	pub(crate) fn emit(&self, event: Event) {
		if self.tx.send(event).is_ok() {
			(self.notify)();
		}
	}
}

pub struct Engine {
	commands: Option<mpsc::UnboundedSender<Command>>,
	events: std_mpsc::Receiver<Event>,
	thread: Option<JoinHandle<()>>,
}

impl Engine {
	pub fn start(paths: AppPaths, settings: Settings, notify: Notifier) -> std::io::Result<Self> {
		let runtime = tokio::runtime::Builder::new_multi_thread()
			.enable_all()
			.thread_name("engine-worker")
			.build()?;
		let (cmd_tx, cmd_rx) = mpsc::unbounded_channel();
		let (event_tx, event_rx) = std_mpsc::channel();
		let sink = EventSink {
			tx: event_tx,
			notify,
		};
		let thread = std::thread::Builder::new()
			.name("engine".into())
			.spawn(move || {
				runtime.block_on(run(paths, settings, cmd_rx, sink));
				// Jobs still running must not keep the app from quitting.
				runtime.shutdown_timeout(std::time::Duration::from_secs(3));
			})?;
		Ok(Self {
			commands: Some(cmd_tx),
			events: event_rx,
			thread: Some(thread),
		})
	}

	pub fn send(&self, command: Command) {
		if let Some(tx) = &self.commands
			&& tx.send(command).is_err()
		{
			tracing::error!("engine is not running, command dropped");
		}
	}

	pub fn poll_events(&self) -> impl Iterator<Item = Event> + '_ {
		self.events.try_iter()
	}
}

impl Drop for Engine {
	fn drop(&mut self) {
		// Closing the channel ends the command loop, which lets the thread exit.
		self.commands.take();
		if let Some(thread) = self.thread.take()
			&& thread.join().is_err()
		{
			tracing::error!("engine thread panicked");
		}
	}
}

/// What every job may need; cheap to clone into one.
#[derive(Clone)]
pub(crate) struct Context {
	paths: AppPaths,
	settings: Arc<Settings>,
	sink: EventSink,
	tasks: task::Tasks,
	scratch: Arc<Scratch>,
	waiting: Arc<browser::Waiting>,
}

impl Context {
	fn scratch_dir(&self, name: &str) -> std::io::Result<PathBuf> {
		let dir = self.scratch.0.join(name);
		std::fs::create_dir_all(&dir)?;
		Ok(dir)
	}
}

/// Removed on stop; folders of killed runs are removed at start.
struct Scratch(PathBuf);

impl Scratch {
	fn create(paths: &AppPaths) -> Self {
		let root = paths.cache_dir().join("scratch");
		if let Ok(read) = std::fs::read_dir(&root) {
			for entry in read.flatten() {
				let stale = entry
					.file_name()
					.to_str()
					.and_then(|name| name.parse::<u32>().ok())
					.is_some_and(|pid| !Path::new(&format!("/proc/{pid}")).exists());
				if stale {
					let _ = std::fs::remove_dir_all(entry.path());
				}
			}
		}
		Self(root.join(std::process::id().to_string()))
	}
}

impl Drop for Scratch {
	fn drop(&mut self) {
		if let Err(e) = std::fs::remove_dir_all(&self.0)
			&& e.kind() != std::io::ErrorKind::NotFound
		{
			tracing::warn!("could not remove {}: {e}", self.0.display());
		}
	}
}

async fn run(
	paths: AppPaths,
	settings: Settings,
	mut commands: mpsc::UnboundedReceiver<Command>,
	sink: EventSink,
) {
	tracing::info!("engine started");
	let mut context = Context {
		scratch: Arc::new(Scratch::create(&paths)),
		paths,
		settings: Arc::new(settings),
		tasks: task::Tasks::new(sink.clone()),
		waiting: Arc::default(),
		sink,
	};

	while let Some(command) = commands.recv().await {
		match command {
			Command::SaveSettings(settings) => save_settings(&mut context, settings).await,
			Command::RefreshGames => {
				let settings = context.settings.clone();
				let sink = context.sink.clone();
				tokio::task::spawn_blocking(move || {
					sink.emit(Event::GamesLoaded(Arc::new(Games::scan(&settings))));
				});
			}
			Command::ScanMods { request, mods_dir } => {
				let sink = context.sink.clone();
				tokio::task::spawn_blocking(move || {
					let result = crate::mods::scan(&mods_dir).map(Arc::new).map_err(|e| {
						t!("err.io", path = mods_dir.display(), source = e).into_owned()
					});
					sink.emit(Event::ModsScanned { request, result });
				});
			}
			Command::SetEnabled {
				mods_dir,
				files,
				enabled,
			} => {
				let sink = context.sink.clone();
				tokio::task::spawn_blocking(move || {
					let errors = crate::mods::set_enabled(&mods_dir, &files, enabled);
					sink.emit(Event::FilesChanged { errors });
				});
			}
			Command::Install { mods_dir, sources } => {
				tokio::spawn(install(context.clone(), mods_dir, sources));
			}
			Command::FixDepth { mods_dir, files } => {
				let sink = context.sink.clone();
				tokio::task::spawn_blocking(move || {
					let errors = crate::mods::fix_depth(&mods_dir, &files);
					sink.emit(Event::FilesChanged { errors });
				});
			}
			Command::Trash { mods_dir, paths } => {
				let sink = context.sink.clone();
				tokio::task::spawn_blocking(move || {
					let errors = crate::mods::trash(&mods_dir, &paths);
					sink.emit(Event::FilesChanged { errors });
				});
			}
			Command::RestoreResourceCfg { mods_dir } => {
				let sink = context.sink.clone();
				tokio::task::spawn_blocking(move || {
					let errors = match crate::mods::restore_resource_cfg(&mods_dir) {
						Ok(()) => Vec::new(),
						Err(e) => vec![
							t!(
								"err.io",
								path = mods_dir.join("Resource.cfg").display(),
								source = e
							)
							.into_owned(),
						],
					};
					sink.emit(Event::FilesChanged { errors });
				});
			}
			Command::CfSearch {
				request,
				key,
				search,
				index,
			} => {
				tokio::spawn(curseforge::search(
					context.clone(),
					request,
					key,
					search,
					index,
				));
			}
			Command::CfModPage {
				request,
				key,
				mod_id,
			} => {
				tokio::spawn(curseforge::mod_page(context.clone(), request, key, mod_id));
			}
			Command::CfChangelog {
				request,
				key,
				mod_id,
				file_id,
			} => {
				tokio::spawn(curseforge::changelog(
					context.clone(),
					request,
					key,
					mod_id,
					file_id,
				));
			}
			Command::CfAuthor {
				request,
				key,
				author,
			} => {
				tokio::spawn(curseforge::author(context.clone(), request, key, author));
			}
			Command::CfCategories { request, key } => {
				tokio::spawn(curseforge::categories(context.clone(), request, key));
			}
			Command::CfMods { request, key, ids } => {
				tokio::spawn(curseforge::mods(context.clone(), request, key, ids));
			}
			Command::CfInstall {
				key,
				user_dir,
				item,
			} => {
				tokio::spawn(curseforge::install(context.clone(), key, user_dir, item));
			}
			Command::InstallLink {
				user_dir,
				url,
				pick,
			} => {
				tokio::spawn(links::install(context.clone(), user_dir, url, pick));
			}
			Command::CheckSources {
				request,
				user_dir,
				key,
			} => {
				tokio::spawn(links::check(context.clone(), request, user_dir, key));
			}
			Command::ImportPatreonCookie { request } => {
				let sink = context.sink.clone();
				tokio::task::spawn_blocking(move || {
					let result = crate::cookies::find("patreon.com", "session_id");
					sink.emit(Event::CookieFound { request, result });
				});
			}
			Command::ImportLoversLabCookies { request } => {
				let sink = context.sink.clone();
				tokio::task::spawn_blocking(move || {
					let [main, extra @ ..] = crate::links::loverslab::COOKIES;
					let result = crate::cookies::find_many("loverslab.com", main, &extra).and_then(
						|(mut found, others)| {
							// The member id alone is a session that ends with the browser.
							if !others.iter().any(|(name, _)| name == "ips4_login_key") {
								return Err(t!("link.loverslab_remember").into_owned());
							}
							let mut pairs = vec![format!("{main}={}", found.value)];
							pairs.extend(others.iter().map(|(n, v)| format!("{n}={v}")));
							found.value = pairs.join("; ");
							Ok(found)
						},
					);
					sink.emit(Event::CookieFound { request, result });
				});
			}
			Command::CheckNexusKey { request, key } => {
				let sink = context.sink.clone();
				tokio::spawn(async move {
					let result = match crate::net::Client::new() {
						Ok(client) => crate::links::nexus::validate(&client.with_nexus_key(&key))
							.await
							.map_err(|e| e.to_string()),
						Err(e) => Err(e.to_string()),
					};
					sink.emit(Event::NexusUser { request, result });
				});
			}
			Command::LoadInstalled { user_dir } => curseforge::load_installed(&context, user_dir),
			Command::CfWait {
				key,
				user_dir,
				item,
			} => {
				tokio::spawn(browser::wait(context.clone(), key, user_dir, item));
			}
			Command::CfCancelWait { mod_id } => browser::cancel(&context, mod_id),
			Command::CfIdentify {
				request,
				key,
				user_dir,
				only,
			} => {
				tokio::spawn(curseforge::identify(
					context.clone(),
					request,
					key,
					user_dir,
					only,
				));
			}
			Command::CfLink {
				key,
				user_dir,
				id,
				text,
			} => {
				tokio::spawn(curseforge::link(context.clone(), key, user_dir, id, text));
			}
			Command::FetchImage { request, url } => {
				tokio::spawn(curseforge::fetch_image(context.clone(), request, url));
			}
			Command::FindConflicts { request, mods_dir } => {
				let sink = context.sink.clone();
				tokio::task::spawn_blocking(move || {
					let result = crate::mods::scan(&mods_dir)
						.map(|list| Arc::new(crate::conflicts::find(&mods_dir, &list)))
						.map_err(|e| {
							t!("err.io", path = mods_dir.display(), source = e).into_owned()
						});
					sink.emit(Event::Conflicts { request, result });
				});
			}
			Command::Library { user_dir, action } => {
				let sink = context.sink.clone();
				let paths = context.paths.clone();
				tokio::task::spawn_blocking(move || {
					let outcome = crate::library::run(&paths, &user_dir, action);
					sink.emit(Event::Library {
						user_dir,
						snapshot: outcome.snapshot.map(Arc::new),
						blocked: outcome.blocked,
					});
					if outcome.changed || !outcome.errors.is_empty() {
						sink.emit(Event::FilesChanged {
							errors: outcome.errors,
						});
					}
				});
			}
			Command::Game { user_dir, action } => {
				let sink = context.sink.clone();
				tokio::task::spawn_blocking(move || {
					let (state, error) = crate::maintenance::run(&user_dir, action);
					sink.emit(Event::GameState {
						user_dir,
						state: Arc::new(state),
						error,
					});
				});
			}
			Command::Profile { user_dir, action } => {
				let sink = context.sink.clone();
				let paths = context.paths.clone();
				tokio::task::spawn_blocking(move || {
					let renames = matches!(
						action,
						crate::profiles::Action::Switch(_) | crate::profiles::Action::Delete(_)
					);
					let result = crate::profiles::run(&paths, &user_dir, action);
					let (result, errors) = match result {
						Ok((game, errors)) => (Ok(Arc::new(game)), errors),
						Err(e) => (Err(e.to_string()), Vec::new()),
					};
					sink.emit(Event::Profiles { user_dir, result });
					if renames {
						sink.emit(Event::FilesChanged { errors });
					}
				});
			}
			Command::Cancel(id) => context.tasks.cancel(id),
			Command::CheckUpdate => {
				tokio::spawn(update::check(context.clone()));
			}
			Command::InstallUpdate(release) => {
				tokio::spawn(update::install(context.clone(), release));
			}
		}
	}
	context.tasks.cancel_all();
	tracing::info!("engine stopped");
}

/// Sources go one at a time, so two archives never write the same file at once.
async fn install(context: Context, mods_dir: PathBuf, sources: Vec<PathBuf>) {
	for source in sources {
		// A file the browser fetched for an awaited mod keeps its CurseForge link.
		if !context.waiting.is_empty() {
			let file = source.clone();
			let sha1 = tokio::task::spawn_blocking(move || browser::sha1_file(&file)).await;
			if let Ok(Ok(sha1)) = sha1
				&& let Some(expected) = context.waiting.take(&sha1)
			{
				browser::emit_list(&context);
				curseforge::install_file(context.clone(), expected, source).await;
				continue;
			}
		}
		let name = source
			.file_name()
			.map(|n| n.to_string_lossy().into_owned())
			.unwrap_or_default();
		let task = Arc::new(context.tasks.start(
			TaskKind::Install,
			t!("task.install", name = name).into_owned(),
		));
		let work_dir = match context.scratch_dir(&format!("install-{}", task.id())) {
			Ok(dir) => dir,
			Err(e) => {
				task.fail(e);
				continue;
			}
		};
		let mods_dir = mods_dir.clone();
		let job = {
			let task = task.clone();
			let work_dir = work_dir.clone();
			tokio::task::spawn_blocking(move || {
				let mut log = |line: String| task.line(line);
				crate::library::install_any(
					&mods_dir,
					&source,
					&work_dir,
					&mut log,
					&|| task.is_cancelled(),
					None,
				)
			})
		};
		let result = job.await;
		let _ = std::fs::remove_dir_all(&work_dir);
		match result {
			Ok(Ok(report)) => {
				task.line(t!(
					"task.installed",
					added = report.installed.len(),
					updated = report.replaced.len(),
					same = report.unchanged,
					skipped = report.skipped
				));
				task.finish(TaskState::Succeeded);
			}
			Ok(Err(_)) if task.is_cancelled() => task.finish(TaskState::Cancelled),
			Ok(Err(e)) => task.fail(e),
			Err(e) => task.fail(e),
		}
	}
	context
		.sink
		.emit(Event::FilesChanged { errors: Vec::new() });
}

async fn save_settings(context: &mut Context, settings: Settings) {
	let paths = context.paths.clone();
	let to_save = settings.clone();
	let saved = tokio::task::spawn_blocking(move || to_save.save(&paths)).await;
	match saved {
		Ok(Ok(())) => {
			context.settings = Arc::new(settings.clone());
			context.sink.emit(Event::SettingsSaved(settings));
		}
		Ok(Err(e)) => context.sink.emit(Event::SettingsSaveFailed(e.to_string())),
		Err(e) => context.sink.emit(Event::SettingsSaveFailed(e.to_string())),
	}
}

#[cfg(test)]
mod tests {
	use std::time::{Duration, Instant};

	use super::*;

	fn wait_for(engine: &Engine, matches: impl Fn(&Event) -> bool) -> Event {
		let deadline = Instant::now() + Duration::from_secs(5);
		while Instant::now() < deadline {
			if let Some(event) = engine.poll_events().find(|e| matches(e)) {
				return event;
			}
			std::thread::sleep(Duration::from_millis(10));
		}
		panic!("no matching event in time");
	}

	#[test]
	fn saves_settings() {
		let root = tempfile::tempdir().unwrap();
		let paths = AppPaths::under(root.path());
		paths.ensure_exist().unwrap();
		let engine = Engine::start(paths.clone(), Settings::default(), Arc::new(|| {})).unwrap();
		let settings = Settings {
			skip_update_check: true,
			..Settings::default()
		};
		engine.send(Command::SaveSettings(settings.clone()));
		let event = wait_for(&engine, |e| matches!(e, Event::SettingsSaved(_)));
		assert!(matches!(event, Event::SettingsSaved(s) if s == settings));
		assert_eq!(Settings::load(&paths).unwrap(), settings);
	}

	#[test]
	fn scans_mods() {
		let root = tempfile::tempdir().unwrap();
		let paths = AppPaths::under(root.path());
		paths.ensure_exist().unwrap();
		let mods_dir = root.path().join("Mods");
		std::fs::create_dir_all(&mods_dir).unwrap();
		std::fs::write(mods_dir.join("a.package"), b"x").unwrap();
		let engine = Engine::start(paths, Settings::default(), Arc::new(|| {})).unwrap();
		engine.send(Command::ScanMods {
			request: 7,
			mods_dir: mods_dir.clone(),
		});
		let event = wait_for(&engine, |e| matches!(e, Event::ModsScanned { .. }));
		let Event::ModsScanned { request, result } = event else {
			unreachable!()
		};
		assert_eq!(request, 7);
		assert_eq!(result.unwrap().files(), 1);

		engine.send(Command::ScanMods {
			request: 8,
			mods_dir: mods_dir.join("missing"),
		});
		let event = wait_for(&engine, |e| {
			matches!(e, Event::ModsScanned { request: 8, .. })
		});
		assert!(matches!(event, Event::ModsScanned { result: Err(_), .. }));
	}
}
