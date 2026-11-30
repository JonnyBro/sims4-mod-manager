//! The mods of the library in their order, with switches and a menu each.

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::menu::{DropdownMenu, PopupMenuItem};
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::{ActiveTheme, Disableable, Icon, Sizable, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use rust_i18n::t;
use s4mm_core::library::{Action, ModInfo};

use crate::model::Model;
use crate::theme::Mono;
use crate::widgets::{self, format_date, format_size, hint};

pub struct LibraryPanel {
	model: Entity<Model>,
	filter: Entity<InputState>,
	/// The field of the rename and link dialogs.
	dialog_input: Entity<InputState>,
	_subscriptions: Vec<Subscription>,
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
		];
		Self {
			model,
			filter,
			dialog_input,
			_subscriptions: subscriptions,
		}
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
				if text.is_empty() {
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

	fn row(&self, ix: usize, count: usize, info: &ModInfo, cx: &mut Context<Self>) -> AnyElement {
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
		h_flex()
			.gap_2()
			.px_2()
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
					.child((ix + 1).to_string()),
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
					.when(info.source.is_some(), |this| {
						this.child(tag("CurseForge".into(), cx))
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
					}),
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
					.dropdown_menu(move |menu, _, _| {
						let (rename, link, remove) = (view.clone(), view.clone(), view.clone());
						let (a, b, c) = (menu_info.clone(), menu_info.clone(), menu_info.clone());
						let folder = folder.clone();
						menu.item(
							PopupMenuItem::new(t!("lib.menu_open"))
								.icon(Icon::new(IconName::FolderOpen))
								.on_click(move |_, _, _| {
									if let Some(folder) = &folder {
										widgets::open_with_desktop(folder);
									}
								}),
						)
						.item(PopupMenuItem::new(t!("lib.menu_rename")).on_click(
							move |_, window, cx| {
								let _ = rename.update(cx, |this, cx| this.rename(&a, window, cx));
							},
						))
						.item(PopupMenuItem::new(t!("lib.menu_link")).on_click(
							move |_, window, cx| {
								let _ = link.update(cx, |this, cx| this.link(&b, window, cx));
							},
						))
						.separator()
						.item(
							PopupMenuItem::new(t!("lib.menu_remove"))
								.icon(Icon::new(IconName::Trash))
								.on_click(move |_, window, cx| {
									let _ = remove
										.update(cx, |this, cx| this.confirm_remove(&c, window, cx));
								}),
						)
					}),
			)
			.into_any_element()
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
		let enabled = library.mods.iter().filter(|m| m.enabled).count();
		let root = library.root.clone();
		let view = cx.entity().downgrade();
		let toolbar = h_flex()
			.gap_2()
			.child(div().w(px(280.)).child(Input::new(&self.filter).small()))
			.child(div().flex_1().child(hint(
				t!("lib.summary", enabled = enabled, count = count).into_owned(),
				cx,
			)))
			.child(
				Button::new("lib-more")
					.icon(Icon::new(IconName::Ellipsis))
					.small()
					.ghost()
					.dropdown_menu(move |menu, _, _| {
						let root = root.clone();
						let view = view.clone();
						menu.item(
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
		let mut list = v_flex();
		for (ix, info) in library.mods.iter().enumerate() {
			if !filter.is_empty() && !info.name.to_lowercase().contains(&filter) {
				continue;
			}
			list = list.child(self.row(ix, count, info, cx));
		}
		v_flex()
			.size_full()
			.gap_2()
			.child(toolbar)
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
