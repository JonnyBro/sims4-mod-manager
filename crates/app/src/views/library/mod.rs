//! The mods of the library in their order, with switches and a menu each.

mod menus;
mod rows;

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::base::ElementExt;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::menu::{DropdownMenu, PopupMenuItem};
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::{Disableable, Icon, Sizable, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use jonny_rust_ui::badge::Tone;
use jonny_rust_ui::page::toolbar;
use jonny_rust_ui::table::framed_table;
use rust_i18n::t;
use s4mm_core::Event;
use s4mm_core::engine::{Found, RequestId, Suggestion};
use s4mm_core::installed::Source;
use s4mm_core::library::{Action, ModInfo, Snapshot};

use crate::model::{EngineEvent, Model, Mods};
use crate::widgets::{self, hint, notice};
use menus::group_items;
use rows::{Columns, Line, Rows};

pub struct LibraryPanel {
	model: Entity<Model>,
	filter: Entity<InputState>,
	/// The field of the rename and link dialogs.
	dialog_input: Entity<InputState>,
	identifying: Option<RequestId>,
	suggestions: Vec<Suggestion>,
	/// Library mod ids whose suggestion will be applied.
	chosen: HashSet<String>,
	checking: Option<RequestId>,
	/// What the last update check found, by library mod id.
	found: HashMap<String, Found>,
	/// Mods picked with Ctrl and Shift for actions on several at once.
	picked: HashSet<String>,
	/// Where a Shift click starts its range.
	anchor: Option<String>,
	/// The last row clicked or reached with the arrows.
	cursor: Option<String>,
	/// Picked mods in library order, when there are two or more.
	block: Rc<Vec<String>>,
	/// Mod rows on screen in order, for Shift ranges and the arrow keys.
	visible: Vec<String>,
	/// The lines drawn last, to scroll to one of them.
	lines: Rc<Vec<Line>>,
	scroll: UniformListScrollHandle,
	/// Measured while drawing; columns that do not fit are left out.
	width: Pixels,
	quick: Quick,
	focus: FocusHandle,
	_subscriptions: Vec<Subscription>,
}

/// Quick filters over the list, beside the search.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Quick {
	#[default]
	All,
	Enabled,
	Disabled,
	Overlaps,
	Problems,
	Updates,
	NoSource,
}

impl Quick {
	const LIST: [Quick; 7] = [
		Quick::All,
		Quick::Enabled,
		Quick::Disabled,
		Quick::Overlaps,
		Quick::Problems,
		Quick::Updates,
		Quick::NoSource,
	];

	fn label(self) -> String {
		match self {
			Quick::All => t!("lib.quick_all"),
			Quick::Enabled => t!("lib.quick_enabled"),
			Quick::Disabled => t!("lib.quick_disabled"),
			Quick::Overlaps => t!("lib.quick_overlaps"),
			Quick::Problems => t!("lib.quick_problems"),
			Quick::Updates => t!("lib.quick_updates"),
			Quick::NoSource => t!("lib.quick_no_source"),
		}
		.into_owned()
	}
}

/// A newer file behind a mod's link.
enum Pending {
	Version(String),
	/// The page changed; the file has to be picked again.
	Choose,
	Curseforge(Box<s4mm_core::curseforge::Mod>),
	Failed(String),
}

