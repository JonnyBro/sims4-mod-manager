use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::dialog::DialogFooter;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::menu::{DropdownMenu, PopupMenuItem};
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::table::{DataTable, TableEvent, TableState};
use gpui_kit::component::{
	ActiveTheme, Disableable, Icon, IconName, Sizable, Size, WindowExt, h_flex, v_flex,
};
use gpui_kit::prelude::*;
use gpui_kit::*;
use rust_i18n::t;
use s4mm_core::library::Action as LibraryAction;
use s4mm_core::mods::{ModList, ResourceCfg};
use s4mm_core::profiles::Action;
use s4mm_core::tree::Tree;

use super::columns::new_table;
use super::library::LibraryPanel;
use super::mod_details::ModDetails;
use super::mods_table::{self, ModsTable};
use crate::cli::problem_text;
use crate::model::{Model, Mods};
use crate::widgets::{self, empty_state, hint, page_header};
use jonny_rust_ui::theme::Mono;

pub struct ModsView {
	model: Entity<Model>,
	search: Entity<InputState>,
	/// The name field of the profile dialogs.
	profile_name: Entity<InputState>,
	link_input: Entity<InputState>,
	table: Entity<TableState<ModsTable>>,
	library: Entity<LibraryPanel>,
	details: Entity<ModDetails>,
	/// The list the table shows, to refill it only when a new scan arrives.
	shown: Option<Arc<ModList>>,
	shown_library: Option<Arc<s4mm_core::library::Snapshot>>,
	selected: Option<usize>,
	_subscriptions: Vec<Subscription>,
}

impl ModsView {
	pub fn new(model: Entity<Model>, window: &mut Window, cx: &mut Context<Self>) -> Self {
		let search = widgets::new_input("", t!("mods.search").into_owned(), window, cx);
		let profile_name =
			widgets::new_input("", t!("profile.name_placeholder").into_owned(), window, cx);
		let link_input =
			widgets::new_input("", t!("mods.link_placeholder").into_owned(), window, cx);
		let mut delegate = ModsTable::default();
		delegate.set_model(model.downgrade());
		let (table, widths) = new_table(delegate, &model, window, cx);
		let subscriptions = vec![
			widths,
			cx.observe(&model, |this, _, cx| this.sync(cx)),
			cx.observe(&table, |_, _, cx| cx.notify()),
			cx.subscribe(&table, |this, table, event: &TableEvent, cx| match event {
				TableEvent::SelectRow(row) => {
					this.selected = Some(*row);
					// A file of a library mod picks that mod in the list.
					let owner = table.read(cx).delegate().row_id(*row).and_then(|id| {
						match table.read(cx).delegate().owner(id) {
							mods_table::Owner::Mod(mod_id) => Some(mod_id.clone()),
							mods_table::Owner::Outside => Some(crate::model::OUTSIDE.to_owned()),
							_ => None,
						}
					});
					if owner.is_some() {
						this.model
							.update(cx, |m, cx| m.select_mod(owner, false, cx));
					}
					cx.notify();
				}
				TableEvent::DoubleClickedRow(row) => {
					let Some(node) = table.read(cx).delegate().row(*row) else {
						return;
					};
					if node.is_folder() {
						let id = table.read(cx).delegate().row_id(*row);
						table.update(cx, |table, cx| {
							if let Some(id) = id {
								table.delegate_mut().toggle(id);
							}
							table.refresh(cx);
						});
					} else if let Some(game) = &this.model.read(cx).game {
						let path = game.mods_dir().join(&node.path);
						widgets::show_in_folder(&path);
					}
				}
				_ => {}
			}),
			cx.subscribe(&search, |this, _, event: &InputEvent, cx| {
				if matches!(event, InputEvent::Change) {
					this.apply_filter(cx);
				}
			}),
		];
		let library = cx.new(|cx| LibraryPanel::new(model.clone(), window, cx));
		let details = cx.new(|cx| ModDetails::new(model.clone(), cx));
		let mut view = Self {
			details,
			shown_library: None,
			model,
			search,
			profile_name,
			link_input,
			table,
			library,
			shown: None,
			selected: None,
			_subscriptions: subscriptions,
		};
		view.sync(cx);
		view
	}

