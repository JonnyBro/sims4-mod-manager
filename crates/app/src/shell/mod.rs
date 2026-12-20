mod tasks;

use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::menu::{DropdownMenu, PopupMenuItem};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::sidebar::{
	Sidebar, SidebarCollapsible, SidebarFooter, SidebarGroup, SidebarHeader, SidebarMenu,
	SidebarMenuItem,
};
use gpui_kit::component::{
	ActiveTheme, Disableable, Icon, IconName, Selectable, Sizable, StyledExt, WindowExt, h_flex,
	v_flex,
};
use gpui_kit::prelude::*;
use gpui_kit::*;
use rust_i18n::t;
use s4mm_core::app_update::Release;
use s4mm_core::engine::{TaskKind, TaskSnapshot, TaskState};
use s4mm_core::game::Source;
use s4mm_core::{AppPaths, Command, Engine, Event, Settings};

use crate::icons::AppIcon;
use crate::model::{EngineEvent, Model, TaskFinished};
use crate::views::{
	conflicts::ConflictsView, curseforge::CurseForgeView, game::GameView, mods::ModsView,
	settings::SettingsView,
};
use jonny_rust_ui::theme::Mono;
use tasks::TasksPanel;

pub const APP_NAME: &str = "The Sims 4 Mod Manager Linux";

/// A batch that ran at least this long gets a system notification.
const NOTIFY_AFTER: Duration = Duration::from_secs(5);
const NOTIFICATION_TAG: &str = "sims4-mod-manager-tasks";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
	Mods,
	CurseForge,
	Conflicts,
	Game,
	Settings,
}

impl Page {
	const MAIN: [Self; 4] = [Self::Mods, Self::CurseForge, Self::Conflicts, Self::Game];

	fn label(self) -> String {
		match self {
			Self::Mods => t!("page.mods"),
			Self::CurseForge => "CurseForge".into(),
			Self::Conflicts => t!("page.conflicts"),
			Self::Game => t!("page.game"),
			Self::Settings => t!("page.settings"),
		}
		.into_owned()
	}

	fn icon(self) -> AppIcon {
		match self {
			Self::Mods => AppIcon::Mods,
			Self::CurseForge => AppIcon::Download,
			Self::Conflicts => AppIcon::Conflicts,
			Self::Game => AppIcon::Game,
			Self::Settings => AppIcon::Settings,
		}
	}

	fn key(self) -> &'static str {
		match self {
			Self::Mods => "mods",
			Self::CurseForge => "curseforge",
			Self::Conflicts => "conflicts",
			Self::Game => "game",
			Self::Settings => "settings",
		}
	}

	fn from_key(key: &str) -> Option<Self> {
		Self::MAIN
			.into_iter()
			.chain([Self::Settings])
			.find(|page| page.key() == key)
	}
}

enum Update {
	None,
	Available(Release),
	Installing(Release),
	/// The new binary is in place; it runs from the next start.
	Installed,
}