impl LibraryPanel {
	pub fn new(model: Entity<Model>, window: &mut Window, cx: &mut Context<Self>) -> Self {
		let filter = widgets::new_input("", t!("lib.filter").into_owned(), window, cx);
		let dialog_input = widgets::new_input("", String::new(), window, cx);
		let subscriptions = vec![
			cx.observe(&model, |_, _, cx| cx.notify()),
			cx.subscribe(&filter, |_, _, event: &InputEvent, cx| {
				if matches!(event, InputEvent::Change) {
					cx.notify();
				}
			}),
			cx.subscribe(&model, |this, _, event: &EngineEvent, cx| match &event.0 {
				Event::CfIdentified { request, result } if Some(*request) == this.identifying => {
					this.identifying = None;
					if let Ok(found) = result {
						this.show_suggestions(found, cx);
					}
					cx.notify();
				}
				Event::SourceUpdates {
					request, result, ..
				} if Some(*request) == this.checking => {
					this.checking = None;
					if let Ok(list) = result {
						this.found = list
							.iter()
							.map(|s| (s.id.clone(), s.found.clone()))
							.collect();
					}
					cx.notify();
				}
				_ => {}
			}),
		];
		Self {
			model,
			filter,
			dialog_input,
			identifying: None,
			suggestions: Vec::new(),
			chosen: HashSet::new(),
			checking: None,
			found: HashMap::new(),
			picked: HashSet::new(),
			anchor: None,
			cursor: None,
			block: Rc::new(Vec::new()),
			visible: Vec::new(),
			lines: Rc::new(Vec::new()),
			scroll: UniformListScrollHandle::new(),
			width: Pixels::ZERO,
			quick: Quick::default(),
			focus: cx.focus_handle(),
			_subscriptions: subscriptions,
		}
	}

	/// Leaves out mods already tied to the same file.
	fn show_suggestions(&mut self, found: &[Suggestion], cx: &mut Context<Self>) {
		let library = self.model.read(cx).library.clone();
		let linked = |s: &Suggestion| {
			library.as_ref().is_some_and(|l| {
				l.mods.iter().any(|m| {
					m.id == s.lib_id
						&& m.source
							== Some(Source::Curseforge {
								mod_id: s.item.id,
								file_id: s.file.id,
							})
				})
			})
		};
		self.suggestions = found.iter().filter(|s| !linked(s)).cloned().collect();
		self.chosen = self.suggestions.iter().map(|s| s.lib_id.clone()).collect();
	}

	/// `only` limits the search to these library mods.
	pub fn identify(&mut self, only: Option<Vec<String>>, cx: &mut Context<Self>) {
		let model = self.model.read(cx);
		let key = s4mm_core::curseforge::key(&model.settings.curseforge_key);
		let user_dir = model.game.as_ref().map(|g| g.user_dir.clone());
		let (Some(key), Some(user_dir)) = (key, user_dir) else {
			return;
		};
		let request = self.model.update(cx, |m, _| m.request_id());
		self.identifying = Some(request);
		self.suggestions.clear();
		self.model.read(cx).send(s4mm_core::Command::CfIdentify {
			request,
			key,
			user_dir,
			only,
		});
		cx.notify();
	}

	fn apply_suggestions(&mut self, cx: &mut Context<Self>) {
		let list: Vec<(String, Source, String)> = self
			.suggestions
			.iter()
			.filter(|s| self.chosen.contains(&s.lib_id))
			.map(|s| {
				(
					s.lib_id.clone(),
					Source::Curseforge {
						mod_id: s.item.id,
						file_id: s.file.id,
					},
					s.file.display_name.clone(),
				)
			})
			.collect();
		if !list.is_empty() {
			self.act(Action::SetSources(list), cx);
		}
		self.suggestions.clear();
		self.chosen.clear();
		cx.notify();
	}

	fn suggestions_panel(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
		if self.suggestions.is_empty() {
			return None;
		}
		let mut rows = v_flex();
		for (ix, s) in self.suggestions.iter().enumerate() {
			let id = s.lib_id.clone();
			rows = rows.child(
				h_flex()
					.gap_2()
					.py_1()
					.child(
						Checkbox::new(("suggest", ix))
							.checked(self.chosen.contains(&s.lib_id))
							.on_click(cx.listener(move |this, checked: &bool, _, cx| {
								if *checked {
									this.chosen.insert(id.clone());
								} else {
									this.chosen.remove(&id);
								}
								cx.notify();
							})),
					)
					.child(
						div().flex_1().min_w_0().truncate().text_sm().child(
							t!(
								"lib.suggestion",
								lib = s.lib_name,
								name = s.item.name,
								version = s.file.display_name,
								matched = s.matched,
								total = s.total
							)
							.into_owned(),
						),
					),
			);
		}
		let chosen = self.chosen.len();
		Some(
			notice(Tone::Accent, cx)
				.flex()
				.flex_col()
				.gap_2()
				.mx_5()
				.mb_3()
				.child(widgets::heading(
					t!("lib.found", n = self.suggestions.len()).into_owned(),
				))
				.child(div().max_h(px(240.)).child(rows.overflow_y_scrollbar()))
				.child(
					h_flex()
						.gap_2()
						.child(
							Button::new("suggest-apply")
								.label(t!("lib.link_chosen", n = chosen))
								.small()
								.primary()
								.disabled(chosen == 0)
								.on_click(cx.listener(|this, _, _, cx| this.apply_suggestions(cx))),
						)
						.child(
							Button::new("suggest-close")
								.label(t!("lib.close"))
								.small()
								.ghost()
								.on_click(cx.listener(|this, _, _, cx| {
									this.suggestions.clear();
									this.chosen.clear();
									cx.notify();
								})),
						),
				)
				.into_any_element(),
		)
	}

