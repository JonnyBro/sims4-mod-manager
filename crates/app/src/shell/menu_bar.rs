//! The menus and their shortcuts. Every command goes through `MenuAction`, so a menu, a
//! shortcut and a button do the same.

use gpui_kit::base::GlobalState;
use gpui_kit::component::WindowExt;
use gpui_kit::prelude::*;
use gpui_kit::*;
use rust_i18n::t;
use s4mm_core::maintenance::Action as GameAction;
use s4mm_core::mods::ResourceCfg;
use s4mm_core::profiles::Action as ProfileAction;

use super::Shell;
use crate::model::{Model, Mods};
use crate::ui_state::SideTab;
use crate::views::game::confirm_clear;
use crate::views::library::Quick;
use crate::widgets;

#[derive(Debug, Clone, PartialEq, Action)]
#[action(namespace = s4mm, no_json)]
pub enum MenuAction {
	Install,
	InstallLink,
	OpenMods,
	OpenLibrary,
	Settings,
	Accounts,
	Quit,
	CheckUpdates,
	UpdateAll,
	NewSeparator,
	SortAll,
	Identify,
	ImportLibrary,
	UndoLibrary,
	SwitchProfile(String),
	NewProfile,
	RenameProfile,
	DeleteProfile,
	/// Turns every script file on or off.
	Scripts(bool),
	ClearCache,
	RestoreCfg,
	ChangeGame,
	ToggleSide,
	ToggleTasks,
	CollapseGroups(bool),
	OnlyProblems,
	OnlyUpdates,
	OpenLogs,
}

/// What the menus show. They are built again only when this changes: that closes an open one.
#[derive(Default, PartialEq)]
pub(super) struct MenuState {
	locale: String,
	game: bool,
	library: bool,
	importable: bool,
	has_sources: bool,
	separators: bool,
	curseforge: bool,
	checking: bool,
	updates: usize,
	profiles: Vec<String>,
	active: String,
	scripts_on: usize,
	scripts_off: usize,
	cache: bool,
	cfg: bool,
	side: bool,
	tasks: bool,
	only_problems: bool,
	only_updates: bool,
}

/// Mods lie in the folder as plain files and can be moved to a library.
pub(super) fn importable(model: &Model) -> bool {
	model.library_loaded
		&& model.library.is_none()
		&& matches!(&model.mods, Mods::Ready(list) if !list.mods.is_empty())
}

impl MenuState {
	fn read(shell: &Shell, cx: &App) -> Self {
		let model = shell.model.read(cx);
		let library = model.library.as_ref();
		let panel = shell.library.read(cx);
		let (profiles, active) = model.profile_names().unwrap_or_default();
		Self {
			locale: rust_i18n::locale().to_string(),
			game: model.game.is_some(),
			library: library.is_some(),
			importable: importable(model),
			has_sources: library.is_some_and(|l| l.mods.iter().any(|m| m.source.is_some())),
			separators: library.is_some_and(|l| l.mods.iter().any(|m| m.separator)),
			curseforge: s4mm_core::curseforge::key(&model.settings.curseforge_key).is_some(),
			checking: panel.checking(),
			updates: panel.updates(cx),
			profiles,
			active,
			scripts_on: model.scripts(true).len(),
			scripts_off: model.scripts(false).len(),
			cache: model
				.game_state
				.as_ref()
				.is_some_and(|s| !s.caches.is_empty() && !s.running),
			cfg: matches!(&model.mods, Mods::Ready(l) if l.resource_cfg != ResourceCfg::Default),
			side: !model.ui.side_hidden,
			tasks: model.ui.tasks_open,
			only_problems: panel.quick() == Quick::Problems,
			only_updates: panel.quick() == Quick::Updates,
		}
	}

