//! The mods of the library in their order, with switches and a menu each.

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::menu::{ContextMenuExt, DropdownMenu, PopupMenu, PopupMenuItem};
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::{ActiveTheme, Disableable, Icon, Sizable, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use rust_i18n::t;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use s4mm_core::Event;
use s4mm_core::engine::{Found, RequestId, Suggestion};
use s4mm_core::installed::Source;
use s4mm_core::library::{Action, ModInfo};

use crate::model::{EngineEvent, Model, Mods, OUTSIDE};
use crate::theme::Mono;
use crate::widgets::{self, format_date, format_size, hint};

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
	_subscriptions: Vec<Subscription>,
}

/// What a row carries while it is dragged.
#[derive(Clone)]
struct Dragged {
	id: String,
	name: String,
	/// Its place in the order when the drag started.
	from: usize,
	separator: bool,
}

/// The label under the pointer while dragging.
struct DragPreview(String);

impl Render for DragPreview {
	fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
		let theme = cx.theme();
		div()
			.px_3()
			.py_1()
			.rounded(theme.radius)
			.border_1()
			.border_color(theme.primary)
			.bg(theme.popover)
			.text_color(theme.popover_foreground)
			.text_sm()
			.shadow_md()
			.child(self.0.clone())
	}
}

fn drag_preview(
	dragged: &Dragged,
	_: Point<Pixels>,
	_: &mut Window,
	cx: &mut App,
) -> Entity<DragPreview> {
	cx.new(|_| DragPreview(dragged.name.clone()))
}

/// A line above the row the dragged mod would land before.
fn drop_line(style: StyleRefinement, _: &Dragged, _: &mut Window, cx: &mut App) -> StyleRefinement {
	style.border_t_2().border_color(cx.theme().primary)
}