	fn act(&self, action: Action, cx: &mut App) {
		self.model.update(cx, |m, _| m.library_action(action));
	}

	fn rename(&mut self, info: &ModInfo, window: &mut Window, cx: &mut Context<Self>) {
		let model = self.model.clone();
		let id = info.id.clone();
		widgets::ask_text(
			&self.dialog_input,
			t!("lib.rename_title").into_owned(),
			info.name.clone(),
			t!("profile.save").into_owned(),
			move |name, cx| {
				let id = id.clone();
				model.update(cx, |m, _| m.library_action(Action::Rename { id, name }));
			},
			window,
			cx,
		);
	}

	fn link(&mut self, info: &ModInfo, window: &mut Window, cx: &mut Context<Self>) {
		let model = self.model.clone();
		let id = info.id.clone();
		widgets::ask_text(
			&self.dialog_input,
			t!("lib.link_title", name = info.name).into_owned(),
			String::new(),
			t!("lib.link").into_owned(),
			move |text, cx| {
				let text = text.trim().to_owned();
				if text.is_empty() {
					return;
				}
				// Anything but a CurseForge page or id is kept as a link to download again.
				if s4mm_core::links::host_of(&text).is_some() && !text.contains("curseforge.com") {
					let action = Action::SetSource {
						id: id.clone(),
						source: Some(Source::Link {
							url: text,
							pick: None,
						}),
						version: String::new(),
					};
					model.update(cx, |m, _| m.library_action(action));
					return;
				}
				let model_ref = model.read(cx);
				let key = s4mm_core::curseforge::key(&model_ref.settings.curseforge_key);
				let user_dir = model_ref.game.as_ref().map(|g| g.user_dir.clone());
				if let (Some(key), Some(user_dir)) = (key, user_dir) {
					model_ref.send(s4mm_core::Command::CfLink {
						key,
						user_dir,
						id: id.clone(),
						text,
					});
				}
			},
			window,
			cx,
		);
	}

	pub fn checking(&self) -> bool {
		self.checking.is_some()
	}

	/// Mods that can be updated without asking anything.
	pub fn updates(&self, cx: &App) -> usize {
		self.model.read(cx).library.as_ref().map_or(0, |library| {
			library
				.mods
				.iter()
				.filter(|m| {
					matches!(
						self.pending(m),
						Some(Pending::Version(_) | Pending::Curseforge(_))
					)
				})
				.count()
		})
	}

	pub fn quick(&self) -> Quick {
		self.quick
	}

	/// Turns the filter on, or off when it is on already.
	pub fn toggle_quick(&mut self, quick: Quick, cx: &mut Context<Self>) {
		self.quick = if self.quick == quick {
			Quick::All
		} else {
			quick
		};
		cx.notify();
	}

	pub fn set_groups_collapsed(&mut self, collapsed: bool, cx: &mut Context<Self>) {
		let Some(library) = self.model.read(cx).library.clone() else {
			return;
		};
		let list: Vec<Action> = library
			.mods
			.iter()
			.filter(|m| m.separator && m.collapsed != collapsed)
			.map(|m| Action::SetCollapsed {
				id: m.id.clone(),
				collapsed,
			})
			.collect();
		if !list.is_empty() {
			self.act(Action::Many(list), cx);
		}
	}