	fn menus(&self) -> Vec<OwnedMenu> {
		use MenuAction as A;
		let item = |name: std::borrow::Cow<'_, str>, action: A, enabled: bool| {
			MenuItem::action(name.into_owned(), action).disabled(!enabled)
		};
		let file = vec![
			item(t!("mods.install"), A::Install, self.game),
			item(t!("menu.install_link"), A::InstallLink, self.game),
			MenuItem::separator(),
			item(t!("mods.open_folder"), A::OpenMods, self.game),
			item(t!("lib.open_storage"), A::OpenLibrary, self.library),
			MenuItem::separator(),
			item(t!("menu.settings"), A::Settings, true),
			item(t!("menu.quit"), A::Quit, true),
		];
		let mut mods = vec![
			item(
				t!("lib.check_updates"),
				A::CheckUpdates,
				self.has_sources && !self.checking,
			),
			item(
				t!("lib.update_all", n = self.updates),
				A::UpdateAll,
				self.updates > 0,
			),
			MenuItem::separator(),
			item(t!("lib.separator_new"), A::NewSeparator, self.library),
			item(t!("lib.sort_all"), A::SortAll, self.library),
			item(
				t!("lib.identify_all"),
				A::Identify,
				self.library && self.curseforge,
			),
			MenuItem::separator(),
		];
		mods.push(if self.library {
			item(t!("lib.undo_menu"), A::UndoLibrary, true)
		} else {
			item(t!("menu.import"), A::ImportLibrary, self.importable)
		});
		let mut profile: Vec<MenuItem> = self
			.profiles
			.iter()
			.map(|name| {
				MenuItem::action(name.clone(), A::SwitchProfile(name.clone()))
					.checked(*name == self.active)
			})
			.collect();
		let has_profiles = !self.profiles.is_empty();
		if has_profiles {
			profile.push(MenuItem::separator());
		}
		profile.extend([
			item(t!("profile.new"), A::NewProfile, has_profiles),
			item(t!("profile.rename"), A::RenameProfile, has_profiles),
			item(
				t!("profile.delete_current"),
				A::DeleteProfile,
				self.profiles.len() > 1,
			),
		]);
		let game = vec![
			item(
				t!("game.scripts_off", n = self.scripts_on),
				A::Scripts(false),
				self.scripts_on > 0,
			),
			item(
				t!("game.scripts_on", n = self.scripts_off),
				A::Scripts(true),
				self.scripts_off > 0,
			),
			MenuItem::separator(),
			item(t!("menu.clear_cache"), A::ClearCache, self.cache),
			item(t!("menu.restore_cfg"), A::RestoreCfg, self.cfg),
			MenuItem::separator(),
			item(t!("menu.change_game"), A::ChangeGame, true),
		];
		let view = vec![
			item(t!("menu.side"), A::ToggleSide, true).checked(self.side),
			item(t!("menu.tasks"), A::ToggleTasks, true).checked(self.tasks),
			MenuItem::separator(),
			item(
				t!("menu.expand_groups"),
				A::CollapseGroups(false),
				self.separators,
			),
			item(
				t!("menu.collapse_groups"),
				A::CollapseGroups(true),
				self.separators,
			),
			MenuItem::separator(),
			item(t!("menu.only_problems"), A::OnlyProblems, self.library)
				.checked(self.only_problems),
			item(t!("menu.only_updates"), A::OnlyUpdates, self.library).checked(self.only_updates),
		];
		let help = vec![item(t!("menu.logs"), A::OpenLogs, true)];
		[
			(t!("menu.file"), file),
			(t!("menu.mods"), mods),
			(t!("menu.profile"), profile),
			(t!("menu.game"), game),
			(t!("menu.view"), view),
			(t!("menu.help"), help),
		]
		.into_iter()
		.map(|(name, items)| Menu::new(name.into_owned()).items(items).owned())
		.collect()
	}
}

/// Shortcuts work with no element focused, so they are handled for the whole app.
pub(super) fn init(window: &Window, cx: &mut Context<Shell>) {
	cx.bind_keys([
		KeyBinding::new("ctrl-o", MenuAction::Install, None),
		KeyBinding::new("ctrl-l", MenuAction::InstallLink, None),
		KeyBinding::new("ctrl-shift-m", MenuAction::OpenMods, None),
		KeyBinding::new("ctrl-shift-l", MenuAction::OpenLibrary, None),
		KeyBinding::new("ctrl-,", MenuAction::Settings, None),
		KeyBinding::new("ctrl-q", MenuAction::Quit, None),
		KeyBinding::new("f5", MenuAction::CheckUpdates, None),
		KeyBinding::new("ctrl-u", MenuAction::UpdateAll, None),
		KeyBinding::new("ctrl-n", MenuAction::NewSeparator, None),
		KeyBinding::new("f9", MenuAction::ToggleSide, None),
		KeyBinding::new("ctrl-j", MenuAction::ToggleTasks, None),
	]);
	let handle = window.window_handle();
	let shell = cx.weak_entity();
	let app: &mut App = cx;
	app.on_action(move |action: &MenuAction, cx| {
		let (action, shell) = (action.clone(), shell.clone());
		// The window is still busy with the key or click that sent this.
		cx.defer(move |cx| {
			let _ = handle.update(cx, |_, window, cx| {
				if window.has_active_dialog(cx) && action != MenuAction::Quit {
					return;
				}
				let _ = shell.update(cx, |shell, cx| shell.run(action, window, cx));
			});
		});
	});
}

impl Shell {
	pub(super) fn sync_menus(&mut self, cx: &mut Context<Self>) {
		let state = MenuState::read(self, cx);
		if state == self.menu_state {
			return;
		}
		let menus = state.menus();
		self.menu_state = state;
		let bar = self.menu_bar.clone();
		cx.defer(move |cx| {
			GlobalState::global_mut(cx).set_app_menus(menus);
			bar.update(cx, |bar, cx| bar.reload(cx));
		});
	}

