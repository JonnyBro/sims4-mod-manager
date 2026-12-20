//! What lies between the top bar and the status bar: the mod list with the tabs beside it,
//! or the settings.

use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::base::{ResizeHandleRenderer, ResizeHandleState, h_resizable};
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::resizable::{ResizableState, resizable_panel};
use gpui_kit::component::tab::{Tab, TabBar};
use gpui_kit::component::{ActiveTheme, Icon, Sizable, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use jonny_rust_ui::shell::pane;
use jonny_rust_ui::theme;
use rust_i18n::t;
use s4mm_core::maintenance::Action as GameAction;

use super::menu_bar::importable;
use super::top_bar::run;
use super::{MenuAction, Shell};
use crate::model::Mods;
use crate::ui_state::SideTab;
use crate::views::{banners::banners, conflicts, settings::pick_game_folder};
use crate::widgets::{empty_state, hint};

const MIN_LIST: f32 = 360.;
const MIN_SIDE: f32 = 320.;

impl Shell {
	pub(super) fn content(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
		let area = div().flex_1().min_h_0().w_full().px_2().pt_2();
		if self.settings_open {
			let settings = self.settings_pane(cx);
			return area.child(pane(settings, cx)).into_any_element();
		}
		let list = self.list_pane(cx);
		let list = pane(list, cx);
		if self.model.read(cx).ui.side_hidden {
			return area.child(list).into_any_element();
		}
		let side = self.side_pane(cx);
		let side = pane(side, cx);
		let width = window.viewport_size().width - window.rem_size();
		// A narrow window at a big scale has no room for both minimums.
		let scale = theme::scale(cx).min(width / px(MIN_LIST + MIN_SIDE));
		let split = self.model.read(cx).ui.split.clamp(0.2, 0.8);
		let model = self.model.clone();
		area.child(
			h_resizable("panes")
				.with_state(&self.panes)
				.with_handle_appearance(handle())
				.child(
					resizable_panel()
						.size(width * split)
						.size_range(px(MIN_LIST * scale)..Pixels::MAX)
						.pr_1()
						.child(list),
				)
				.child(
					resizable_panel()
						.size(width * (1. - split))
						.size_range(px(MIN_SIDE * scale)..Pixels::MAX)
						.pl_1()
						.child(side),
				)
				.on_resize(move |state, _, cx| {
					if let Some(split) = share(state.read(cx)) {
						model.update(cx, |m, _| {
							m.ui.split = split;
							m.save_ui();
						});
					}
				}),
		)
		.into_any_element()
	}

	fn settings_pane(&self, cx: &mut Context<Self>) -> Div {
		v_flex()
			.size_full()
			.child(
				h_flex().flex_shrink_0().px_5().pt_4().child(
					Button::new("settings-back")
						.icon(Icon::new(IconName::ArrowLeft))
						.label(t!("settings.back"))
						.small()
						.outline()
						.on_click(cx.listener(|this, _, _, cx| this.show_settings(false, cx))),
				),
			)
			.child(div().flex_1().min_h_0().child(self.settings.clone()))
	}

	fn list_pane(&self, cx: &mut Context<Self>) -> Div {
		let model = self.model.read(cx);
		let body = if model.game.is_none() {
			self.no_game(cx)
		} else if model.library.is_some() {
			self.library.clone().into_any_element()
		} else if importable(model) {
			prompt(t!("lib.import_hint").into_owned(), cx)
				.child(
					Button::new("lib-import")
						.label(t!("lib.import"))
						.small()
						.primary()
						.on_click(run(MenuAction::ImportLibrary)),
				)
				.into_any_element()
		} else {
			match &model.mods {
				Mods::Failed(error) => empty_state(error.clone(), cx),
				Mods::Ready(_) if model.library_loaded => empty_state(t!("mods.empty"), cx),
				_ => empty_state(t!("mods.scanning"), cx),
			}
		};
		v_flex()
			.size_full()
			.children(banners(&self.model, cx))
			.child(div().flex_1().min_h_0().child(body))
	}

	fn no_game(&self, cx: &mut Context<Self>) -> AnyElement {
		if !self.model.read(cx).games_loaded {
			return empty_state(t!("game.loading"), cx);
		}
		prompt(t!("set.game_hint").into_owned(), cx)
			.child(
				h_flex()
					.gap_2()
					.child(
						Button::new("no-game-add")
							.label(t!("set.game_add"))
							.small()
							.primary()
							.on_click(cx.listener(|this, _, window, cx| {
								pick_game_folder(&this.model, window, cx);
							})),
					)
					.child(
						Button::new("no-game-rescan")
							.label(t!("set.game_rescan"))
							.small()
							.outline()
							.on_click(cx.listener(|this, _, _, cx| {
								this.model.read(cx).send(s4mm_core::Command::RefreshGames);
							})),
					),
			)
			.into_any_element()
	}

	fn side_pane(&self, cx: &mut Context<Self>) -> Div {
		let model = self.model.read(cx);
		let tab = model.side_tab();
		let body = match tab {
			// The site can be browsed without a game.
			SideTab::CurseForge => self.curseforge.clone().into_any_element(),
			_ if model.game.is_none() => empty_state(
				if model.games_loaded {
					t!("mods.no_game")
				} else {
					t!("game.loading")
				},
				cx,
			),
			SideTab::Mod => self.details.clone().into_any_element(),
			SideTab::Folder => self.folder.clone().into_any_element(),
			SideTab::Conflicts => self.conflicts.clone().into_any_element(),
			SideTab::Game => self.game.clone().into_any_element(),
		};
		v_flex()
			.size_full()
			.child(self.side_tabs(tab, cx))
			.child(div().flex_1().min_h_0().child(body))
	}

	fn side_tabs(&self, active: SideTab, cx: &mut Context<Self>) -> Div {
		let model = self.model.read(cx);
		let no_mods = model.library_loaded && model.library.is_none();
		let conflicts = conflicts::count(model);
		let (scanning, has_game) = (model.scanning, model.game.is_some());
		let tabs = SideTab::ALL.map(|tab| {
			let label = match tab {
				SideTab::Mod => t!("lib.tab_mod"),
				SideTab::Folder => t!("lib.tab_folder"),
				SideTab::Conflicts if conflicts > 0 => t!("conflicts.tab", n = conflicts),
				SideTab::Conflicts => t!("page.conflicts"),
				SideTab::CurseForge => "CurseForge".into(),
				SideTab::Game => t!("page.game"),
			};
			// Segmented tabs look the same when disabled.
			let off = tab == SideTab::Mod && no_mods;
			Tab::new()
				.label(label.into_owned())
				.disabled(off)
				.when(off, |tab| tab.opacity(0.5))
		});
		h_flex()
			.flex_shrink_0()
			.gap_2()
			.px_5()
			.pt_4()
			.pb_3()
			.child(
				h_flex().flex_1().min_w_0().child(
					TabBar::new("side-tabs")
						.segmented()
						.small()
						.min_w_0()
						.menu(true)
						.selected_index(SideTab::ALL.iter().position(|t| *t == active).unwrap_or(0))
						.on_click(cx.listener(|this, ix: &usize, _, cx| {
							if let Some(tab) = SideTab::ALL.get(*ix) {
								this.model.update(cx, |m, cx| m.show_tab(*tab, cx));
							}
						}))
						.children(tabs),
				),
			)
			.when(
				has_game && matches!(active, SideTab::Folder | SideTab::Game),
				|row| {
					row.child(
						Button::new("side-refresh")
							.icon(Icon::new(IconName::RefreshCw))
							.small()
							.ghost()
							.tooltip(t!("mods.refresh"))
							.loading(active == SideTab::Folder && scanning)
							.on_click(cx.listener(move |this, _, _, cx| {
								this.model.update(cx, |m, cx| match active {
									SideTab::Game => m.game_action(GameAction::Read),
									_ => m.rescan(cx),
								});
							})),
					)
				},
			)
	}
}

/// A text in the middle of a pane; add buttons as children.
fn prompt(text: String, cx: &App) -> Div {
	v_flex()
		.size_full()
		.items_center()
		.justify_center()
		.gap_4()
		.p_5()
		.child(hint(text, cx).max_w(rems(28.)).text_center())
}

/// The first pane's share of both.
fn share(state: &ResizableState) -> Option<f32> {
	let sizes = state.sizes();
	let total: f32 = sizes.iter().map(|s| s.as_f32()).sum();
	(total > 0.).then(|| sizes.first().map(|s| s.as_f32() / total))?
}

/// A short grip in the gap: the panes have borders of their own, so no line.
fn handle() -> ResizeHandleRenderer {
	Rc::new(|handle, _, cx| {
		let color = match handle.state() {
			ResizeHandleState::Idle => cx.theme().border,
			_ => cx.theme().primary,
		};
		Some(
			h_flex()
				.h_full()
				.w(px(1.))
				.justify_center()
				.child(
					div()
						.flex_shrink_0()
						.w(px(4.))
						.h(px(40.))
						.rounded_full()
						.bg(color),
				)
				.into_any_element(),
		)
	})
}