	pub fn check_updates(&mut self, cx: &mut Context<Self>) {
		if self.checking.is_some() {
			return;
		}
		let Some(user_dir) = self
			.model
			.read(cx)
			.game
			.as_ref()
			.map(|g| g.user_dir.clone())
		else {
			return;
		};
		let key = s4mm_core::curseforge::key(&self.model.read(cx).settings.curseforge_key);
		let request = self.model.update(cx, |m, _| m.request_id());
		self.checking = Some(request);
		self.model.read(cx).send(s4mm_core::Command::CheckSources {
			request,
			user_dir,
			key,
		});
		cx.notify();
	}

	fn pending(&self, info: &ModInfo) -> Option<Pending> {
		match self.found.get(&info.id)? {
			// Without a label then or now there is nothing to compare.
			Found::Version(latest)
				if !latest.is_empty() && !info.version.is_empty() && *latest != info.version =>
			{
				Some(Pending::Version(latest.clone()))
			}
			Found::Version(_) => None,
			Found::Choose => Some(Pending::Choose),
			Found::Curseforge(item) => Some(Pending::Curseforge(item.clone())),
			Found::Failed(error) => Some(Pending::Failed(error.clone())),
		}
	}

	/// Takes the newest file from the mod's source; a page that changed asks for the file again.
	fn update_from_source(&mut self, info: &ModInfo, cx: &mut Context<Self>) {
		let pending = self.pending(info);
		self.found.remove(&info.id);
		match (info.source.clone(), pending) {
			(_, Some(Pending::Curseforge(item))) => self.model.read(cx).cf_install(*item, cx),
			(Some(Source::Link { url, pick }), pending) => {
				let pick = match pending {
					Some(Pending::Choose) => None,
					_ => pick,
				};
				self.model.update(cx, |m, _| m.install_link(url, pick));
			}
			_ => {}
		}
		cx.notify();
	}

	pub fn update_all(&mut self, cx: &mut Context<Self>) {
		let Some(library) = self.model.read(cx).library.clone() else {
			return;
		};
		for info in &library.mods {
			if matches!(
				self.pending(info),
				Some(Pending::Version(_) | Pending::Curseforge(_))
			) {
				self.update_from_source(info, cx);
			}
		}
	}

	fn confirm_remove(&mut self, info: &ModInfo, window: &mut Window, cx: &mut Context<Self>) {
		let model = self.model.clone();
		let id = info.id.clone();
		widgets::confirm(
			t!("lib.remove_title").into_owned(),
			t!("lib.remove_text", name = info.name).into_owned(),
			t!("lib.remove").into_owned(),
			true,
			move |cx| {
				let id = id.clone();
				model.update(cx, |m, _| m.library_action(Action::Remove { id }));
			},
			window,
			cx,
		);
	}

	/// Order decides whose file wins, so sorting asks first. `id` is the separator, `None`
	/// sorts every group.
	pub fn confirm_sort(
		&mut self,
		id: Option<String>,
		window: &mut Window,
		cx: &mut Context<Self>,
	) {
		let model = self.model.clone();
		let title = match &id {
			Some(_) => t!("lib.sort_group_title"),
			None => t!("lib.sort_all_title"),
		};
		widgets::confirm(
			title.into_owned(),
			t!("lib.sort_text").into_owned(),
			t!("lib.sort_ok").into_owned(),
			false,
			move |cx| {
				let id = id.clone();
				model.update(cx, |m, _| m.library_action(Action::SortGroup { id }));
			},
			window,
			cx,
		);
	}

	pub fn confirm_undo(&mut self, window: &mut Window, cx: &mut Context<Self>) {
		let model = self.model.clone();
		widgets::confirm(
			t!("lib.undo_title").into_owned(),
			t!("lib.undo_text").into_owned(),
			t!("lib.undo").into_owned(),
			true,
			move |cx| model.update(cx, |m, _| m.library_action(Action::Undo)),
			window,
			cx,
		);
	}