	fn sync(&mut self, cx: &mut Context<Self>) {
		let list = match &self.model.read(cx).mods {
			Mods::Ready(list) => Some(list.clone()),
			_ => None,
		};
		let changed = match (&list, &self.shown) {
			(Some(a), Some(b)) => !Arc::ptr_eq(a, b),
			(None, None) => false,
			_ => true,
		};
		let library = self.model.read(cx).library.clone();
		let library_changed = match (&library, &self.shown_library) {
			(Some(a), Some(b)) => !Arc::ptr_eq(a, b),
			(None, None) => false,
			_ => true,
		};
		if library_changed && !changed {
			self.shown_library = library.clone();
			self.table.update(cx, |table, cx| {
				table.delegate_mut().set_library(library.as_deref());
				table.refresh(cx);
			});
		}
		if changed {
			self.shown_library = library.clone();
			self.shown = list.clone();
			self.selected = None;
			let tree = Arc::new(list.as_deref().map(Tree::build).unwrap_or_default());
			let mods_dir = self
				.model
				.read(cx)
				.game
				.as_ref()
				.map(|g| g.mods_dir())
				.unwrap_or_default();
			self.table.update(cx, |table, cx| {
				table.clear_selection(cx);
				table.delegate_mut().set_tree(tree, mods_dir);
				table.delegate_mut().set_library(library.as_deref());
				table.refresh(cx);
			});
		}
		cx.notify();
	}

	fn apply_filter(&mut self, cx: &mut Context<Self>) {
		let filter = widgets::text(&self.search, cx);
		let problems_only = self.model.read(cx).ui.mods.problems_only;
		self.selected = None;
		self.table.update(cx, |table, cx| {
			table.clear_selection(cx);
			table.delegate_mut().set_filter(&filter, problems_only);
			table.refresh(cx);
		});
		cx.notify();
	}

	fn set_problems_only(&mut self, value: bool, cx: &mut Context<Self>) {
		self.model.update(cx, |model, _| {
			model.ui.mods.problems_only = value;
			model.save_ui();
		});
		self.apply_filter(cx);
	}

	fn expand_all(&mut self, open: bool, cx: &mut Context<Self>) {
		self.selected = None;
		self.table.update(cx, |table, cx| {
			table.clear_selection(cx);
			table.delegate_mut().expand_all(open);
			table.refresh(cx);
		});
	}