pub struct Shell {
	model: Entity<Model>,
	page: Page,
	mods: Entity<ModsView>,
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
				let bounds = crate::ui_state::SavedBounds::from_window(window.window_bounds());
				let _ = model.update(cx, |model, _| {
					model.ui.window = Some(bounds);
					model.save_ui();
				});
				true
			}
		});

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
			cx.observe_window_appearance(window, |this, window, cx| {
				let settings = this.model.read(cx).settings.clone();
				crate::apply_theme(&settings, window, cx);
			}),
		];

		let page = Page::from_key(&model.read(cx).ui.page).unwrap_or(Page::Mods);
		let mut shell = Self {
			mods: cx.new(|cx| ModsView::new(model.clone(), window, cx)),
			curseforge: cx.new(|cx| CurseForgeView::new(model.clone(), window, cx)),
			conflicts: cx.new(|cx| ConflictsView::new(model.clone(), cx)),
			game: cx.new(|cx| GameView::new(model.clone(), cx)),
			settings: cx.new(|cx| SettingsView::new(model.clone(), window, cx)),
			tasks: cx.new(|cx| TasksPanel::new(model.clone(), cx)),
			model,
			page,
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
		let bounds = crate::ui_state::SavedBounds::from_window(window.window_bounds());
		self.model.update(cx, |model, _| {
			model.ui.window = Some(bounds);
			model.save_ui();
		});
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

	fn update_button(&self, cx: &mut Context<Self>) -> Option<Button> {
		let button = Button::new("app-update").small().w_full().justify_start();
		Some(match &self.update {
			Update::None => return None,
			Update::Available(release)
				if release.installable() && s4mm_core::app_update::can_replace_self() =>
			{
				button
					.primary()
					.icon(Icon::from(AppIcon::Download))
					.label(t!("update.available", version = release.version).into_owned())
					.on_click(cx.listener(|this, _, _, cx| this.install_update(cx)))
			}
			// Installed by a package manager, or nothing to update from.
			Update::Available(release) => {
				let url = release.url.clone();
				button
					.ghost()
					.icon(Icon::new(IconName::ExternalLink))
					.label(t!("update.open_page", version = release.version).into_owned())
					.on_click(move |_, _, cx| cx.open_url(&url))
			}
			Update::Installing(_) => button
				.ghost()
				.loading(true)
				.disabled(true)
				.label(t!("update.installing").into_owned()),
			Update::Installed => button
				.primary()
				.icon(Icon::new(IconName::RefreshCw))
				.label(t!("update.restart").into_owned())
				.on_click(cx.listener(|this, _, window, cx| this.restart(window, cx))),
		})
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
			self.set_page(Page::Mods, cx);
		}
		if paths.is_empty() {
			return;
		}
		let (usable, unusable): (Vec<_>, Vec<_>) = paths
			.into_iter()
			.map(|p| std::path::absolute(&p).unwrap_or(p))
			.partition(|p| s4mm_core::install::can_install(p));
		for path in unusable {
			let text = t!("install.cannot", name = crate::widgets::file_name(&path));
			window.push_notification(Notification::warning(text.into_owned()), cx);
		}
		if usable.is_empty() {
			return;
		}
		let has_game = self.model.update(cx, |m, _| m.install(usable));
		if has_game {
			self.set_page(Page::Mods, cx);
		} else {
			window.push_notification(Notification::error(t!("mods.no_game").into_owned()), cx);
		}
	}

	fn set_page(&mut self, page: Page, cx: &mut Context<Self>) {
		// The game may have run since the page was last shown.
		if page == Page::Game && self.page != Page::Game {
			self.model.update(cx, |m, _| {
				m.game_action(s4mm_core::maintenance::Action::Read)
			});
		}
		self.page = page;
		self.model.update(cx, |model, _| {
			model.ui.page = page.key().into();
			model.save_ui();
		});
		cx.notify();
	}

	fn nav_item(&self, page: Page, cx: &mut Context<Self>) -> SidebarMenuItem {
		SidebarMenuItem::new(page.label())
			.icon(Icon::from(page.icon()))
			.active(self.page == page)
			.on_click(cx.listener(move |this, _, _, cx| this.set_page(page, cx)))
	}

	/// The game every page works with, and a menu to switch it when there is more than one.
	fn game_switcher(&self, cx: &mut Context<Self>) -> AnyElement {
		let model = self.model.read(cx);
		let theme = cx.theme();
		let subtitle = match &model.game {
			Some(game) => source_label(game),
			None if !model.games_loaded => t!("game.loading").into_owned(),
			None => t!("game.not_found").into_owned(),
		};
		let games = model.games.found.clone();
		let several = games.len() > 1;
		let current = model.game.as_ref().map(|g| g.user_dir.clone());
		let model = self.model.downgrade();
		let header = SidebarHeader::new().w_full().child(
			h_flex()
				.w_full()
				.gap_2()
				.child(
					Icon::from(AppIcon::Mods)
						.text_color(theme.primary)
						.flex_shrink_0(),
				)
				.child(
					v_flex()
						.flex_1()
						.min_w_0()
						.child(div().truncate().font_semibold().child("The Sims 4"))
						.child(
							div()
								.text_xs()
								.text_color(theme.muted_foreground)
								.truncate()
								.child(subtitle),
						),
				)
				.when(several, |this| {
					this.child(
						Icon::new(IconName::ChevronsUpDown)
							.small()
							.text_color(theme.muted_foreground),
					)
				}),
		);
		if !several {
			return header.into_any_element();
		}
		header
			.dropdown_menu(move |mut menu, _, _| {
				for game in &games {
					let model = model.clone();
					let chosen = game.clone();
					menu = menu.item(
						PopupMenuItem::new(format!("{}, {}", source_label(game), location(game)))
							.checked(current.as_ref() == Some(&game.user_dir))
							.on_click(move |_, _, cx| {
								let chosen = chosen.clone();
								let _ = model.update(cx, |m, cx| m.set_game(Some(chosen), cx));
							}),
					);
				}
				menu
			})
			.into_any_element()
	}

	fn sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
		let version = s4mm_core::VERSION;
		let muted = cx.theme().muted_foreground;
		Sidebar::new("sidebar")
			.collapsible(SidebarCollapsible::None)
			.w(px(230.))
			.header(self.game_switcher(cx))
			.child(
				SidebarGroup::new(t!("nav.main")).child(
					SidebarMenu::new().children(
						Page::MAIN
							.into_iter()
							.map(|page| self.nav_item(page, cx))
							.collect::<Vec<_>>(),
					),
				),
			)
			.footer(
				SidebarFooter::new().p_0().child(
					v_flex()
						.w_full()
						.gap_1()
						.children(self.update_button(cx))
						.child(
							Button::new("nav-settings")
								.icon(Icon::from(Page::Settings.icon()))
								.label(Page::Settings.label())
								.ghost()
								.w_full()
								.justify_start()
								.selected(self.page == Page::Settings)
								.on_click(
									cx.listener(|this, _, _, cx| this.set_page(Page::Settings, cx)),
								),
						)
						.child(
							div()
								.px_3()
								.text_xs()
								.mono(cx)
								.text_color(muted)
								.child(format!("v{version}")),
						),
				),
			)
	}
}