	/// A plain click picks one mod, Ctrl adds or drops one, Shift takes the range from the
	/// last click.
	fn click(
		&mut self,
		id: &str,
		modifiers: Modifiers,
		window: &mut Window,
		cx: &mut Context<Self>,
	) {
		window.focus(&self.focus, cx);
		let add = modifiers.control || modifiers.platform;
		let at = |x: &str| self.visible.iter().position(|v| v == x);
		let range = self
			.anchor
			.as_deref()
			.filter(|_| modifiers.shift)
			.and_then(|anchor| Some((at(anchor)?, at(id)?)));
		if let Some((a, b)) = range {
			let range: Vec<String> = self.visible[a.min(b)..=a.max(b)].to_vec();
			if !add {
				self.picked.clear();
			}
			self.picked.extend(range);
		} else if add {
			if !self.picked.remove(id) {
				self.picked.insert(id.to_owned());
			}
			self.anchor = Some(id.to_owned());
		} else {
			self.picked = HashSet::from([id.to_owned()]);
			self.anchor = Some(id.to_owned());
		}
		self.cursor = Some(id.to_owned());
		let id = id.to_owned();
		self.model
			.update(cx, |m, cx| m.select_mod(Some(id), true, cx));
		cx.notify();
	}

	fn picked_ids(&self, cx: &App) -> Vec<String> {
		self.model
			.read(cx)
			.library
			.as_ref()
			.map_or_else(Vec::new, |l| {
				l.mods
					.iter()
					.filter(|m| !m.separator && self.picked.contains(&m.id))
					.map(|m| m.id.clone())
					.collect()
			})
	}

	/// `None` switches them all on unless they all are on already.
	fn set_picked_enabled(&mut self, enabled: Option<bool>, cx: &mut Context<Self>) {
		let Some(library) = self.model.read(cx).library.clone() else {
			return;
		};
		let picked: Vec<&ModInfo> = library
			.mods
			.iter()
			.filter(|m| !m.separator && self.picked.contains(&m.id))
			.collect();
		let enabled = enabled.unwrap_or_else(|| !picked.iter().all(|m| m.enabled));
		let list = picked
			.iter()
			.map(|m| Action::SetEnabled {
				id: m.id.clone(),
				enabled,
			})
			.collect();
		self.act(Action::Many(list), cx);
	}

	fn picked_to_group(&mut self, group: Option<String>, cx: &mut Context<Self>) {
		let mut ids = self.picked_ids(cx);
		// Each one goes to the top for no group, so the last has to go first to keep the order.
		if group.is_none() {
			ids.reverse();
		}
		let list = ids
			.into_iter()
			.map(|id| Action::MoveToGroup {
				id,
				group: group.clone(),
			})
			.collect();
		self.act(Action::Many(list), cx);
	}

	fn confirm_remove_picked(&mut self, window: &mut Window, cx: &mut Context<Self>) {
		let ids = self.picked_ids(cx);
		if let [id] = ids.as_slice() {
			let info = self
				.model
				.read(cx)
				.library
				.as_ref()
				.and_then(|l| l.mods.iter().find(|m| m.id == *id).cloned());
			if let Some(info) = info {
				self.confirm_remove(&info, window, cx);
			}
			return;
		}
		if ids.is_empty() {
			return;
		}
		let model = self.model.clone();
		widgets::confirm(
			t!("lib.remove_many_title", n = ids.len()).into_owned(),
			t!("lib.remove_many_text", n = ids.len()).into_owned(),
			t!("lib.remove").into_owned(),
			true,
			move |cx| {
				let list = ids
					.iter()
					.map(|id| Action::Remove { id: id.clone() })
					.collect();
				model.update(cx, |m, _| m.library_action(Action::Many(list)));
			},
			window,
			cx,
		);
	}

	/// The first press takes the group of the current row, the next one the whole list.
	fn pick_all(&mut self, cx: &mut Context<Self>) {
		let group = self.cursor.as_deref().map(|id| self.group_of(id, cx));
		self.picked = match group {
			Some(group) if !group.iter().all(|id| self.picked.contains(id)) => {
				group.into_iter().collect()
			}
			_ => self.visible.iter().cloned().collect(),
		};
		cx.notify();
	}