	/// Asks for a profile name; `action` turns the typed name into what to do.
	fn ask_name(
		&mut self,
		title: String,
		initial: String,
		ok: String,
		action: impl Fn(String) -> Action + 'static,
		window: &mut Window,
		cx: &mut Context<Self>,
	) {
		let input = self.profile_name.clone();
		widgets::set_text(&input, initial, window, cx);
		let model = self.model.clone();
		let action = Rc::new(action);
		let focus = Cell::new(true);
		window.open_dialog(cx, move |dialog, window, cx| {
			if focus.replace(false) {
				input.focus_handle(cx).focus(window, cx);
			}
			let submit = {
				let (input, model, action) = (input.clone(), model.clone(), action.clone());
				move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
					let name = input.read(cx).value().trim().to_owned();
					model.update(cx, |m, _| m.profile(action(name)));
					window.close_dialog(cx);
				}
			};
			dialog
				.title(title.clone())
				.w(px(420.))
				.child(Input::new(&input))
				.footer(
					DialogFooter::new()
						.child(
							Button::new("profile-cancel")
								.label(t!("common.cancel"))
								.outline()
								.on_click(|_, window, cx| window.close_dialog(cx)),
						)
						.child(
							Button::new("profile-ok")
								.label(ok.clone())
								.primary()
								.on_click(submit),
						),
				)
		});
	}

	fn confirm_delete(&mut self, name: String, window: &mut Window, cx: &mut Context<Self>) {
		let model = self.model.clone();
		window.open_dialog(cx, move |dialog, _, _| {
			let (model, name) = (model.clone(), name.clone());
			dialog
				.title(t!("profile.delete_title").into_owned())
				.w(px(420.))
				.child(t!("profile.delete_text", name = name).into_owned())
				.footer(
					DialogFooter::new()
						.child(
							Button::new("profile-cancel")
								.label(t!("common.cancel"))
								.outline()
								.on_click(|_, window, cx| window.close_dialog(cx)),
						)
						.child(
							Button::new("profile-delete")
								.label(t!("profile.delete"))
								.danger()
								.on_click(move |_, window, cx| {
									let name = name.clone();
									model.update(cx, |m, _| m.profile(Action::Delete(name)));
									window.close_dialog(cx);
								}),
						),
				)
		});
	}

	fn profile_button(&self, cx: &mut Context<Self>) -> AnyElement {
		let model = self.model.read(cx);
		// The library keeps its own profiles; without one the rename-based ones apply.
		let (names, active): (Vec<String>, String) = match (&model.library, &model.profiles) {
			(Some(library), _) => (library.profiles.clone(), library.active_profile.clone()),
			(None, Some(profiles)) => (
				profiles.profiles.keys().cloned().collect(),
				profiles.active.clone(),
			),
			(None, None) => return div().into_any_element(),
		};
		let view = cx.entity().downgrade();
		let model = self.model.downgrade();
		Button::new("profiles")
			.icon(Icon::new(gpui_kit::assets::IconName::Layers))
			.label(t!("profile.current", name = active).into_owned())
			.small()
			.outline()
			.dropdown_caret(true)
			.dropdown_menu(move |mut menu, _, _| {
				for name in &names {
					let model = model.clone();
					let chosen = name.clone();
					menu = menu.item(
						PopupMenuItem::new(name.clone())
							.checked(*name == active)
							.on_click(move |_, _, cx| {
								let chosen = chosen.clone();
								let _ = model.update(cx, |m, _| m.profile(Action::Switch(chosen)));
							}),
					);
				}
				let active = active.clone();
				let (create, rename, delete) = (view.clone(), view.clone(), view.clone());
				let rename_from = active.clone();
				menu.separator()
					.item(
						PopupMenuItem::new(t!("profile.new"))
							.icon(Icon::new(IconName::Plus))
							.on_click(move |_, window, cx| {
								let _ = create.update(cx, |this, cx| {
									this.ask_name(
										t!("profile.new_title").into_owned(),
										String::new(),
										t!("profile.create").into_owned(),
										Action::Create,
										window,
										cx,
									);
								});
							}),
					)
					.item(PopupMenuItem::new(t!("profile.rename")).on_click(
						move |_, window, cx| {
							let from = rename_from.clone();
							let _ = rename.update(cx, |this, cx| {
								this.ask_name(
									t!("profile.rename_title").into_owned(),
									from.clone(),
									t!("profile.save").into_owned(),
									move |to| Action::Rename {
										from: from.clone(),
										to,
									},
									window,
									cx,
								);
							});
						},
					))
					.item(
						PopupMenuItem::new(t!("profile.delete_current"))
							.icon(Icon::new(gpui_kit::assets::IconName::Trash))
							.disabled(names.len() < 2)
							.on_click(move |_, window, cx| {
								let name = active.clone();
								let _ = delete
									.update(cx, |this, cx| this.confirm_delete(name, window, cx));
							}),
					)
			})
			.into_any_element()
	}

	fn toolbar(&self, cx: &mut Context<Self>) -> impl IntoElement {
		let model = self.model.read(cx);
		let has_game = model.game.is_some();
		let scanning = model.scanning;
		let mods_dir = model.game.as_ref().map(|g| g.mods_dir());
		h_flex()
			.gap_2()
			.child(div().flex_1())
			.child(self.profile_button(cx))
			.child(
				Button::new("mods-install")
					.icon(Icon::new(IconName::Plus))
					.label(t!("mods.install"))
					.small()
					.primary()
					.disabled(!has_game)
					.on_click(cx.listener(|_, _, window, cx| {
						widgets::pick_files(window, cx, |this: &mut Self, files, _, cx| {
							this.model.update(cx, |m, _| m.install(files));
						});
					})),
			)
			.child(
				Button::new("mods-link")
					.icon(Icon::new(gpui_kit::assets::IconName::Link))
					.label(t!("mods.install_link"))
					.small()
					.outline()
					.disabled(!has_game)
					.on_click(cx.listener(|this, _, window, cx| this.ask_link(window, cx))),
			)
			.child(
				Button::new("mods-refresh")
					.icon(Icon::new(IconName::RefreshCw))
					.label(t!("mods.refresh"))
					.small()
					.outline()
					.loading(scanning)
					.disabled(!has_game || scanning)
					.on_click(cx.listener(|this, _, _, cx| {
						this.model.update(cx, |m, cx| m.rescan(cx));
					})),
			)
			.child(
				Button::new("mods-open")
					.icon(Icon::new(IconName::FolderOpen))
					.label(t!("mods.open_folder"))
					.small()
					.outline()
					.disabled(mods_dir.is_none())
					.on_click(move |_, _, _| {
						if let Some(dir) = &mods_dir {
							widgets::open_with_desktop(dir);
						}
					}),
			)
	}

	fn ask_link(&mut self, window: &mut Window, cx: &mut Context<Self>) {
		let model = self.model.clone();
		widgets::ask_text(
			&self.link_input,
			t!("mods.link_title").into_owned(),
			String::new(),
			t!("mods.link_install").into_owned(),
			move |text, cx| {
				if !text.trim().is_empty() {
					model.update(cx, |m, _| m.install_link(text, None));
				}
			},
			window,
			cx,
		);
	}

	/// The files under the selected row that the game will not load.
	fn details(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
		let table = self.table.read(cx).delegate();
		let id = table.row_id(self.selected?)?;
		let tree = table.tree();
		let problems: Vec<_> = tree
			.files_under(id)
			.into_iter()
			.filter_map(|f| {
				f.problem
					.as_ref()
					.map(|p| (f.path.display().to_string(), problem_text(p)))
			})
			.collect();
		if problems.is_empty() {
			return None;
		}
		let name = tree.nodes[id].name.clone();
		let theme = cx.theme().clone();
		Some(
			v_flex()
				.max_h(px(160.))
				.gap_1()
				.p_3()
				.rounded(theme.radius)
				.border_1()
				.border_color(theme.warning.opacity(0.5))
				.bg(theme.warning.opacity(0.08))
				.child(
					div()
						.font_weight(FontWeight::SEMIBOLD)
						.child(t!("mods.problems_in", name = name).into_owned()),
				)
				.children(problems.into_iter().map(|(path, text)| {
					v_flex()
						.child(div().mono(cx).text_sm().child(path))
						.child(div().text_sm().text_color(theme.warning).child(text))
				}))
				.overflow_y_scrollbar()
				.into_any_element(),
		)
	}

	/// The game's own switch for custom content, which it turns off after updates.
	fn mods_off_banner(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
		let state = self.model.read(cx).game_state.clone()?;
		let options = &state.options;
		if options.mods_enabled != Some(false) && options.scripts_enabled != Some(false) {
			return None;
		}
		let text = if options.mods_enabled == Some(false) {
			t!("mods.game_mods_off")
		} else {
			t!("mods.game_scripts_off")
		};
		let theme = cx.theme().clone();
		Some(
			h_flex()
				.gap_3()
				.px_3()
				.py_2()
				.rounded(theme.radius)
				.border_1()
				.border_color(theme.danger.opacity(0.5))
				.bg(theme.danger.opacity(0.08))
				.child(div().flex_1().min_w_0().text_sm().child(text.into_owned()))
				.child(
					Button::new("game-mods-on")
						.flex_shrink_0()
						.label(t!("mods.game_mods_on"))
						.small()
						.primary()
						.disabled(state.running)
						.on_click(cx.listener(|this, _, _, cx| {
							this.model.update(cx, |m, _| {
								m.game_action(s4mm_core::maintenance::Action::SetMods(true));
							});
						})),
				)
				.into_any_element(),
		)
	}

	fn resource_cfg_banner(
		&self,
		state: ResourceCfg,
		cx: &mut Context<Self>,
	) -> Option<AnyElement> {
		let text = match state {
			ResourceCfg::Default => return None,
			ResourceCfg::Missing => t!("mods.cfg_missing"),
			ResourceCfg::Changed => t!("mods.cfg_changed"),
		};
		let theme = cx.theme().clone();
		Some(
			h_flex()
				.gap_3()
				.px_3()
				.py_2()
				.rounded(theme.radius)
				.border_1()
				.border_color(theme.warning.opacity(0.5))
				.bg(theme.warning.opacity(0.08))
				.child(div().flex_1().min_w_0().text_sm().child(text.into_owned()))
				.child(
					Button::new("restore-cfg")
						.flex_shrink_0()
						.label(t!("mods.cfg_restore"))
						.small()
						.outline()
						.on_click(cx.listener(|this, _, _, cx| {
							this.model.update(cx, |m, _| m.restore_resource_cfg());
						})),
				)
				.into_any_element(),
		)
	}

	fn body(&self, cx: &mut Context<Self>) -> AnyElement {
		let model = self.model.read(cx);
		if model.game.is_none() {
			let text = if model.games_loaded {
				t!("mods.no_game")
			} else {
				t!("game.loading")
			};
			return empty_state(text, cx);
		}
		match &model.mods {
			Mods::None | Mods::Scanning => empty_state(t!("mods.scanning"), cx),
			Mods::Failed(error) => empty_state(error.clone(), cx),
			Mods::Ready(list) if list.mods.is_empty() => empty_state(t!("mods.empty"), cx),
			Mods::Ready(list) => {
				let delegate = self.table.read(cx).delegate();
				let summary = t!(
					"mods.summary",
					shown = delegate.shown_files(),
					files = list.files(),
					disabled = delegate.tree().root().disabled,
					problems = list.problems()
				)
				.into_owned();
				let problems_only = model.ui.mods.problems_only;
				v_flex()
					.size_full()
					.gap_2()
					.child(
						h_flex()
							.gap_2()
							.child(
								div()
									.flex_1()
									.max_w(px(280.))
									.child(Input::new(&self.search).small()),
							)
							.child(
								Checkbox::new("problems-only")
									.label(t!("mods.problems_only").into_owned())
									.checked(problems_only)
									.on_click(cx.listener(|this, checked: &bool, _, cx| {
										this.set_problems_only(*checked, cx);
									})),
							),
					)
					.child(
						h_flex()
							.gap_1()
							.child(div().flex_1().child(hint(summary, cx)))
							.child(
								Button::new("mods-expand")
									.label(t!("mods.expand_all"))
									.xsmall()
									.ghost()
									.on_click(
										cx.listener(|this, _, _, cx| this.expand_all(true, cx)),
									),
							)
							.child(
								Button::new("mods-collapse")
									.label(t!("mods.collapse_all"))
									.xsmall()
									.ghost()
									.on_click(
										cx.listener(|this, _, _, cx| this.expand_all(false, cx)),
									),
							),
					)
					.child(
						div().flex_1().min_h_0().child(
							DataTable::new(&self.table)
								.stripe(true)
								.with_size(Size::Size(px(mods_table::ROW_HEIGHT))),
						),
					)
					.children(self.details(cx))
					.into_any_element()
			}
		}
	}
}

