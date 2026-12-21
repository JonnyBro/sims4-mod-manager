use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants, DropdownButton};
use gpui_kit::component::menu::{DropdownMenu, PopupMenuItem};
use gpui_kit::component::{Disableable, Icon, Sizable, h_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use jonny_rust_ui::shell::{app_icon, switcher};
use jonny_rust_ui::theme;
use rust_i18n::t;

use super::{MenuAction, Shell, location, source_label};
use crate::icons::APP_ICON;
use crate::widgets::shorten_middle;

/// Below this width at 100% scale the buttons drop their words.
const COMPACT_BELOW: f32 = 1120.;

pub(super) fn compact(window: &Window, cx: &App) -> bool {
	window.viewport_size().width < px(COMPACT_BELOW * theme::scale(cx))
}

impl Shell {
	pub(super) fn top_bar(&self, compact: bool, cx: &mut Context<Self>) -> Div {
		let game = self.model.read(cx).game.is_some();
		let updates = self.library.read(cx).updates(cx);
		h_flex()
			.flex_shrink_0()
			.px_2()
			.pt_2()
			.gap_2()
			.child(
				div()
					.w(rems(if compact { 11. } else { 15. }))
					.flex_shrink_0()
					.child(self.game_switcher(cx)),
			)
			.child(
				div()
					.flex_1()
					.min_w_0()
					.h(rems(2.))
					.child(self.menu_bar.clone()),
			)
			.children(self.profile_picker(compact, cx))
			.when(updates > 0, |bar| {
				let button = Button::new("update-all")
					.small()
					.outline()
					.icon(Icon::new(IconName::Download));
				let text = t!("lib.update_all", n = updates).into_owned();
				let button = if compact {
					button.label(updates.to_string()).tooltip(text)
				} else {
					button.label(text)
				};
				bar.child(button.on_click(run(MenuAction::UpdateAll)))
			})
			.child(
				DropdownButton::new("install")
					.button(
						Button::new("install-files")
							.icon(Icon::new(IconName::Plus))
							.label(t!("mods.install"))
							.on_click(run(MenuAction::Install)),
					)
					.dropdown_menu(|menu, _, _| {
						menu.menu(
							t!("menu.install_link").into_owned(),
							Box::new(MenuAction::InstallLink),
						)
					})
					.small()
					.primary()
					.disabled(!game),
			)
	}

	/// The game every pane works with, and a menu to switch it when there is more than one.
	fn game_switcher(&self, cx: &mut Context<Self>) -> AnyElement {
		let model = self.model.read(cx);
		let subtitle = match &model.game {
			Some(game) => source_label(game),
			None if !model.games_loaded => t!("game.loading").into_owned(),
			None => t!("game.not_found").into_owned(),
		};
		let games = model.games.found.clone();
		let several = games.len() > 1;
		let current = model.game.as_ref().map(|g| g.user_dir.clone());
		let model = self.model.downgrade();
		let icon = app_icon(APP_ICON, None, cx);
		let header = switcher(icon, "The Sims 4", subtitle, several, cx);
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

	fn profile_picker(&self, compact: bool, cx: &App) -> Option<impl IntoElement> {
		let (names, active) = self.model.read(cx).profile_names()?;
		let short = shorten_middle(&active, if compact { 14 } else { 24 });
		let label = if compact {
			short
		} else {
			t!("profile.current", name = short).into_owned()
		};
		Some(
			Button::new("profiles")
				.label(label)
				.small()
				.outline()
				.dropdown_caret(true)
				.when(compact, |button| {
					button.tooltip(t!("profile.current", name = active).into_owned())
				})
				.dropdown_menu(move |mut menu, _, _| {
					for name in &names {
						menu = menu.menu_with_check(
							name.clone(),
							*name == active,
							Box::new(MenuAction::SwitchProfile(name.clone())),
						);
					}
					menu.separator()
						.menu(
							t!("profile.new").into_owned(),
							Box::new(MenuAction::NewProfile),
						)
						.menu(
							t!("profile.rename").into_owned(),
							Box::new(MenuAction::RenameProfile),
						)
						.menu_with_disabled(
							t!("profile.delete_current").into_owned(),
							Box::new(MenuAction::DeleteProfile),
							names.len() < 2,
						)
				}),
		)
	}
}

pub(super) fn run(action: MenuAction) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
	move |_, window, cx| window.dispatch_action(Box::new(action.clone()), cx)
}