	/// The shown mods between the separators around `id`.
	fn group_of(&self, id: &str, cx: &App) -> Vec<String> {
		let Some(library) = self.model.read(cx).library.as_ref() else {
			return Vec::new();
		};
		let Some(at) = library.mods.iter().position(|m| m.id == id) else {
			return Vec::new();
		};
		let start = library.mods[..at]
			.iter()
			.rposition(|m| m.separator)
			.map_or(0, |p| p + 1);
		library.mods[start..]
			.iter()
			.take_while(|m| !m.separator)
			.filter(|m| self.visible.contains(&m.id))
			.map(|m| m.id.clone())
			.collect()
	}

	fn clear_picked(&mut self, cx: &mut Context<Self>) {
		self.picked.clear();
		self.anchor = None;
		self.cursor = None;
		cx.notify();
	}

	/// Space, Delete, F2, Ctrl+A, Escape and the arrows while the list has focus.
	fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
		let keystroke = &event.keystroke;
		let ctrl = keystroke.modifiers.control || keystroke.modifiers.platform;
		match keystroke.key.as_str() {
			"a" if ctrl => self.pick_all(cx),
			"escape" => self.clear_picked(cx),
			"space" => self.set_picked_enabled(None, cx),
			"delete" => self.confirm_remove_picked(window, cx),
			"f2" => {
				// The row last clicked or reached with the arrows.
				let info = self.cursor.as_deref().and_then(|id| {
					self.model
						.read(cx)
						.library
						.as_ref()
						.and_then(|l| l.mods.iter().find(|m| m.id == id).cloned())
				});
				if let Some(info) = info {
					self.rename(&info, window, cx);
				}
			}
			key @ ("up" | "down") => {
				let at = self
					.cursor
					.as_deref()
					.and_then(|a| self.visible.iter().position(|v| v == a));
				let next = match (at, key) {
					(None, _) => 0,
					(Some(at), "up") => at.saturating_sub(1),
					(Some(at), _) => (at + 1).min(self.visible.len().saturating_sub(1)),
				};
				if let Some(id) = self.visible.get(next).cloned() {
					self.click(&id, keystroke.modifiers, window, cx);
					self.reveal(next);
				}
			}
			_ => return,
		}
		cx.stop_propagation();
	}

	/// Scrolls to the mod at `at` in `visible`.
	fn reveal(&self, at: usize) {
		let line = self
			.lines
			.iter()
			.enumerate()
			.filter(|(_, line)| matches!(line, Line::Mod { .. }))
			.nth(at);
		if let Some((ix, _)) = line {
			self.scroll.scroll_to_item(ix, ScrollStrategy::Nearest);
		}
	}

	/// What can be done to all picked mods, shown while two or more are picked.
	fn bulk_bar(
		&self,
		groups: &Rc<Vec<(String, String)>>,
		cx: &mut Context<Self>,
	) -> Option<AnyElement> {
		let n = self.block.len();
		if n < 2 {
			return None;
		}
		let (view, groups) = (cx.entity().downgrade(), groups.clone());
		Some(
			notice(Tone::Accent, cx)
				.flex()
				.flex_wrap()
				.items_center()
				.gap_2()
				.mx_5()
				.mb_3()
				.child(widgets::heading(t!("lib.picked", n = n).into_owned()).flex_1())
				.child(
					Button::new("bulk-on")
						.icon(Icon::new(IconName::Eye))
						.label(t!("lib.bulk_enable"))
						.small()
						.outline()
						.on_click(
							cx.listener(|this, _, _, cx| this.set_picked_enabled(Some(true), cx)),
						),
				)
				.child(
					Button::new("bulk-off")
						.icon(Icon::new(IconName::EyeOff))
						.label(t!("lib.bulk_disable"))
						.small()
						.outline()
						.on_click(
							cx.listener(|this, _, _, cx| this.set_picked_enabled(Some(false), cx)),
						),
				)
				.child(
					Button::new("bulk-group")
						.label(t!("lib.move_to_group"))
						.small()
						.outline()
						.dropdown_menu(move |menu, _, _| group_items(menu, &view, &groups)),
				)
				.child(
					Button::new("bulk-remove")
						.icon(Icon::new(IconName::Trash))
						.small()
						.danger()
						.tooltip(t!("lib.bulk_remove"))
						.on_click(cx.listener(|this, _, window, cx| {
							this.confirm_remove_picked(window, cx)
						})),
				)
				.child(
					Button::new("bulk-clear")
						.icon(Icon::new(IconName::Close))
						.small()
						.ghost()
						.tooltip(t!("lib.bulk_clear"))
						.on_click(cx.listener(|this, _, _, cx| this.clear_picked(cx))),
				)
				.into_any_element(),
		)
	}

	/// Asks for a name and puts a separator at `index`, or at the end.
	pub fn add_separator(
		&mut self,
		index: Option<usize>,
		window: &mut Window,
		cx: &mut Context<Self>,
	) {
		let model = self.model.clone();
		widgets::ask_text(
			&self.dialog_input,
			t!("lib.separator_title").into_owned(),
			String::new(),
			t!("lib.separator_add").into_owned(),
			move |name, cx| {
				if !name.is_empty() {
					model.update(cx, |m, _| {
						m.library_action(Action::AddSeparator { name, index })
					});
				}
			},
			window,
			cx,
		);
	}
}