/// The library or prefix the game was found in; the user folder deep inside it is the same everywhere.
pub fn location(game: &s4mm_core::Game) -> String {
	let path = match &game.source {
		Source::Steam { library } => library.display().to_string(),
		Source::Wine { prefix } => prefix.display().to_string(),
		Source::Custom => game.user_dir.display().to_string(),
	};
	crate::widgets::shorten_middle(&path, 60)
}

/// The Mods folder with the long part inside a library or prefix left out.
pub fn short_mods_dir(game: &s4mm_core::Game) -> String {
	let root = match &game.source {
		Source::Steam { library } => library,
		Source::Wine { prefix } => prefix,
		Source::Custom => return game.mods_dir().display().to_string(),
	};
	let folder = game
		.user_dir
		.file_name()
		.map(|n| n.to_string_lossy().into_owned())
		.unwrap_or_default();
	format!("{}/.../{folder}/Mods", root.display())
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
	fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
		let content = match self.page {
			Page::Mods => self.mods.clone().into_any_element(),
			Page::CurseForge => self.curseforge.clone().into_any_element(),
			Page::Conflicts => self.conflicts.clone().into_any_element(),
			Page::Game => self.game.clone().into_any_element(),
			Page::Settings => self.settings.clone().into_any_element(),
		};
		let drop_tint = cx.theme().primary.opacity(0.08);
		let drop_border = cx.theme().primary;
		v_flex()
			.id("shell")
			.size_full()
			.bg(cx.theme().background)
			.text_color(cx.theme().foreground)
			.drag_over::<ExternalPaths>(move |style, _, _, _| {
				style.bg(drop_tint).border_2().border_color(drop_border)
			})
			.on_drop(cx.listener(|this, paths: &ExternalPaths, window, cx| {
				this.install(paths.paths().to_vec(), window, cx);
			}))
			.child(
				h_flex()
					.flex_1()
					.min_h_0()
					.child(self.sidebar(cx))
					.child(div().flex_1().min_w_0().h_full().child(content)),
			)
			.child(self.tasks.clone())
	}
}
