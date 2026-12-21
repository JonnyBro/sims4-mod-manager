//! The window: the top bar, the mod list with the tabs beside it, tasks and the status bar.

mod dialogs;
mod menu_bar;
mod panes;
mod status_bar;
mod tasks;
mod top_bar;

use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::component::input::InputState;
use gpui_kit::component::menu::AppMenuBar;
use gpui_kit::component::notification::Notification;
use gpui_kit::component::resizable::ResizableState;
use gpui_kit::component::{ActiveTheme, WindowExt, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use jonny_rust_ui::shell::drop_highlight;
use jonny_rust_ui::theme;
use rust_i18n::t;
use s4mm_core::app_update::Release;
use s4mm_core::engine::{TaskKind, TaskSnapshot, TaskState};
use s4mm_core::game::Source;
use s4mm_core::{AppPaths, Command, Engine, Event, Settings};

use crate::model::{EngineEvent, Model, TaskFinished};
use crate::views::{
	conflicts::ConflictsView, curseforge::CurseForgeView, folder::FolderView, game::GameView,
	library::LibraryPanel, mod_details::ModDetails, settings::SettingsView,
};
use crate::widgets;
pub use menu_bar::MenuAction;
use menu_bar::MenuState;
use tasks::TasksPanel;

pub const APP_NAME: &str = "The Sims 4 Mod Manager Linux";

/// A batch that ran at least this long gets a system notification.
const NOTIFY_AFTER: Duration = Duration::from_secs(5);
const NOTIFICATION_TAG: &str = "sims4-mod-manager-tasks";

enum Update {
	None,
	Available(Release),
	Installing(Release),
	/// The new binary is in place; it runs from the next start.
	Installed,
}

pub struct Shell {
	model: Entity<Model>,
	menu_bar: Entity<AppMenuBar>,
	menu_state: MenuState,
	panes: Entity<ResizableState>,
	/// The settings take the place of the panes.
	settings_open: bool,
	/// The width the side tabs have, measured while drawing.
	tabs_room: Pixels,
	profile_name: Entity<InputState>,
	link_input: Entity<InputState>,
	library: Entity<LibraryPanel>,
	details: Entity<ModDetails>,
	folder: Entity<FolderView>,
	curseforge: Entity<CurseForgeView>,
	conflicts: Entity<ConflictsView>,
	game: Entity<GameView>,
	settings: Entity<SettingsView>,
	tasks: Entity<TasksPanel>,
	/// Tasks that finished while the window was in the background.
	unseen: Vec<TaskSnapshot>,
	unseen_long: bool,
	update: Update,
	/// Files from the command line, installed once the game is found.
	pending_install: Vec<PathBuf>,
	_tasks: Vec<Task<()>>,
	_subscriptions: Vec<Subscription>,
}

impl Shell {
	pub fn new(
		paths: AppPaths,
		settings: Settings,
		requests: smol::channel::Receiver<Vec<PathBuf>>,
		files: Vec<PathBuf>,
		window: &mut Window,
		cx: &mut Context<Self>,
	) -> Self {
		// The engine calls this from its own threads; it only wakes the task below.
		let (wake_tx, wake_rx) = smol::channel::unbounded::<()>();
		let engine = Engine::start(
			paths.clone(),
			settings.clone(),
			Arc::new(move || {
				let _ = wake_tx.try_send(());
			}),
		)
		.expect("start engine");
		engine.send(Command::RefreshGames);
		let model = cx.new(|_| Model::new(Rc::new(engine), paths, settings));

		let pump = {
			let model = model.downgrade();
			cx.spawn_in(window, async move |_, cx| {
				while wake_rx.recv().await.is_ok() {
					while wake_rx.try_recv().is_ok() {}
					let alive = model.update(cx, |model, cx| {
						let events: Vec<Event> = model.engine.poll_events().collect();
						for event in events {
							model.handle(event, cx);
						}
					});
					if alive.is_err() {
						break;
					}
				}
			})
		};

		let forwarded = cx.spawn_in(window, async move |this, cx| {
			while let Ok(files) = requests.recv().await {
				let alive = this.update_in(cx, |this, window, cx| {
					window.activate_window();
					this.install(files, window, cx);
				});
				if alive.is_err() {
					break;
				}
			}
		});

		window.on_window_should_close(cx, {
			let model = model.downgrade();
			move |window, cx| {
				let _ = model.update(cx, |model, cx| save_window(model, window, cx));
				true
			}
		});

		let library = cx.new(|cx| LibraryPanel::new(model.clone(), window, cx));
		let subscriptions = vec![
			cx.subscribe_in(
				&model,
				window,
				|this, _, event: &EngineEvent, window, cx| {
					this.on_engine_event(&event.0, window, cx);
				},
			),
			cx.subscribe_in(
				&model,
				window,
				|this, model, event: &TaskFinished, window, cx| {
					if event.snapshot.kind == TaskKind::Update
						&& event.snapshot.state != TaskState::Succeeded
						&& let Update::Installing(release) =
							std::mem::replace(&mut this.update, Update::None)
					{
						this.update = Update::Available(release);
					}
					this.on_task_finished(event, model.read(cx).running(), window, cx);
				},
			),
			cx.observe_window_activation(window, |this, window, cx| {
				if window.is_window_active() {
					this.unseen.clear();
					this.unseen_long = false;
					cx.dismiss_system_notification(NOTIFICATION_TAG);
				}
			}),
			cx.observe(&model, |_, _, cx| cx.notify()),
			cx.observe(&library, |_, _, cx| cx.notify()),
			cx.observe_window_appearance(window, |this, window, cx| {
				let settings = this.model.read(cx).settings.clone();
				crate::apply_theme(&settings, window, cx);
			}),
		];

		menu_bar::init(window, cx);
		let mut shell = Self {
			menu_bar: AppMenuBar::new(cx),
			menu_state: MenuState::default(),
			panes: cx.new(|_| ResizableState::default()),
			settings_open: false,
			tabs_room: Pixels::MAX,
			profile_name: widgets::new_input(
				"",
				t!("profile.name_placeholder").into_owned(),
				window,
				cx,
			),
			link_input: widgets::new_input(
				"",
				t!("mods.link_placeholder").into_owned(),
				window,
				cx,
			),
			library,
			details: cx.new(|cx| ModDetails::new(model.clone(), cx)),
			folder: cx.new(|cx| FolderView::new(model.clone(), window, cx)),
			curseforge: cx.new(|cx| CurseForgeView::new(model.clone(), window, cx)),
			conflicts: cx.new(|cx| ConflictsView::new(model.clone(), cx)),
			game: cx.new(|cx| GameView::new(model.clone(), cx)),
			settings: cx.new(|cx| SettingsView::new(model.clone(), window, cx)),
			tasks: cx.new(|cx| TasksPanel::new(model.clone(), cx)),
			model,
			unseen: Vec::new(),
			unseen_long: false,
			update: Update::None,
			pending_install: Vec::new(),
			_tasks: vec![pump, forwarded],
			_subscriptions: subscriptions,
		};
		// The game is not found yet, so these wait until it is.
		shell.pending_install = files;
		if !shell.model.read(cx).settings.skip_update_check {
			shell.model.read(cx).send(Command::CheckUpdate);
		}
		shell
	}

	fn on_engine_event(&mut self, event: &Event, window: &mut Window, cx: &mut Context<Self>) {
		match event {
			Event::SettingsSaved(settings) => {
				rust_i18n::set_locale(settings.language.locale());
				crate::apply_theme(settings, window, cx);
				window.refresh();
			}
			Event::SettingsSaveFailed(error) => {
				window.push_notification(Notification::error(error.clone()), cx);
			}
			Event::GamesLoaded(_) => {
				let files = std::mem::take(&mut self.pending_install);
				self.install(files, window, cx);
			}
			Event::Library { blocked, .. } if !blocked.is_empty() => {
				let text = t!(
					"lib.blocked_files",
					n = blocked.len(),
					first = blocked[0].display()
				);
				window.push_notification(Notification::warning(text.into_owned()), cx);
			}
			Event::GameState {
				error: Some(error), ..
			} => {
				window.push_notification(Notification::error(error.clone()), cx);
			}
			Event::Profiles {
				result: Err(error), ..
			} => {
				window.push_notification(Notification::error(error.clone()), cx);
			}
			Event::FilesChanged { errors } => {
				for error in errors {
					window.push_notification(Notification::error(error.clone()), cx);
				}
			}
			Event::LinkChoices {
				user_dir,
				url,
				title,
				choices,
			} => crate::views::link_choice::open(
				self.model.clone(),
				user_dir.clone(),
				url.clone(),
				title.clone(),
				choices.clone(),
				window,
				cx,
			),
			Event::UpdateAvailable(release) => {
				if matches!(self.update, Update::None) {
					self.update = Update::Available(release.clone());
					cx.notify();
				}
			}
			Event::UpdateInstalled => {
				self.update = Update::Installed;
				cx.notify();
			}
			_ => {}
		}
	}

	/// One notification for what finished while the window was in the background.
	fn on_task_finished(
		&mut self,
		event: &TaskFinished,
		running: usize,
		window: &mut Window,
		cx: &mut Context<Self>,
	) {
		if window.is_window_active() || event.snapshot.state == TaskState::Cancelled {
			return;
		}
		self.unseen.push(event.snapshot.clone());
		self.unseen_long |= event.took >= NOTIFY_AFTER;
		if running > 0 || !self.unseen_long {
			return;
		}
		let failed = self
			.unseen
			.iter()
			.filter(|t| t.state == TaskState::Failed)
			.count();
		let (title, body) = match self.unseen.as_slice() {
			[task] => (
				task.title.clone(),
				if failed > 0 {
					t!("notify.failed")
				} else {
					t!("notify.done")
				}
				.into_owned(),
			),
			tasks => (
				t!("notify.all_finished").into_owned(),
				t!(
					"notify.counts",
					done = tasks.len() - failed,
					failed = failed
				)
				.into_owned(),
			),
		};
		cx.show_system_notification(SystemNotification {
			tag: NOTIFICATION_TAG.into(),
			title: title.into(),
			body: body.into(),
			actions: Vec::new(),
		});
		self.unseen.clear();
		self.unseen_long = false;
	}

	fn install_update(&mut self, cx: &mut Context<Self>) {
		if let Update::Available(release) = std::mem::replace(&mut self.update, Update::None) {
			self.model
				.read(cx)
				.send(Command::InstallUpdate(release.clone()));
			self.update = Update::Installing(release);
			cx.notify();
		}
	}

	/// The new process must not find this one's socket and hand its start back.
	fn restart(&mut self, window: &mut Window, cx: &mut Context<Self>) {
		self.model
			.update(cx, |model, cx| save_window(model, window, cx));
		crate::single_instance::release();
		let started = s4mm_core::app_update::current_exe()
			.and_then(|exe| std::process::Command::new(exe).spawn());
		match started {
			Ok(_) => cx.quit(),
			Err(e) => {
				let text = t!("update.restart_failed", error = e);
				window.push_notification(Notification::error(text.into_owned()), cx);
			}
		}
	}

	/// Installs what it can and says what it can't; nothing to do for an empty list.
	pub fn install(&mut self, paths: Vec<PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
		if paths.is_empty() {
			return;
		}
		let (links, paths): (Vec<_>, Vec<_>) = paths.into_iter().partition(|p| crate::is_link(p));
		for link in links {
			let url = link.to_string_lossy().into_owned();
			self.model.update(cx, |m, _| m.install_link(url, None));
			self.show_settings(false, cx);
		}
		if paths.is_empty() {
			return;
		}
		let (usable, unusable): (Vec<_>, Vec<_>) = paths
			.into_iter()
			.map(|p| std::path::absolute(&p).unwrap_or(p))
			.partition(|p| s4mm_core::install::can_install(p));
		for path in unusable {
			let text = t!("install.cannot", name = widgets::file_name(&path));
			window.push_notification(Notification::warning(text.into_owned()), cx);
		}
		if usable.is_empty() {
			return;
		}
		let has_game = self.model.update(cx, |m, _| m.install(usable));
		if has_game {
			self.show_settings(false, cx);
		} else {
			window.push_notification(Notification::error(t!("mods.no_game").into_owned()), cx);
		}
	}
}

fn save_window(model: &mut Model, window: &Window, cx: &App) {
	let bounds = crate::ui_state::SavedBounds::from_window(window.window_bounds());
	model.ui.window = Some(bounds);
	model.ui.scale = theme::scale(cx);
	model.save_ui();
}

/// The library or prefix the game was found in; the user folder deep inside it is the same everywhere.
pub fn location(game: &s4mm_core::Game) -> String {
	let path = match &game.source {
		Source::Steam { library } => library.display().to_string(),
		Source::Wine { prefix } => prefix.display().to_string(),
		Source::Custom => game.user_dir.display().to_string(),
	};
	widgets::shorten_middle(&path, 60)
}

/// Where the game was found and its version.
pub fn source_label(game: &s4mm_core::Game) -> String {
	let source = match &game.source {
		Source::Steam { .. } => "Steam".to_owned(),
		Source::Wine { .. } => "Wine".to_owned(),
		Source::Custom => t!("game.custom").into_owned(),
	};
	match &game.version {
		Some(version) => format!("{source} {version}"),
		None => source,
	}
}

impl Render for Shell {
	fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
		self.sync_menus(cx);
		let compact = top_bar::compact(window, cx);
		let top = self.top_bar(compact, cx);
		let content = self.content(window, cx);
		let status = self.status_bar(compact, cx).into_any_element();
		v_flex()
			.id("shell")
			.relative()
			.size_full()
			.bg(cx.theme().sidebar)
			.text_color(cx.theme().foreground)
			.on_drop(cx.listener(|this, paths: &ExternalPaths, window, cx| {
				this.install(paths.paths().to_vec(), window, cx);
			}))
			.child(top)
			.child(content)
			.when(self.model.read(cx).ui.tasks_open, |this| {
				this.child(self.tasks.clone())
			})
			.child(status)
			.child(drop_highlight(cx))
	}
}