impl LibraryPanel {
	/// Problems the folder scan found, counted per mod that laid out the file.
	fn problems(&self, library: &Snapshot, cx: &App) -> HashMap<String, usize> {
		let mut problems: HashMap<String, usize> = HashMap::new();
		if let Mods::Ready(scan) = &self.model.read(cx).mods {
			for file in scan.mods.iter().flat_map(|m| &m.files) {
				if file.problem.is_some()
					&& let Some(owner) = library.owners.get(&file.path)
				{
					*problems.entry(owner.clone()).or_default() += 1;
				}
			}
		}
		problems
	}

	/// The lines that pass the filters. Also remembers the mods among them in `visible`.
	fn build_lines(&mut self, library: &Snapshot, cx: &App) -> Vec<Line> {
		let filter = widgets::text(&self.filter, cx).to_lowercase();
		let quick = self.quick;
		// Search and quick filters show matches from every group, so headings would only get
		// in the way.
		let narrowed = !filter.is_empty() || quick != Quick::All;
		let problems = self.problems(library, cx);
		let mut lines = Vec::new();
		let mut number = 0;
		let mut folded = false;
		self.visible.clear();
		for (ix, info) in library.mods.iter().enumerate() {
			if info.separator {
				if !narrowed {
					let group = library.mods[ix + 1..].iter().take_while(|m| !m.separator);
					let (members, on) = group.fold((0, 0), |(members, on), m| {
						(members + 1, on + usize::from(m.enabled))
					});
					lines.push(Line::Separator {
						ix,
						members,
						on,
						first: number + 1,
					});
				}
				folded = info.collapsed;
				continue;
			}
			number += 1;
			let n = problems.get(&info.id).copied().unwrap_or(0);
			let shown = match quick {
				Quick::All => true,
				Quick::Enabled => info.enabled,
				Quick::Disabled => !info.enabled,
				Quick::Overlaps => info.wins() + info.losses() > 0,
				Quick::Problems => n > 0,
				Quick::Updates => self
					.pending(info)
					.is_some_and(|p| !matches!(p, Pending::Failed(_))),
				Quick::NoSource => info.source.is_none(),
			};
			if !shown
				|| (!narrowed && folded)
				|| (!filter.is_empty() && !info.name.to_lowercase().contains(&filter))
			{
				continue;
			}
			self.visible.push(info.id.clone());
			lines.push(Line::Mod {
				ix,
				number,
				problems: n,
			});
		}
		lines.push(Line::End);
		let outside = self.model.read(cx).outside_files().len();
		if outside > 0 {
			lines.push(Line::Outside(outside));
		}
		lines
	}