impl ModsView {
	fn import_banner(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
		let model = self.model.read(cx);
		if !model.library_loaded || model.library.is_some() {
			return None;
		}
		let Mods::Ready(list) = &model.mods else {
			return None;
		};
		if list.mods.is_empty() {
			return None;
		}
		let theme = cx.theme().clone();
		Some(
			h_flex()
				.gap_3()
				.px_3()
				.py_2()
				.rounded(theme.radius)
				.border_1()
				.border_color(theme.primary.opacity(0.5))
				.bg(theme.primary.opacity(0.08))
				.child(
					div()
						.flex_1()
						.min_w_0()
						.text_sm()
						.child(t!("lib.import_hint").into_owned()),
				)
				.child(
					Button::new("lib-import")
						.flex_shrink_0()
						.label(t!("lib.import"))
						.small()
						.primary()
						.on_click(
							cx.listener(|this, _, window, cx| this.confirm_import(window, cx)),
						),
				)
				.into_any_element(),
		)
	}

	fn confirm_import(&mut self, window: &mut Window, cx: &mut Context<Self>) {
		let model = self.model.clone();
		let root = model
			.read(cx)
			.game
			.as_ref()
			.map(|g| {
				s4mm_core::library::default_root(&g.user_dir)
					.display()
					.to_string()
			})
			.unwrap_or_default();
		widgets::confirm(
			t!("lib.import_title").into_owned(),
			t!("lib.import_text", root = root).into_owned(),
			t!("lib.import").into_owned(),
			false,
			move |cx| model.update(cx, |m, _| m.library_action(LibraryAction::Import)),
			window,
			cx,
		);
	}