/// A mod dropped on a separator joins its group, so the whole heading lights up; a group
/// dropped on it lands above it.
fn separator_drop(
	style: StyleRefinement,
	dragged: &Dragged,
	window: &mut Window,
	cx: &mut App,
) -> StyleRefinement {
	if dragged.separator {
		drop_line(style, dragged, window, cx)
	} else {
		style.bg(cx.theme().primary.opacity(0.2))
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
	fn identify(&mut self, only: Option<Vec<String>>, cx: &mut Context<Self>) {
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
		let theme = cx.theme().clone();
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
			v_flex()
				.gap_2()
				.p_3()
				.rounded(theme.radius)
				.border_1()
				.border_color(theme.primary.opacity(0.5))
				.bg(theme.primary.opacity(0.08))
				.child(
					div()
						.font_weight(FontWeight::SEMIBOLD)
						.child(t!("lib.found", n = self.suggestions.len()).into_owned()),
				)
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

	fn check_links(&mut self, cx: &mut Context<Self>) {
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

	fn pending_badge(
		&self,
		ix: usize,
		info: &ModInfo,
		cx: &mut Context<Self>,
	) -> Option<AnyElement> {
		let theme = cx.theme().clone();
		let pending = self.pending(info)?;
		if let Pending::Failed(error) = pending {
			return Some(
				div()
					.id(("lib-check-failed", ix))
					.flex_shrink_0()
					.px_1p5()
					.rounded(theme.radius)
					.bg(theme.warning.opacity(0.12))
					.text_sm()
					.text_color(theme.warning)
					.child(t!("lib.check_failed").into_owned())
					.tooltip(move |window, cx| {
						gpui_kit::component::tooltip::Tooltip::new(error.clone()).build(window, cx)
					})
					.into_any_element(),
			);
		}
		let label = match &pending {
			Pending::Version(version) => t!("lib.update_to", version = version).into_owned(),
			Pending::Curseforge(item) => t!(
				"lib.update_to",
				version = item
					.main_file()
					.map(|f| f.display_name.as_str())
					.unwrap_or_default()
			)
			.into_owned(),
			_ => t!("lib.update_pick").into_owned(),
		};
		let info = info.clone();
		Some(
			Button::new(("lib-update", ix))
				.icon(Icon::new(IconName::Download))
				.label(label)
				.xsmall()
				.primary()
				.on_click(cx.listener(move |this, _, _, cx| this.update_from_source(&info, cx)))
				.into_any_element(),
		)
	}

	fn update_all(&mut self, cx: &mut Context<Self>) {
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
	fn confirm_sort(&mut self, id: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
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

	fn confirm_undo(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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

	/// Overlap and problem marks after the name, like the flags column of MO2.
	fn flags(
		&self,
		ix: usize,
		info: &ModInfo,
		problems: usize,
		cx: &mut Context<Self>,
	) -> Vec<AnyElement> {
		let theme = cx.theme().clone();
		let flag = |id: (&'static str, usize), icon: IconName, color: Hsla, tip: String| {
			div()
				.id(id)
				.flex_shrink_0()
				.child(Icon::new(icon).small().text_color(color))
				.tooltip(move |window, cx| {
					gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(window, cx)
				})
				.into_any_element()
		};
		let mut out = Vec::new();
		let (wins, losses) = (info.wins(), info.losses());
		if wins > 0 {
			out.push(flag(
				("lib-flag-wins", ix),
				IconName::ArrowUp,
				theme.success,
				t!("lib.flag_wins", n = wins).into_owned(),
			));
		}
		if losses > 0 {
			out.push(flag(
				("lib-flag-losses", ix),
				IconName::ArrowDown,
				theme.danger,
				t!("lib.flag_losses", n = losses).into_owned(),
			));
		}
		if problems > 0 {
			out.push(flag(
				("lib-flag-problems", ix),
				IconName::TriangleAlert,
				theme.warning,
				t!("lib.flag_problems", n = problems).into_owned(),
			));
		}
		out
	}

	fn outside_row(&self, count: usize, cx: &mut Context<Self>) -> AnyElement {
		let theme = cx.theme().clone();
		let selected = self.model.read(cx).selected_mod.as_deref() == Some(OUTSIDE);
		h_flex()
			.id("lib-outside")
			.gap_2()
			.pl_2()
			.pr_5()
			.py_1p5()
			.border_b_1()
			.border_color(theme.border)
			.cursor_pointer()
			.when(selected, |this| this.bg(theme.primary.opacity(0.1)))
			.on_click(cx.listener(|this, _, _, cx| {
				this.model
					.update(cx, |m, cx| m.select_mod(Some(OUTSIDE.to_owned()), true, cx));
			}))
			.child(div().w(px(16.)).flex_shrink_0())
			.child(
				div()
					.flex_1()
					.min_w_0()
					.truncate()
					.italic()
					.text_color(theme.muted_foreground)
					.child(t!("lib.outside").into_owned()),
			)
			.child(
				div()
					.flex_shrink_0()
					.text_sm()
					.text_color(theme.muted_foreground)
					.child(t!("details.n_files", n = count).into_owned()),
			)
			.into_any_element()
	}

	#[allow(clippy::too_many_arguments)]
	fn row(
		&self,
		ix: usize,
		number: usize,
		count: usize,
		info: &ModInfo,
		problems: usize,
		groups: &Rc<Vec<(String, String)>>,
		cx: &mut Context<Self>,
	) -> AnyElement {
		let selected = self.model.read(cx).selected_mod.as_deref() == Some(info.id.as_str());
		let select_id = info.id.clone();
		let theme = cx.theme().clone();
		let muted = theme.muted_foreground;
		let id = info.id.clone();
		let view = cx.entity().downgrade();
		let menu_info = info.clone();
		let folder = self
			.model
			.read(cx)
			.library
			.as_ref()
			.map(|l| l.root.join("mods").join(&info.id));
		let up_id = id.clone();
		let down_id = id.clone();
		let toggle_id = id.clone();
		let dragged = Dragged {
			id: info.id.clone(),
			name: info.name.clone(),
			from: ix,
			separator: false,
		};
		h_flex()
			.id(("lib-row", ix))
			.on_drag(dragged, drag_preview)
			.drag_over::<Dragged>(drop_line)
			.on_drop(cx.listener(move |this, dragged: &Dragged, _, cx| {
				this.drop_on(dragged, ix, false, cx);
			}))
			.cursor_pointer()
			.when(selected, |this| this.bg(theme.primary.opacity(0.1)))
			.on_click(cx.listener(move |this, _, _, cx| {
				let id = select_id.clone();
				this.model
					.update(cx, |m, cx| m.select_mod(Some(id), true, cx));
			}))
			.gap_2()
			.pl_2()
			// Room for the scrollbar, so the menu button is not under it.
			.pr_5()
			.py_1p5()
			.border_b_1()
			.border_color(theme.border)
			.child(
				Checkbox::new(("lib-on", ix))
					.checked(info.enabled)
					.on_click(cx.listener(move |this, checked: &bool, _, cx| {
						let id = toggle_id.clone();
						this.act(
							Action::SetEnabled {
								id,
								enabled: *checked,
							},
							cx,
						);
					})),
			)
			.child(
				div()
					.w(px(36.))
					.flex_shrink_0()
					.text_right()
					.text_sm()
					.mono(cx)
					.text_color(muted)
					.child(number.to_string()),
			)
			.child(
				h_flex()
					.flex_1()
					.min_w_0()
					.gap_2()
					.child(
						div()
							.truncate()
							.when(!info.enabled, |this| this.text_color(muted).line_through())
							.child(info.name.clone()),
					)
					.when_some(source_label(info.source.as_ref()), |this, label| {
						this.child(tag(label, cx))
					})
					.when(!info.version.is_empty(), |this| {
						this.child(
							div()
								.flex_shrink_0()
								.text_sm()
								.text_color(muted)
								.child(info.version.clone()),
						)
					})
					.when(info.disabled_files > 0, |this| {
						this.child(tag(
							t!("mods.tag_some_off", n = info.disabled_files).into_owned(),
							cx,
						))
					})
					.children(self.flags(ix, info, problems, cx))
					.children(self.pending_badge(ix, info, cx)),
			)
			.child(
				div()
					.w(px(70.))
					.flex_shrink_0()
					.text_right()
					.text_sm()
					.child(info.files.to_string()),
			)
			.child(
				div()
					.w(px(90.))
					.flex_shrink_0()
					.text_right()
					.text_sm()
					.child(format_size(info.size)),
			)
			.child(
				div()
					.w(px(96.))
					.flex_shrink_0()
					.text_sm()
					.text_color(muted)
					.child(format_date(info.added)),
			)
			.child(
				Button::new(("lib-up", ix))
					.icon(Icon::new(IconName::ArrowUp))
					.xsmall()
					.ghost()
					.disabled(ix == 0)
					.on_click(cx.listener(move |this, _, _, cx| {
						let id = up_id.clone();
						this.act(
							Action::MoveTo {
								id,
								index: ix.saturating_sub(1),
							},
							cx,
						);
					})),
			)
			.child(
				Button::new(("lib-down", ix))
					.icon(Icon::new(IconName::ArrowDown))
					.xsmall()
					.ghost()
					.disabled(ix + 1 >= count)
					.on_click(cx.listener(move |this, _, _, cx| {
						let id = down_id.clone();
						this.act(Action::MoveTo { id, index: ix + 1 }, cx);
					})),
			)
			.child(
				Button::new(("lib-menu", ix))
					.icon(Icon::new(IconName::Ellipsis))
					.xsmall()
					.ghost()
					.dropdown_menu({
						let (view, info, folder, groups) = (
							view.clone(),
							menu_info.clone(),
							folder.clone(),
							groups.clone(),
						);
						move |menu, window, cx| {
							let target = MenuTarget {
								view: &view,
								info: &info,
								folder: folder.as_deref(),
								groups: &groups,
								ix,
							};
							mod_menu(menu, &target, window, cx)
						}
					}),
			)
			.context_menu({
				let groups = groups.clone();
				move |menu, window, cx| {
					let target = MenuTarget {
						view: &view,
						info: &menu_info,
						folder: folder.as_deref(),
						groups: &groups,
						ix,
					};
					mod_menu(menu, &target, window, cx)
				}
			})
			.into_any_element()
	}

	/// A heading in the order with its group's count; folding hides the mods under it.
	fn separator_row(
		&self,
		ix: usize,
		count: usize,
		info: &ModInfo,
		(on, members): (usize, usize),
		cx: &mut Context<Self>,
	) -> AnyElement {
		let theme = cx.theme().clone();
		let view = cx.entity().downgrade();
		let (fold_id, up_id, down_id) = (info.id.clone(), info.id.clone(), info.id.clone());
		let collapsed = info.collapsed;
		let rule = || div().flex_1().h(px(1.)).bg(theme.border);
		let menu_info = info.clone();
		let dragged = Dragged {
			id: info.id.clone(),
			name: info.name.clone(),
			from: ix,
			separator: true,
		};
		h_flex()
			.id(("lib-separator", ix))
			.on_drag(dragged, drag_preview)
			.drag_over::<Dragged>(separator_drop)
			.on_drop(cx.listener(move |this, dragged: &Dragged, _, cx| {
				this.drop_on(dragged, ix, true, cx);
			}))
			.gap_2()
			.pl_2()
			.pr_5()
			.py_1()
			.bg(theme.muted.opacity(0.5))
			.border_b_1()
			.border_color(theme.border)
			.cursor_pointer()
			.on_click(cx.listener(move |this, _, _, cx| {
				let id = fold_id.clone();
				this.act(
					Action::SetCollapsed {
						id,
						collapsed: !collapsed,
					},
					cx,
				);
			}))
			.child(
				Icon::new(if collapsed {
					IconName::ChevronRight
				} else {
					IconName::ChevronDown
				})
				.small()
				.text_color(theme.primary),
			)
			.child(rule())
			.child(
				div()
					.flex_shrink_0()
					.max_w(px(360.))
					.truncate()
					.font_weight(FontWeight::SEMIBOLD)
					.child(info.name.clone()),
			)
			.child(
				div()
					.flex_shrink_0()
					.text_sm()
					.text_color(theme.muted_foreground)
					.child(format!("({on}/{members})")),
			)
			.child(rule())
			.child(
				Button::new(("lib-sep-up", ix))
					.icon(Icon::new(IconName::ArrowUp))
					.xsmall()
					.ghost()
					.disabled(ix == 0)
					.on_click(cx.listener(move |this, _, _, cx| {
						let id = up_id.clone();
						this.act(
							Action::MoveTo {
								id,
								index: ix.saturating_sub(1),
							},
							cx,
						);
					})),
			)
			.child(
				Button::new(("lib-sep-down", ix))
					.icon(Icon::new(IconName::ArrowDown))
					.xsmall()
					.ghost()
					.disabled(ix + 1 >= count)
					.on_click(cx.listener(move |this, _, _, cx| {
						let id = down_id.clone();
						this.act(Action::MoveTo { id, index: ix + 1 }, cx);
					})),
			)
			.child(
				Button::new(("lib-sep-menu", ix))
					.icon(Icon::new(IconName::Ellipsis))
					.xsmall()
					.ghost()
					.dropdown_menu({
						let (view, info) = (view.clone(), menu_info.clone());
						move |menu, _, _| separator_menu(menu, &view, &info, ix)
					}),
			)
			.context_menu(move |menu, _, _| separator_menu(menu, &view, &menu_info, ix))
			.into_any_element()
	}

	/// `target` is the row it was dropped on, or the length of the list for the end.
	fn drop_on(
		&mut self,
		dragged: &Dragged,
		target: usize,
		onto_separator: bool,
		cx: &mut Context<Self>,
	) {
		let Some(library) = self.model.read(cx).library.clone() else {
			return;
		};
		let mods = &library.mods;
		let action = if dragged.separator {
			// A group lands only between groups, so it never splits another one: dragged
			// up it goes before the group it is dropped on, dragged down after it.
			let slot = if target >= mods.len() {
				mods.len()
			} else if target > dragged.from {
				mods[target + 1..]
					.iter()
					.position(|m| m.separator)
					.map_or(mods.len(), |p| target + 1 + p)
			} else if onto_separator {
				target
			} else {
				match mods[..=target].iter().rposition(|m| m.separator) {
					Some(start) => start,
					None => mods.iter().position(|m| m.separator).unwrap_or(mods.len()),
				}
			};
			Action::MoveGroupTo {
				id: dragged.id.clone(),
				slot,
			}
		} else {
			// Dropped on a separator, the mod becomes the first of its group.
			let slot = if onto_separator { target + 1 } else { target };
			let index = if dragged.from < slot { slot - 1 } else { slot };
			if index == dragged.from {
				return;
			}
			Action::MoveTo {
				id: dragged.id.clone(),
				index,
			}
		};
		self.act(action, cx);
	}

	/// Asks for a name and puts a separator at `index`, or at the end.
	fn add_separator(&mut self, index: Option<usize>, window: &mut Window, cx: &mut Context<Self>) {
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

fn separator_menu(
	menu: PopupMenu,
	view: &WeakEntity<LibraryPanel>,
	info: &ModInfo,
	ix: usize,
) -> PopupMenu {
	let (rename, add, on, off, remove, sort) = (
		view.clone(),
		view.clone(),
		view.clone(),
		view.clone(),
		view.clone(),
		view.clone(),
	);
	let sort_id = info.id.clone();
	let (a, id_on, id_off, id_remove) = (
		info.clone(),
		info.id.clone(),
		info.id.clone(),
		info.id.clone(),
	);
	menu.item(
		PopupMenuItem::new(t!("lib.group_enable"))
			.icon(Icon::new(IconName::Eye))
			.on_click(move |_, _, cx| {
				let id = id_on.clone();
				let _ = on.update(cx, |this, cx| {
					this.act(Action::SetGroupEnabled { id, enabled: true }, cx);
				});
			}),
	)
	.item(
		PopupMenuItem::new(t!("lib.group_disable"))
			.icon(Icon::new(IconName::EyeOff))
			.on_click(move |_, _, cx| {
				let id = id_off.clone();
				let _ = off.update(cx, |this, cx| {
					this.act(Action::SetGroupEnabled { id, enabled: false }, cx);
				});
			}),
	)
	.item(
		PopupMenuItem::new(t!("lib.sort_group")).on_click(move |_, window, cx| {
			let id = Some(sort_id.clone());
			let _ = sort.update(cx, |this, cx| this.confirm_sort(id, window, cx));
		}),
	)
	.separator()
	.item(
		PopupMenuItem::new(t!("lib.menu_rename")).on_click(move |_, window, cx| {
			let _ = rename.update(cx, |this, cx| this.rename(&a, window, cx));
		}),
	)
	.item(
		PopupMenuItem::new(t!("lib.separator_above")).on_click(move |_, window, cx| {
			let _ = add.update(cx, |this, cx| this.add_separator(Some(ix), window, cx));
		}),
	)
	.separator()
	.item(
		PopupMenuItem::new(t!("lib.separator_remove"))
			.icon(Icon::new(IconName::Trash))
			.on_click(move |_, _, cx| {
				let id = id_remove.clone();
				let _ = remove.update(cx, |this, cx| this.act(Action::Remove { id }, cx));
			}),
	)
}

/// What the mod menu acts on.
struct MenuTarget<'a> {
	view: &'a WeakEntity<LibraryPanel>,
	info: &'a ModInfo,
	folder: Option<&'a std::path::Path>,
	/// Separators as `(id, name)`, for "Move to group".
	groups: &'a Rc<Vec<(String, String)>>,
	ix: usize,
}

/// The same menu for the row's button and a right click on the row.
fn mod_menu(
	menu: PopupMenu,
	target: &MenuTarget,
	window: &mut Window,
	cx: &mut Context<PopupMenu>,
) -> PopupMenu {
	let (view, info, folder, ix) = (target.view, target.info, target.folder, target.ix);
	let groups = target.groups.clone();
	let (mover, adder) = (view.clone(), view.clone());
	let move_id = info.id.clone();
	let menu = menu
		.submenu(t!("lib.move_to_group"), window, cx, move |mut sub, _, _| {
			let options = std::iter::once((None, t!("lib.no_group").into_owned())).chain(
				groups
					.iter()
					.map(|(id, name)| (Some(id.clone()), name.clone())),
			);
			for (group, name) in options {
				let (mover, id) = (mover.clone(), move_id.clone());
				sub = sub.item(PopupMenuItem::new(name).on_click(move |_, _, cx| {
					let (id, group) = (id.clone(), group.clone());
					let _ = mover.update(cx, |this, cx| {
						this.act(Action::MoveToGroup { id, group }, cx)
					});
				}));
			}
			sub
		})
		.item(
			PopupMenuItem::new(t!("lib.separator_above")).on_click(move |_, window, cx| {
				let _ = adder.update(cx, |this, cx| this.add_separator(Some(ix), window, cx));
			}),
		)
		.separator();
	let (rename, find, link, remove) = (view.clone(), view.clone(), view.clone(), view.clone());
	let (a, b, c) = (info.clone(), info.clone(), info.clone());
	let id = info.id.clone();
	let folder = folder.map(std::path::Path::to_path_buf);
	let menu = match &info.source {
		Some(Source::Link { url, pick }) => {
			let (update, other, open) = (view.clone(), view.clone(), url.clone());
			let (url, again, pick) = (url.clone(), url.clone(), pick.clone());
			let menu = menu.item(
				PopupMenuItem::new(t!("lib.menu_update_link"))
					.icon(Icon::new(IconName::Download))
					.on_click(move |_, _, cx| {
						let (url, pick) = (url.clone(), pick.clone());
						let _ = update.update(cx, |this, cx| {
							this.model.update(cx, |m, _| m.install_link(url, pick));
						});
					}),
			);
			// Only pages with several files remember a pick.
			let menu = if info_has_pick(info) {
				menu.item(PopupMenuItem::new(t!("lib.menu_other_file")).on_click(
					move |_, _, cx| {
						let url = again.clone();
						let _ = other.update(cx, |this, cx| {
							this.model.update(cx, |m, _| m.install_link(url, None));
						});
					},
				))
			} else {
				menu
			};
			menu.item(
				PopupMenuItem::new(t!("lib.menu_open_link")).on_click(move |_, _, cx| {
					cx.open_url(&open);
				}),
			)
			.separator()
		}
		_ => menu,
	};
	menu.item(
		PopupMenuItem::new(t!("lib.menu_open"))
			.icon(Icon::new(IconName::FolderOpen))
			.on_click(move |_, _, _| {
				if let Some(folder) = &folder {
					widgets::open_with_desktop(folder);
				}
			}),
	)
	.item(
		PopupMenuItem::new(t!("lib.menu_rename")).on_click(move |_, window, cx| {
			let _ = rename.update(cx, |this, cx| this.rename(&a, window, cx));
		}),
	)
	.item(
		PopupMenuItem::new(t!("lib.menu_identify")).on_click(move |_, _, cx| {
			let id = id.clone();
			let _ = find.update(cx, |this, cx| this.identify(Some(vec![id]), cx));
		}),
	)
	.item(
		PopupMenuItem::new(t!("lib.menu_link")).on_click(move |_, window, cx| {
			let _ = link.update(cx, |this, cx| this.link(&b, window, cx));
		}),
	)
	.separator()
	.item(
		PopupMenuItem::new(t!("lib.menu_remove"))
			.icon(Icon::new(IconName::Trash))
			.on_click(move |_, window, cx| {
				let _ = remove.update(cx, |this, cx| this.confirm_remove(&c, window, cx));
			}),
	)
}

fn info_has_pick(info: &ModInfo) -> bool {
	matches!(&info.source, Some(Source::Link { pick: Some(_), .. }))
}

fn source_label(source: Option<&Source>) -> Option<String> {
	match source? {
		Source::Curseforge { .. } => Some("CurseForge".into()),
		Source::Link { url, .. } => Some(
			s4mm_core::links::host_of(url)
				.map(s4mm_core::links::Host::label)
				.filter(|l| !l.is_empty())
				.map_or_else(|| t!("lib.tag_link").into_owned(), str::to_owned),
		),
	}
}

fn tag(text: String, cx: &App) -> Div {
	let theme = cx.theme();
	div()
		.flex_shrink_0()
		.px_1p5()
		.rounded(theme.radius)
		.bg(theme.muted)
		.text_xs()
		.text_color(theme.muted_foreground)
		.child(text)
}

impl Render for LibraryPanel {
	fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
		let Some(library) = self.model.read(cx).library.clone() else {
			return div().into_any_element();
		};
		let filter = widgets::text(&self.filter, cx).to_lowercase();
		let count = library.mods.len();
		let enabled = library
			.mods
			.iter()
			.filter(|m| m.enabled && !m.separator)
			.count();
		let total = library.mods.iter().filter(|m| !m.separator).count();
		let root = library.root.clone();
		let view = cx.entity().downgrade();
		let has_sources = library.mods.iter().any(|m| m.source.is_some());
		let updates = library
			.mods
			.iter()
			.filter(|m| {
				matches!(
					self.pending(m),
					Some(Pending::Version(_) | Pending::Curseforge(_))
				)
			})
			.count();
		let toolbar = h_flex()
			.gap_2()
			.child(div().w(px(280.)).child(Input::new(&self.filter).small()))
			.child(div().flex_1().child(hint(
				t!("lib.summary", enabled = enabled, count = total).into_owned(),
				cx,
			)))
			.when(has_sources, |this| {
				this.child(
					Button::new("lib-check")
						.icon(Icon::new(IconName::RefreshCw))
						.label(t!("lib.check_updates"))
						.small()
						.outline()
						.loading(self.checking.is_some())
						.disabled(self.checking.is_some())
						.on_click(cx.listener(|this, _, _, cx| this.check_links(cx))),
				)
			})
			.when(updates > 0, |this| {
				this.child(
					Button::new("lib-update-all")
						.icon(Icon::new(IconName::Download))
						.label(t!("lib.update_all", n = updates))
						.small()
						.primary()
						.on_click(cx.listener(|this, _, _, cx| this.update_all(cx))),
				)
			})
			.child(
				Button::new("lib-more")
					.icon(Icon::new(IconName::Ellipsis))
					.small()
					.ghost()
					.dropdown_menu(move |menu, _, _| {
						let root = root.clone();
						let view = view.clone();
						let find = view.clone();
						let add = view.clone();
						let sort = view.clone();
						menu.item(
							PopupMenuItem::new(t!("lib.separator_new"))
								.icon(Icon::new(IconName::Plus))
								.on_click(move |_, window, cx| {
									let _ = add.update(cx, |this, cx| {
										this.add_separator(None, window, cx)
									});
								}),
						)
						.item(PopupMenuItem::new(t!("lib.sort_all")).on_click(
							move |_, window, cx| {
								let _ =
									sort.update(cx, |this, cx| this.confirm_sort(None, window, cx));
							},
						))
						.separator()
						.item(
							PopupMenuItem::new(t!("lib.identify_all"))
								.icon(Icon::new(IconName::Search))
								.on_click(move |_, _, cx| {
									let _ = find.update(cx, |this, cx| this.identify(None, cx));
								}),
						)
						.item(
							PopupMenuItem::new(t!("lib.open_storage"))
								.icon(Icon::new(IconName::FolderOpen))
								.on_click(move |_, _, _| widgets::open_with_desktop(&root)),
						)
						.separator()
						.item(
							PopupMenuItem::new(t!("lib.undo_menu")).on_click(
								move |_, window, cx| {
									let _ =
										view.update(cx, |this, cx| this.confirm_undo(window, cx));
								},
							),
						)
					}),
			);
		// Problems the folder scan found, counted per mod that laid out the file.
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
		let outside = self.model.read(cx).outside_files().len();
		let groups: Rc<Vec<(String, String)>> = Rc::new(
			library
				.mods
				.iter()
				.filter(|m| m.separator)
				.map(|m| (m.id.clone(), m.name.clone()))
				.collect(),
		);
		let mut list = v_flex();
		let mut number = 0;
		let mut folded = false;
		for (ix, info) in library.mods.iter().enumerate() {
			if info.separator {
				// Searching shows matches from every group, so headings would only get in the way.
				if filter.is_empty() {
					let members: Vec<&ModInfo> = library.mods[ix + 1..]
						.iter()
						.take_while(|m| !m.separator)
						.collect();
					let on = members.iter().filter(|m| m.enabled).count();
					list = list.child(self.separator_row(ix, count, info, (on, members.len()), cx));
				}
				folded = info.collapsed;
				continue;
			}
			number += 1;
			if (filter.is_empty() && folded)
				|| (!filter.is_empty() && !info.name.to_lowercase().contains(&filter))
			{
				continue;
			}
			let n = problems.get(&info.id).copied().unwrap_or(0);
			list = list.child(self.row(ix, number, count, info, n, &groups, cx));
		}
		// Dropping below the last row puts the mod or group at the end.
		list = list.child(
			div()
				.id("lib-drop-end")
				.h(px(28.))
				.flex_shrink_0()
				.drag_over::<Dragged>(drop_line)
				.on_drop(cx.listener(move |this, dragged: &Dragged, _, cx| {
					this.drop_on(dragged, count, false, cx);
				})),
		);
		if outside > 0 {
			list = list.child(self.outside_row(outside, cx));
		}
		v_flex()
			.size_full()
			.gap_2()
			.child(toolbar)
			.children(self.suggestions_panel(cx))
			.when(self.identifying.is_some(), |this| {
				this.child(hint(t!("lib.identifying"), cx))
			})
			.child(hint(t!("lib.order_hint"), cx))
			.child(
				div()
					.flex_1()
					.min_h_0()
					.rounded(cx.theme().radius)
					.border_1()
					.border_color(cx.theme().border)
					.child(list.size_full().overflow_y_scrollbar()),
			)
			.into_any_element()
	}
}
