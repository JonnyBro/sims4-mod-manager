//! The UI sends [`Command`]s; the engine runs them on tokio and answers with [`Event`]s.

mod messages;
mod task;
mod update;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc as std_mpsc;
use std::thread::JoinHandle;

use tokio::sync::mpsc;

use crate::paths::AppPaths;
use crate::settings::Settings;

pub use messages::{Command, Event};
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
	pub fn start(paths: AppPaths, notify: Notifier) -> std::io::Result<Self> {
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
				runtime.block_on(run(paths, cmd_rx, sink));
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
	sink: EventSink,
	tasks: task::Tasks,
	scratch: Arc<Scratch>,
}

impl Context {
	/// A folder under this run's scratch folder.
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

async fn run(paths: AppPaths, mut commands: mpsc::UnboundedReceiver<Command>, sink: EventSink) {
	tracing::info!("engine started");
	let context = Context {
		scratch: Arc::new(Scratch::create(&paths)),
		paths,
		tasks: task::Tasks::new(sink.clone()),
		sink,
	};

	while let Some(command) = commands.recv().await {
		match command {
			Command::SaveSettings(settings) => save_settings(&context, settings).await,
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

async fn save_settings(context: &Context, settings: Settings) {
	let paths = context.paths.clone();
	let to_save = settings.clone();
	let saved = tokio::task::spawn_blocking(move || to_save.save(&paths)).await;
	match saved {
		Ok(Ok(())) => context.sink.emit(Event::SettingsSaved(settings)),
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
		let engine = Engine::start(paths.clone(), Arc::new(|| {})).unwrap();
		let settings = Settings {
			skip_update_check: true,
			..Settings::default()
		};
		engine.send(Command::SaveSettings(settings.clone()));
		let event = wait_for(&engine, |e| matches!(e, Event::SettingsSaved(_)));
		assert!(matches!(event, Event::SettingsSaved(s) if s == settings));
		assert_eq!(Settings::load(&paths).unwrap(), settings);
	}
}
