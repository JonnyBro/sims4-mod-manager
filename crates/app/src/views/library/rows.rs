//! The rows of the mod list, and moving them by dragging.

use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::menu::{ContextMenuExt, DropdownMenu};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{ActiveTheme, Disableable, Icon, Sizable, h_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use jonny_rust_ui::badge::{Badge, Tone};
use jonny_rust_ui::table::{table_head, table_row};
use rust_i18n::t;
use s4mm_core::installed::Source;
use s4mm_core::library::{Action, ModInfo, Snapshot};

use super::menus::{MenuTarget, bulk_menu, mod_menu, separator_menu};
use super::{LibraryPanel, Pending};
use crate::model::OUTSIDE;
use crate::widgets::{self, format_date, format_size};

/// What a row carries while it is dragged.
#[derive(Clone)]
struct Dragged {
	id: String,
	name: String,
	/// Its place in the order when the drag started.
	from: usize,
	separator: bool,
	/// A separator that takes its group's mods along.
	locked: bool,
	/// Picked mods dragged together; empty for one row.
	ids: Vec<String>,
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
	let name = if dragged.ids.is_empty() {
		dragged.name.clone()
	} else {
		t!("lib.n_mods", n = dragged.ids.len()).into_owned()
	};
	cx.new(|_| DragPreview(name))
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

/// One line of the list; all of them are equally tall.
#[derive(Clone, Copy)]
pub(super) enum Line {
	Separator {
		ix: usize,
		/// Mods in the group, how many are on, and the number of the first one.
		members: usize,
		on: usize,
		first: usize,
	},
	Mod {
		ix: usize,
		number: usize,
		problems: usize,
	},
	/// Dropping here puts the mod or group at the end.
	End,
	/// Files in Mods that no library mod owns.
	Outside(usize),
}

/// What the rows need besides their line.
#[derive(Clone)]
pub(super) struct Rows {
	pub library: Arc<Snapshot>,
	pub lines: Rc<Vec<Line>>,
	/// Separators as `(id, name)`, for "Move to group".
	pub groups: Rc<Vec<(String, String)>>,
	pub columns: Columns,
	pub height: Pixels,
}

/// Columns that fit; the rest of them can be seen in the Mod tab.
#[derive(Clone, Copy)]
pub(super) struct Columns {
	source: bool,
	version: bool,
	files: bool,
	size: bool,
	added: bool,
}

const ON: f32 = 1.25;
const NUMBER: f32 = 2.25;
const NAME: f32 = 11.;
const SOURCE: f32 = 5.5;
const VERSION: f32 = 5.5;
const FILES: f32 = 3.25;
const SIZE: f32 = 4.5;
const ADDED: f32 = 5.;
const STATE: f32 = 10.5;
const GAP: f32 = 0.5;
/// Room for the scrollbar, so the menu button is not under it.
const RIGHT: f32 = 1.;

impl Columns {
	pub fn fit(width: Pixels, window: &Window) -> Self {
		// The frame's margins and the row's paddings.
		let around = 2.5 + 0.75 + RIGHT;
		let mut left = width / window.rem_size() - around - ON - NUMBER - NAME - STATE - 3. * GAP;
		let mut take = |column: f32| {
			left -= column + GAP;
			left >= 0.
		};
		Self {
			version: take(VERSION),
			source: take(SOURCE),
			files: take(FILES),
			size: take(SIZE),
			added: take(ADDED),
		}
	}
}

fn cell(width: f32) -> Div {
	div().w(rems(width)).flex_shrink_0().truncate()
}

pub(super) fn head(columns: Columns, cx: &App) -> Div {
	let right = |width: f32, label: String| cell(width).text_right().child(label);
	table_head(cx)
		.pl_3()
		.pr(rems(RIGHT))
		.gap_2()
		.child(cell(ON))
		.child(right(NUMBER, "#".to_owned()))
		.child(
			div()
				.flex_1()
				.min_w_0()
				.truncate()
				.child(t!("mods.col_owner").into_owned()),
		)
		.when(columns.source, |head| {
			head.child(cell(SOURCE).child(t!("details.source").into_owned()))
		})
		.when(columns.version, |head| {
			head.child(cell(VERSION).child(t!("details.version").into_owned()))
		})
		.when(columns.files, |head| {
			head.child(right(FILES, t!("mods.col_files").into_owned()))
		})
		.when(columns.size, |head| {
			head.child(right(SIZE, t!("mods.col_size").into_owned()))
		})
		.when(columns.added, |head| {
			head.child(cell(ADDED).child(t!("details.added").into_owned()))
		})
		.child(cell(STATE).child(t!("details.state").into_owned()))
}

/// Something worth knowing about a mod: the first one is a badge, the rest are icons.
struct Mark {
	tone: Tone,
	hollow: bool,
	icon: IconName,
	text: String,
	tip: String,
	/// A click takes the update.
	update: bool,
}

impl LibraryPanel {
	pub(super) fn line(&self, at: usize, rows: &Rows, cx: &mut Context<Self>) -> AnyElement {
		match rows.lines[at] {
			Line::Separator {
				ix,
				members,
				on,
				first,
			} => self.separator_row(ix, (on, members, first), rows, cx),
			Line::Mod {
				ix,
				number,
				problems,
			} => self.mod_row(ix, number, problems, rows, cx),
			Line::End => {
				let count = rows.library.mods.len();
				table_row("lib-drop-end", rows.height, true, cx)
					.bg(cx.theme().transparent)
					.drag_over::<Dragged>(drop_line)
					.on_drop(cx.listener(move |this, dragged: &Dragged, _, cx| {
						this.drop_on(dragged, count, false, cx);
					}))
					.into_any_element()
			}
			Line::Outside(files) => self.outside_row(files, rows, cx),
		}
	}

	fn marks(&self, info: &ModInfo, problems: usize) -> Vec<Mark> {
		let mut out = Vec::new();
		match self.pending(info) {
			Some(Pending::Failed(error)) => out.push(Mark {
				tone: Tone::Warning,
				hollow: true,
				icon: IconName::CircleAlert,
				text: t!("lib.check_failed").into_owned(),
				tip: error,
				update: false,
			}),
			Some(Pending::Choose) => out.push(Mark {
				tone: Tone::Accent,
				hollow: false,
				icon: IconName::Download,
				text: t!("lib.state_pick").into_owned(),
				tip: t!("lib.update_pick").into_owned(),
				update: true,
			}),
			Some(pending) => {
				let version = match &pending {
					Pending::Version(version) => version.clone(),
					Pending::Curseforge(item) => item
						.main_file()
						.map(|f| f.display_name.clone())
						.unwrap_or_default(),
					_ => String::new(),
				};
				out.push(Mark {
					tone: Tone::Accent,
					hollow: false,
					icon: IconName::Download,
					text: t!(
						"lib.state_update",
						version = widgets::shorten_middle(&version, 12)
					)
					.into_owned(),
					tip: t!("lib.update_to", version = version).into_owned(),
					update: true,
				});
			}
			None => {}
		}
		if !info.enabled {
			out.push(Mark {
				tone: Tone::Muted,
				hollow: true,
				icon: IconName::EyeOff,
				text: t!("details.off").into_owned(),
				tip: t!("lib.state_off_tip").into_owned(),
				update: false,
			});
		}
		if problems > 0 {
			out.push(Mark {
				tone: Tone::Danger,
				hollow: false,
				icon: IconName::TriangleAlert,
				text: t!("lib.state_problems", n = problems).into_owned(),
				tip: t!("lib.flag_problems", n = problems).into_owned(),
				update: false,
			});
		}
		let (wins, losses) = (info.wins(), info.losses());
		if losses > 0 {
			out.push(Mark {
				tone: Tone::Warning,
				hollow: true,
				icon: IconName::ArrowDown,
				text: t!("details.folder_hidden", n = losses).into_owned(),
				tip: t!("lib.flag_losses", n = losses).into_owned(),
				update: false,
			});
		}
		if wins > 0 {
			out.push(Mark {
				tone: Tone::Success,
				hollow: false,
				icon: IconName::ArrowUp,
				text: t!("details.folder_hides", n = wins).into_owned(),
				tip: t!("lib.flag_wins", n = wins).into_owned(),
				update: false,
			});
		}
		if info.disabled_files > 0 {
			out.push(Mark {
				tone: Tone::Muted,
				hollow: true,
				icon: IconName::EyeOff,
				text: t!("mods.tag_some_off", n = info.disabled_files).into_owned(),
				tip: t!("lib.flag_some_off", n = info.disabled_files).into_owned(),
				update: false,
			});
		}
		out
	}

	fn state_cell(
		&self,
		ix: usize,
		info: &ModInfo,
		marks: Vec<Mark>,
		cx: &mut Context<Self>,
	) -> Div {
		let mut row = h_flex()
			.w(rems(STATE))
			.flex_shrink_0()
			.gap_1()
			.overflow_hidden();
		for (n, mark) in marks.into_iter().enumerate() {
			let tip = mark.tip;
			let item = div()
				.id(("lib-state", ix * 8 + n))
				.flex_shrink_0()
				.map(|this| match n {
					0 => {
						let badge = Badge::new(mark.tone, mark.text);
						this.child(if mark.hollow { badge.hollow() } else { badge })
					}
					_ => this.child(Icon::new(mark.icon).small().text_color(mark.tone.color(cx))),
				})
				.tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx));
			row = row.child(if mark.update {
				let info = info.clone();
				item.cursor_pointer()
					.on_click(cx.listener(move |this, _, _, cx| {
						cx.stop_propagation();
						this.update_from_source(&info, cx);
					}))
					.into_any_element()
			} else {
				item.into_any_element()
			});
		}
		row
	}

	fn outside_row(&self, files: usize, rows: &Rows, cx: &mut Context<Self>) -> AnyElement {
		let muted = cx.theme().muted_foreground;
		let selected = self.model.read(cx).selected_mod.as_deref() == Some(OUTSIDE);
		table_row("lib-outside", rows.height, selected, cx)
			.pl_3()
			.pr(rems(RIGHT))
			.gap_2()
			.cursor_pointer()
			.on_click(cx.listener(|this, _, _, cx| {
				this.model
					.update(cx, |m, cx| m.select_mod(Some(OUTSIDE.to_owned()), true, cx));
			}))
			.child(cell(ON))
			.child(cell(NUMBER))
			.child(
				div()
					.flex_1()
					.min_w_0()
					.truncate()
					.italic()
					.text_color(muted)
					.child(t!("lib.outside").into_owned()),
			)
			.child(
				div()
					.flex_shrink_0()
					.text_color(muted)
					.child(t!("details.n_files", n = files).into_owned()),
			)
			.into_any_element()
	}

	/// Up, down and the menu, on the selected row only.
	fn row_actions(
		&self,
		ix: usize,
		info: &ModInfo,
		folder: PathBuf,
		rows: &Rows,
		cx: &mut Context<Self>,
	) -> Div {
		let count = rows.library.mods.len();
		let step = |id: &'static str, icon: IconName, tip: String, to: Option<usize>| {
			let mod_id = info.id.clone();
			Button::new((id, ix))
				.icon(Icon::new(icon))
				.xsmall()
				.ghost()
				.tooltip(tip)
				.disabled(to.is_none())
				.on_click(cx.listener(move |this, _, _, cx| {
					cx.stop_propagation();
					let id = mod_id.clone();
					let index = to.unwrap_or_default();
					this.act(Action::MoveTo { id, index }, cx);
				}))
		};
		let up = step(
			"lib-up",
			IconName::ArrowUp,
			t!("lib.move_up").into_owned(),
			ix.checked_sub(1),
		);
		let down = step(
			"lib-down",
			IconName::ArrowDown,
			t!("lib.move_down").into_owned(),
			(ix + 1 < count).then_some(ix + 1),
		);
		let (view, info, groups) = (cx.entity().downgrade(), info.clone(), rows.groups.clone());
		h_flex().flex_shrink_0().child(up).child(down).child(
			Button::new(("lib-menu", ix))
				.icon(Icon::new(IconName::Ellipsis))
				.xsmall()
				.ghost()
				.dropdown_menu(move |menu, window, cx| {
					let target = MenuTarget {
						view: &view,
						info: &info,
						folder: &folder,
						groups: &groups,
						ix,
					};
					mod_menu(menu, &target, window, cx)
				}),
		)
	}

	fn mod_row(
		&self,
		ix: usize,
		number: usize,
		problems: usize,
		rows: &Rows,
		cx: &mut Context<Self>,
	) -> AnyElement {
		let info = &rows.library.mods[ix];
		let columns = rows.columns;
		let selected = self.model.read(cx).selected_mod.as_deref() == Some(info.id.as_str());
		let picked = self.picked.contains(&info.id);
		// A right click or drag on a picked row acts on every picked mod.
		let multi = picked && self.block.len() > 1;
		let theme = cx.theme().clone();
		let muted = theme.muted_foreground;
		let folder = rows.library.root.join("mods").join(&info.id);
		let (select_id, toggle_id) = (info.id.clone(), info.id.clone());
		let dragged = Dragged {
			id: info.id.clone(),
			name: info.name.clone(),
			from: ix,
			separator: false,
			locked: false,
			ids: if multi {
				self.block.to_vec()
			} else {
				Vec::new()
			},
		};
		let actions = selected.then(|| self.row_actions(ix, info, folder.clone(), rows, cx));
		let marks = self.marks(info, problems);
		let state = self.state_cell(ix, info, marks, cx);
		let (view, menu_info, groups) =
			(cx.entity().downgrade(), info.clone(), rows.groups.clone());
		table_row(("lib-row", ix), rows.height, selected || picked, cx)
			.pl_3()
			.pr(rems(RIGHT))
			.gap_2()
			.cursor_pointer()
			// Some of its files lose to mods below.
			.when(
				info.enabled && info.losses() > 0 && !selected && !picked,
				|row| row.bg(theme.warning.opacity(0.06)),
			)
			.on_drag(dragged, drag_preview)
			.drag_over::<Dragged>(drop_line)
			.on_drop(cx.listener(move |this, dragged: &Dragged, _, cx| {
				this.drop_on(dragged, ix, false, cx);
			}))
			.on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
				this.click(&select_id, event.modifiers(), window, cx);
			}))
			.child(
				cell(ON).child(
					Checkbox::new(("lib-on", ix))
						.checked(info.enabled)
						.on_click(cx.listener(move |this, checked: &bool, _, cx| {
							let (id, enabled) = (toggle_id.clone(), *checked);
							this.act(Action::SetEnabled { id, enabled }, cx);
						})),
				),
			)
			.child(
				cell(NUMBER)
					.text_right()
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
							.flex_1()
							.min_w_0()
							.truncate()
							.when(!info.enabled, |this| this.text_color(muted))
							.child(info.name.clone()),
					)
					.children(actions),
			)
			.when(columns.source, |row| {
				let source = source_label(info.source.as_ref()).unwrap_or_default();
				row.child(cell(SOURCE).text_color(muted).child(source))
			})
			.when(columns.version, |row| {
				row.child(cell(VERSION).text_color(muted).child(info.version.clone()))
			})
			.when(columns.files, |row| {
				row.child(cell(FILES).text_right().child(info.files.to_string()))
			})
			.when(columns.size, |row| {
				row.child(cell(SIZE).text_right().child(format_size(info.size)))
			})
			.when(columns.added, |row| {
				row.child(cell(ADDED).text_color(muted).child(format_date(info.added)))
			})
			.child(state)
			.context_menu(move |menu, window, cx| {
				if multi {
					return bulk_menu(menu, &view, &groups, window, cx);
				}
				let target = MenuTarget {
					view: &view,
					info: &menu_info,
					folder: &folder,
					groups: &groups,
					ix,
				};
				mod_menu(menu, &target, window, cx)
			})
			.into_any_element()
	}

	/// A heading in the order with its group's count; folding hides the mods under it.
	fn separator_row(
		&self,
		ix: usize,
		(on, members, first): (usize, usize, usize),
		rows: &Rows,
		cx: &mut Context<Self>,
	) -> AnyElement {
		let info = &rows.library.mods[ix];
		let count = rows.library.mods.len();
		let theme = cx.theme().clone();
		let view = cx.entity().downgrade();
		let (lock_id, fold_id) = (info.id.clone(), info.id.clone());
		let (locked, collapsed) = (info.locked, info.collapsed);
		let menu_info = info.clone();
		let dragged = Dragged {
			id: info.id.clone(),
			name: info.name.clone(),
			from: ix,
			separator: true,
			locked,
			ids: Vec::new(),
		};
		let button_menu = {
			let (view, info) = (view.clone(), menu_info.clone());
			Button::new(("lib-sep-menu", ix))
				.icon(Icon::new(IconName::Ellipsis))
				.xsmall()
				.ghost()
				.dropdown_menu(move |menu, _, _| separator_menu(menu, &view, &info, ix, count))
		};
		let lock = Button::new(("lib-sep-lock", ix))
			.icon(Icon::new(if locked {
				IconName::Lock
			} else {
				IconName::LockOpen
			}))
			.xsmall()
			.ghost()
			.when(locked, |this| this.text_color(theme.warning))
			.tooltip(if locked {
				t!("lib.unlock_tip")
			} else {
				t!("lib.lock_tip")
			})
			.on_click(cx.listener(move |this, _, _, cx| {
				let (id, locked) = (lock_id.clone(), !locked);
				this.act(Action::SetLocked { id, locked }, cx);
			}));
		table_row(("lib-separator", ix), rows.height, true, cx)
			.bg(theme.muted.opacity(0.6))
			.pl_3()
			.pr(rems(RIGHT))
			.gap_2()
			.on_drag(dragged, drag_preview)
			.drag_over::<Dragged>(separator_drop)
			.on_drop(cx.listener(move |this, dragged: &Dragged, _, cx| {
				this.drop_on(dragged, ix, true, cx);
			}))
			// Only the heading folds; the buttons beside it must not.
			.child(
				h_flex()
					.id(("lib-sep-fold", ix))
					.h_full()
					.flex_1()
					.min_w_0()
					.gap_2()
					.cursor_pointer()
					.on_click(cx.listener(move |this, _, _, cx| {
						let (id, collapsed) = (fold_id.clone(), !collapsed);
						this.act(Action::SetCollapsed { id, collapsed }, cx);
					}))
					.child(
						Icon::new(if collapsed {
							IconName::ChevronRight
						} else {
							IconName::ChevronDown
						})
						.small()
						.flex_shrink_0()
						.text_color(theme.muted_foreground),
					)
					.child(
						div()
							.min_w_0()
							.truncate()
							.font_weight(FontWeight::SEMIBOLD)
							.child(info.name.clone()),
					)
					.child(
						div()
							.flex_shrink_0()
							.text_color(theme.muted_foreground)
							.child(format!("{on}/{members}")),
					),
			)
			// The mods' numbers, so a folded group still shows where it sits.
			.when(members > 0, |this| {
				this.child(
					div()
						.flex_shrink_0()
						.text_color(theme.muted_foreground)
						.child(format!("{first} - {}", first + members - 1)),
				)
			})
			.child(lock)
			.child(button_menu)
			.context_menu(move |menu, _, _| separator_menu(menu, &view, &menu_info, ix, count))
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
		let action = if !dragged.ids.is_empty() {
			if !onto_separator
				&& mods
					.get(target)
					.is_some_and(|m| dragged.ids.contains(&m.id))
			{
				return;
			}
			let slot = if onto_separator { target + 1 } else { target };
			Action::MoveManyTo {
				ids: dragged.ids.clone(),
				slot,
			}
		} else if dragged.separator && dragged.locked {
			// A locked group lands before the row it is dropped on. Dragged down onto a
			// heading it goes after that whole group: just above the heading is where it is.
			let slot = if onto_separator && target > dragged.from && target < mods.len() {
				mods[target + 1..]
					.iter()
					.position(|m| m.separator)
					.map_or(mods.len(), |p| target + 1 + p)
			} else {
				target.min(mods.len())
			};
			Action::MoveGroupTo {
				id: dragged.id.clone(),
				slot,
			}
		} else {
			// A mod dropped on a heading becomes the first of its group; a heading on its
			// own just goes above the row, and the mods below it become its group.
			let slot = if onto_separator && !dragged.separator {
				target + 1
			} else {
				target
			};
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