	/// Shortcuts come here even when their menu item is disabled, so every command checks.
	fn run(&mut self, action: MenuAction, window: &mut Window, cx: &mut Context<Self>) {
		let state = MenuState::read(self, cx);
		match action {
			MenuAction::Install if state.game => {
				widgets::pick_files(window, cx, |this: &mut Self, files, window, cx| {
					this.install(files, window, cx);
				});
			}
			MenuAction::InstallLink if state.game => self.ask_link(window, cx),
			MenuAction::OpenMods => {
				if let Some(game) = &self.model.read(cx).game {
					widgets::open_with_desktop(game.mods_dir());
				}
			}
			MenuAction::OpenLibrary => {
				if let Some(library) = &self.model.read(cx).library {
					widgets::open_with_desktop(&library.root);
				}
			}
			MenuAction::Settings => self.show_settings(!self.settings_open, cx),
			MenuAction::Accounts => {
				self.settings.update(cx, |s, cx| s.show_accounts(cx));
				self.show_settings(true, cx);
			}
			MenuAction::ChangeGame => {
				self.settings.update(cx, |s, cx| s.show_game(cx));
				self.show_settings(true, cx);
			}
			MenuAction::Quit => {
				self.model
					.update(cx, |model, cx| super::save_window(model, window, cx));
				cx.quit();
			}
			MenuAction::CheckUpdates if state.has_sources => {
				self.library.update(cx, |l, cx| l.check_updates(cx));
			}
			MenuAction::UpdateAll => self.library.update(cx, |l, cx| l.update_all(cx)),
			MenuAction::NewSeparator if state.library => {
				self.library
					.update(cx, |l, cx| l.add_separator(None, window, cx));
			}
			MenuAction::SortAll if state.library => {
				self.library
					.update(cx, |l, cx| l.confirm_sort(None, window, cx));
			}
			MenuAction::Identify if state.library => {
				self.library.update(cx, |l, cx| l.identify(None, cx));
			}
			MenuAction::ImportLibrary if state.importable => self.confirm_import(window, cx),
			MenuAction::UndoLibrary if state.library => {
				self.library.update(cx, |l, cx| l.confirm_undo(window, cx));
			}
			MenuAction::SwitchProfile(name) => {
				self.model
					.update(cx, |m, _| m.profile(ProfileAction::Switch(name)));
			}
			MenuAction::NewProfile => self.new_profile(window, cx),
			MenuAction::RenameProfile => self.rename_profile(state.active, window, cx),
			MenuAction::DeleteProfile if state.profiles.len() > 1 => {
				self.delete_profile(state.active, window, cx);
			}
			MenuAction::Scripts(on) => self.model.update(cx, |m, _| {
				let files = m.scripts(!on);
				m.set_enabled(files, on);
			}),
			MenuAction::ClearCache if state.cache => confirm_clear(&self.model, window, cx),
			MenuAction::RestoreCfg if state.cfg => {
				self.model.update(cx, |m, _| m.restore_resource_cfg());
			}
			MenuAction::ToggleSide => self.toggle_side(cx),
			MenuAction::ToggleTasks => self.model.update(cx, |m, cx| {
				m.ui.tasks_open = !m.ui.tasks_open;
				m.save_ui();
				cx.notify();
			}),
			MenuAction::CollapseGroups(collapsed) => {
				self.library
					.update(cx, |l, cx| l.set_groups_collapsed(collapsed, cx));
			}
			MenuAction::OnlyProblems if state.library => {
				self.show_settings(false, cx);
				self.library
					.update(cx, |l, cx| l.toggle_quick(Quick::Problems, cx));
			}
			MenuAction::OnlyUpdates if state.library => {
				self.show_settings(false, cx);
				self.library
					.update(cx, |l, cx| l.toggle_quick(Quick::Updates, cx));
			}
			MenuAction::OpenLogs => {
				widgets::open_with_desktop(self.model.read(cx).paths.logs_dir());
			}
			_ => {}
		}
	}

	pub(super) fn show_settings(&mut self, open: bool, cx: &mut Context<Self>) {
		// The game may have run meanwhile, and the Game tab may be the one behind the settings.
		if !open && self.settings_open && self.model.read(cx).side_tab() == SideTab::Game {
			self.model
				.update(cx, |m, _| m.game_action(GameAction::Read));
		}
		self.settings_open = open;
		cx.notify();
	}

	fn toggle_side(&mut self, cx: &mut Context<Self>) {
		// The old sizes would not fit a window resized meanwhile.
		self.panes = cx.new(|_| Default::default());
		self.model.update(cx, |m, cx| {
			m.ui.side_hidden = !m.ui.side_hidden;
			m.save_ui();
			cx.notify();
		});
	}
}
