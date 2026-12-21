//! The Mods folder as the game sees it.

use std::sync::Arc;

use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::table::{TableEvent, TableState};
use gpui_kit::component::{ActiveTheme, Sizable, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use jonny_rust_ui::badge::Tone;
use jonny_rust_ui::page::toolbar;
use jonny_rust_ui::table::framed_data_table;
use jonny_rust_ui::theme::Mono;
use rust_i18n::t;
use s4mm_core::mods::ModList;
use s4mm_core::tree::Tree;

use super::columns::new_table;
use super::mods_table::{self, ModsTable};
use crate::cli::problem_text;
use crate::model::{Model, Mods};
use crate::widgets::{self, empty_state, hint, notice};

pub struct FolderView {
	model: Entity<Model>,
	search: Entity<InputState>,
	table: Entity<TableState<ModsTable>>,
	/// The list the table shows, to refill it only when a new scan arrives.
	shown: Option<Arc<ModList>>,
	shown_library: Option<Arc<s4mm_core::library::Snapshot>>,
	selected: Option<usize>,
	_subscriptions: Vec<Subscription>,
}

impl FolderView {
	pub fn new(model: Entity<Model>, window: &mut Window, cx: &mut Context<Self>) -> Self {
		let search = widgets::new_input("", t!("mods.search").into_owned(), window, cx);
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
		let mut view = Self {
			shown_library: None,
			model,
			search,
			table,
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
		let warning = cx.theme().warning;
		let list = v_flex()
			.gap_1()
			.child(widgets::heading(
				t!("mods.problems_in", name = name).into_owned(),
			))
			.children(problems.into_iter().map(|(path, text)| {
				v_flex()
					.child(div().mono(cx).child(path))
					.child(div().text_color(warning).child(text))
			}));
		Some(
			notice(Tone::Warning, cx)
				.mx_5()
				.mb_4()
				.max_h(rems(11.))
				.child(list.overflow_y_scrollbar())
				.into_any_element(),
		)
	}
}

impl Render for FolderView {
	fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
		let model = self.model.read(cx);
		let list = match &model.mods {
			Mods::None | Mods::Scanning => return empty_state(t!("mods.scanning"), cx),
			Mods::Failed(error) => return empty_state(error.clone(), cx),
			Mods::Ready(list) if list.mods.is_empty() => return empty_state(t!("mods.empty"), cx),
			Mods::Ready(list) => list.clone(),
		};
		let problems_only = model.ui.mods.problems_only;
		let delegate = self.table.read(cx).delegate();
		let summary = t!(
			"mods.summary",
			shown = delegate.shown_files(),
			files = list.files(),
			disabled = delegate.tree().root().disabled,
			problems = list.problems()
		)
		.into_owned();
		v_flex()
			.size_full()
			.child(
				toolbar()
					.child(
						div()
							.flex_1()
							.min_w(rems(10.))
							.max_w(rems(20.))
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
					.px_5()
					.pb_2()
					.gap_1()
					.child(hint(summary, cx).flex_1().min_w_0())
					.child(
						Button::new("mods-expand")
							.label(t!("mods.expand_all"))
							.xsmall()
							.ghost()
							.on_click(cx.listener(|this, _, _, cx| this.expand_all(true, cx))),
					)
					.child(
						Button::new("mods-collapse")
							.label(t!("mods.collapse_all"))
							.xsmall()
							.ghost()
							.on_click(cx.listener(|this, _, _, cx| this.expand_all(false, cx))),
					),
			)
			.child(framed_data_table(&self.table, mods_table::ROW_HEIGHT, cx))
			.children(self.details(cx))
			.into_any_element()
	}
}