	fn toolbar(&self, library: &Snapshot, cx: &mut Context<Self>) -> Div {
		let quick = self.quick;
		let mods = library.mods.iter().filter(|m| !m.separator);
		let (total, enabled) = mods.fold((0, 0), |(total, enabled), m| {
			(total + 1, enabled + usize::from(m.enabled))
		});
		let has_sources = library.mods.iter().any(|m| m.source.is_some());
		let view = cx.entity().downgrade();
		toolbar()
			.pt_4()
			.child(
				div()
					.flex_1()
					.min_w(rems(8.))
					.max_w(rems(20.))
					.child(Input::new(&self.filter).small()),
			)
			.child(
				Button::new("lib-quick")
					.icon(Icon::new(IconName::Funnel))
					.small()
					.map(|this| match quick {
						Quick::All => this.ghost(),
						_ => this.label(quick.label()).primary(),
					})
					.tooltip(t!("lib.quick_tip"))
					.dropdown_menu(move |mut menu, _, _| {
						for q in Quick::LIST {
							let view = view.clone();
							menu = menu.item(
								PopupMenuItem::new(q.label()).checked(q == quick).on_click(
									move |_, _, cx| {
										let _ = view.update(cx, |this, cx| {
											this.quick = q;
											cx.notify();
										});
									},
								),
							);
						}
						menu
					}),
			)
			.when(has_sources, |this| {
				this.child(
					Button::new("lib-check")
						.icon(Icon::new(IconName::RefreshCw))
						.small()
						.ghost()
						.tooltip(t!("lib.check_updates"))
						.loading(self.checking())
						.disabled(self.checking())
						.on_click(cx.listener(|this, _, _, cx| this.check_updates(cx))),
				)
			})
			.child(div().flex_1())
			.child(hint(
				t!("lib.summary", enabled = enabled, count = total).into_owned(),
				cx,
			))
	}

	/// Columns depend on the width, which is known only after layout.
	fn measure(view: Entity<Self>) -> impl FnOnce(Bounds<Pixels>, &mut Window, &mut App) {
		move |bounds, window, cx| {
			let width = bounds.size.width;
			if view.read(cx).width == width {
				return;
			}
			window.defer(cx, move |_, cx| {
				view.update(cx, |this, cx| {
					this.width = width;
					cx.notify();
				});
			});
		}
	}
}

impl Render for LibraryPanel {
	fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
		let Some(library) = self.model.read(cx).library.clone() else {
			return div().into_any_element();
		};
		self.picked
			.retain(|id| library.mods.iter().any(|m| m.id == *id && !m.separator));
		self.block = Rc::new(if self.picked.len() > 1 {
			self.picked_ids(cx)
		} else {
			Vec::new()
		});
		let groups: Rc<Vec<(String, String)>> = Rc::new(
			library
				.mods
				.iter()
				.filter(|m| m.separator)
				.map(|m| (m.id.clone(), m.name.clone()))
				.collect(),
		);
		self.lines = Rc::new(self.build_lines(&library, cx));
		let rows = Rows {
			library: library.clone(),
			lines: self.lines.clone(),
			groups: groups.clone(),
			columns: Columns::fit(self.width, window),
			height: window.rem_size() * 2.,
		};
		let count = rows.lines.len();
		let height = rows.height;
		let head = rows::head(rows.columns, cx);
		let list = uniform_list(
			"lib-list",
			count,
			cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
				range.map(|at| this.line(at, &rows, cx)).collect::<Vec<_>>()
			}),
		)
		.track_scroll(&self.scroll)
		.size_full();
		let body = div()
			.relative()
			.flex_1()
			.min_h_0()
			.text_sm()
			.track_focus(&self.focus)
			.on_key_down(cx.listener(Self::key))
			.child(list)
			.child(widgets::scrollbar(&self.scroll));
		v_flex()
			.size_full()
			.on_prepaint(Self::measure(cx.entity()))
			.child(self.toolbar(&library, cx))
			.children(self.suggestions_panel(cx))
			.children(self.bulk_bar(&groups, cx))
			.when(self.identifying.is_some(), |this| {
				this.child(hint(t!("lib.identifying"), cx).mx_5().mb_3())
			})
			.child(framed_table(head, body, count, height, cx))
			.into_any_element()
	}
}