	fn side_tabs(&self, cx: &mut Context<Self>) -> AnyElement {
		let mod_tab = self.model.read(cx).ui.mods.mod_tab;
		let set = |mod_tab: bool| {
			move |this: &mut Self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>| {
				this.model.update(cx, |m, cx| {
					m.ui.mods.mod_tab = mod_tab;
					m.save_ui();
					cx.notify();
				});
			}
		};
		h_flex()
			.gap_1()
			.child(
				widgets::choice("mods-side-folder", t!("lib.tab_folder"), !mod_tab)
					.on_click(cx.listener(set(false))),
			)
			.child(
				widgets::choice("mods-side-mod", t!("lib.tab_mod"), mod_tab)
					.on_click(cx.listener(set(true))),
			)
			.into_any_element()
	}

	fn banners(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
		let cfg = match &self.model.read(cx).mods {
			Mods::Ready(list) => list.resource_cfg,
			_ => ResourceCfg::Default,
		};
		self.mods_off_banner(cx)
			.into_iter()
			.chain(self.resource_cfg_banner(cfg, cx))
			.chain(self.import_banner(cx))
			.collect()
	}
}

impl Render for ModsView {
	fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
		let model = self.model.read(cx);
		let subtitle = model.game.as_ref().map(crate::shell::short_mods_dir);
		let has_library = model.library.is_some();
		let mod_tab = model.ui.mods.mod_tab;
		let theme = cx.theme().clone();
		// The list on the left is where mods are switched; the right side only shows.
		let content = if has_library {
			let side = if mod_tab {
				self.details.clone().into_any_element()
			} else {
				self.body(cx)
			};
			h_flex()
				.size_full()
				.gap_4()
				.items_start()
				.child(
					div()
						.h_full()
						.flex_basis(relative(0.55))
						.flex_shrink_0()
						.min_w_0()
						.child(self.library.clone()),
				)
				.child(
					v_flex()
						.h_full()
						.flex_1()
						.min_w_0()
						.gap_2()
						.pl_4()
						.border_l_1()
						.border_color(theme.border)
						.child(self.side_tabs(cx))
						.child(div().flex_1().min_h_0().child(side)),
				)
				.into_any_element()
		} else {
			self.body(cx)
		};
		v_flex()
			.size_full()
			.p_5()
			.gap_4()
			.child(page_header(t!("page.mods").into_owned(), subtitle, cx))
			.child(self.toolbar(cx))
			.children(self.banners(cx))
			.child(div().flex_1().min_h_0().child(content))
	}
}
