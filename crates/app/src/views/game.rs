//! The game itself: its mod switches, cache and error reports.

use std::path::PathBuf;

use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::{ActiveTheme, Disableable, Sizable, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use jonny_rust_ui::badge::{Badge, Tone};
use jonny_rust_ui::settings::{Setting, setting_group};
use jonny_rust_ui::theme::Mono;
use rust_i18n::t;
use s4mm_core::maintenance::{Action, Report};
use s4mm_core::mods::ModList;

use crate::model::{Model, Mods};
use crate::widgets::{self, format_size, heading, hint, notice};

/// Lines of a report shown before Copy is needed for the rest.
const REPORT_LINES: usize = 12;

pub struct GameView {
	model: Entity<Model>,
	_subscription: Subscription,
}

impl GameView {
	pub fn new(model: Entity<Model>, cx: &mut Context<Self>) -> Self {
		Self {
			_subscription: cx.observe(&model, |_, _, cx| cx.notify()),
			model,
		}
	}

	fn list(&self, cx: &App) -> Option<std::sync::Arc<ModList>> {
		match &self.model.read(cx).mods {
			Mods::Ready(list) => Some(list.clone()),
			_ => None,
		}
	}

	fn update_banner(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
		let model = self.model.read(cx);
		let from = model.updated_from.clone()?;
		let to = model.game.as_ref()?.version.clone()?;
		let scripts_on = model.scripts(true);
		Some(
			notice(Tone::Accent, cx)
				.flex()
				.flex_col()
				.gap_2()
				.child(heading(
					t!("game.updated", from = from, to = to).into_owned(),
				))
				.child(t!("game.updated_hint").into_owned())
				.child(
					h_flex()
						.gap_2()
						.child(
							Button::new("update-scripts-off")
								.label(t!("game.scripts_off", n = scripts_on.len()))
								.small()
								.primary()
								.disabled(scripts_on.is_empty())
								.on_click(cx.listener(move |this, _, _, cx| {
									let files = scripts_on.clone();
									this.model.update(cx, |m, cx| {
										m.set_enabled(files, false);
										m.acknowledge_update(cx);
									});
								})),
						)
						.child(
							Button::new("update-ok")
								.label(t!("game.updated_ok"))
								.small()
								.ghost()
								.on_click(cx.listener(|this, _, _, cx| {
									this.model.update(cx, |m, cx| m.acknowledge_update(cx));
								})),
						),
				)
				.into_any_element(),
		)
	}

	fn about(&self, cx: &mut Context<Self>) -> Div {
		let Some(game) = self.model.read(cx).game.clone() else {
			return div();
		};
		let folder = game.user_dir.clone();
		let mut rows = Vec::new();
		if let Some(version) = &game.version {
			rows.push(Setting::new(t!("details.version"), version.clone()).into_any_element());
		}
		rows.push(
			Setting::new(
				t!("game.folder"),
				h_flex()
					.gap_2()
					.child(
						div()
							.flex_1()
							.min_w_0()
							.truncate()
							.text_sm()
							.mono(cx)
							.child(crate::shell::location(&game)),
					)
					.child(
						Button::new("game-folder")
							.label(t!("mods.menu_open_folder"))
							.small()
							.outline()
							.on_click(move |_, _, _| widgets::open_with_desktop(&folder)),
					),
			)
			.into_any_element(),
		);
		setting_group(None, rows)
	}

	fn switches(&self, cx: &mut Context<Self>) -> Div {
		let Some(state) = self.model.read(cx).game_state.clone() else {
			return div().child(hint(t!("game.reading"), cx));
		};
		let badge = |value: Option<bool>| match value {
			Some(true) => Badge::new(Tone::Success, t!("game.on").into_owned()),
			Some(false) => Badge::new(Tone::Danger, t!("game.off").into_owned()),
			None => Badge::new(Tone::Muted, t!("game.unknown").into_owned()).hollow(),
		};
		let mods_on = state.options.mods_enabled.unwrap_or(true);
		let running = state.running;
		let content = h_flex()
			.gap_3()
			.child(badge(state.options.mods_enabled))
			.child(
				Button::new("mods-switch")
					.label(if mods_on {
						t!("game.turn_off")
					} else {
						t!("game.turn_on")
					})
					.small()
					.outline()
					.disabled(running)
					.on_click(cx.listener(move |this, _, _, cx| {
						this.model
							.update(cx, |m, _| m.game_action(Action::SetMods(!mods_on)));
					})),
			);
		let mut rows = Vec::new();
		if running {
			rows.push(
				notice(Tone::Warning, cx)
					.child(t!("game.running").into_owned())
					.into_any_element(),
			);
		}
		rows.push(Setting::new(t!("game.custom_content"), content).into_any_element());
		rows.push(
			Setting::new(t!("game.script_mods"), badge(state.options.scripts_enabled))
				.hint(t!("game.switches_hint"))
				.into_any_element(),
		);
		setting_group(Some(t!("game.settings").into_owned().into()), rows)
	}

	fn patch_tools(&self, cx: &mut Context<Self>) -> Div {
		let model = self.model.read(cx);
		let (on, off) = (model.scripts(true), model.scripts(false));
		let buttons = h_flex()
			.gap_2()
			.flex_wrap()
			.child(
				Button::new("scripts-off")
					.label(t!("game.scripts_off", n = on.len()))
					.small()
					.outline()
					.disabled(on.is_empty())
					.on_click(cx.listener(move |this, _, _, cx| {
						let files = on.clone();
						this.model.update(cx, |m, _| m.set_enabled(files, false));
					})),
			)
			.child(
				Button::new("scripts-on")
					.label(t!("game.scripts_on", n = off.len()))
					.small()
					.outline()
					.disabled(off.is_empty())
					.on_click(cx.listener(move |this, _, _, cx| {
						let files = off.clone();
						this.model.update(cx, |m, _| m.set_enabled(files, true));
					})),
			);
		v_flex()
			.gap_2()
			.child(heading(t!("game.patch").into_owned()))
			.child(buttons)
			.child(hint(t!("game.patch_hint"), cx))
	}

	fn cache(&self, cx: &mut Context<Self>) -> Option<Div> {
		let state = self.model.read(cx).game_state.clone()?;
		let total: u64 = state.caches.iter().map(|c| c.size).sum();
		let names = state
			.caches
			.iter()
			.map(|c| format!("{} ({})", c.name, format_size(c.size)))
			.collect::<Vec<_>>()
			.join(", ");
		let model = self.model.clone();
		Some(
			v_flex()
				.gap_2()
				.child(heading(t!("game.cache").into_owned()))
				.child(
					h_flex()
						.gap_3()
						.child(if state.caches.is_empty() {
							t!("game.cache_empty").into_owned()
						} else {
							t!("game.cache_total", size = format_size(total)).into_owned()
						})
						.child(
							Button::new("clear-cache")
								.label(t!("game.clear"))
								.small()
								.outline()
								.disabled(state.caches.is_empty() || state.running)
								.on_click(move |_, window, cx| confirm_clear(&model, window, cx)),
						),
				)
				.when(!names.is_empty(), |this| {
					this.child(
						div()
							.text_sm()
							.mono(cx)
							.text_color(cx.theme().muted_foreground)
							.child(names),
					)
				})
				.child(hint(t!("game.cache_hint"), cx)),
		)
	}

	fn report(&self, ix: usize, report: &Report, cx: &mut Context<Self>) -> AnyElement {
		let theme = cx.theme().clone();
		let model = self.model.read(cx);
		let current = model.game.as_ref().and_then(|g| g.version.clone());
		let old = report.game_version.is_some() && report.game_version != current;
		let suspects: Vec<PathBuf> = self
			.list(cx)
			.map(|list| {
				s4mm_core::maintenance::suspects(report, &list)
					.into_iter()
					.cloned()
					.collect()
			})
			.unwrap_or_default();
		let full = report.text.clone();
		let shown: String = report
			.text
			.lines()
			.take(REPORT_LINES)
			.collect::<Vec<_>>()
			.join("\n");
		let title = if report.ui {
			t!("game.report_ui")
		} else {
			t!("game.report_script")
		};
		v_flex()
			.gap_2()
			.p_3()
			.rounded(theme.radius)
			.border_1()
			.border_color(theme.border)
			.child(
				h_flex()
					.gap_2()
					.child(heading(title.into_owned()).flex_shrink_0())
					.child(
						div()
							.flex_1()
							.min_w_0()
							.truncate()
							.text_sm()
							.text_color(theme.muted_foreground)
							.child(format!("{}, {}", report.created, report.file)),
					)
					.when(old, |this| {
						let version = report.game_version.clone().unwrap_or_default();
						let text = t!("game.report_old", version = version).into_owned();
						this.child(Badge::new(Tone::Muted, text).hollow())
					})
					.child(
						Button::new(("report-copy", ix))
							.label(t!("game.copy"))
							.xsmall()
							.ghost()
							.on_click(move |_, _, cx| {
								cx.write_to_clipboard(ClipboardItem::new_string(full.clone()));
							}),
					),
			)
			.when(!report.category.is_empty(), |this| {
				this.child(div().text_sm().mono(cx).child(report.category.clone()))
			})
			.when(!report.modules.is_empty(), |this| {
				this.child(div().text_sm().child(
					t!("game.report_modules", modules = report.modules.join(", ")).into_owned(),
				))
			})
			.children(suspects.into_iter().enumerate().map(|(n, path)| {
				let file = path.clone();
				h_flex()
					.gap_2()
					.child(
						div()
							.flex_1()
							.min_w_0()
							.truncate()
							.text_sm()
							.mono(cx)
							.text_color(theme.warning)
							.child(path.display().to_string()),
					)
					.child(
						Button::new(("report-off", ix * 1000 + n))
							.label(t!("game.turn_off"))
							.xsmall()
							.outline()
							.on_click(cx.listener(move |this, _, _, cx| {
								let files = vec![file.clone()];
								this.model.update(cx, |m, _| m.set_enabled(files, false));
							})),
					)
			}))
			.child(
				div()
					.p_2()
					.rounded(theme.radius)
					.bg(theme.muted)
					.text_xs()
					.mono(cx)
					.whitespace_normal()
					.child(shown),
			)
			.into_any_element()
	}

	fn reports(&self, cx: &mut Context<Self>) -> Div {
		let reports = self
			.model
			.read(cx)
			.game_state
			.as_ref()
			.map(|s| s.reports.clone())
			.unwrap_or_default();
		if reports.is_empty() {
			return v_flex()
				.gap_2()
				.child(heading(t!("game.reports").into_owned()))
				.child(hint(t!("game.no_reports"), cx));
		}
		v_flex()
			.gap_3()
			.child(heading(t!("game.reports").into_owned()))
			.child(hint(t!("game.reports_hint"), cx))
			.children(
				reports
					.iter()
					.enumerate()
					.map(|(ix, report)| self.report(ix, report, cx)),
			)
	}
}

/// The cache is deleted for good, so it asks first.
pub fn confirm_clear(model: &Entity<Model>, window: &mut Window, cx: &mut App) {
	let model = model.clone();
	widgets::confirm(
		t!("game.clear_title").into_owned(),
		t!("game.clear_text").into_owned(),
		t!("game.clear").into_owned(),
		true,
		move |cx| model.update(cx, |m, _| m.game_action(Action::ClearCache)),
		window,
		cx,
	);
}

impl Render for GameView {
	fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
		v_flex()
			.size_full()
			.px_5()
			.pb_5()
			.gap_6()
			.children(self.update_banner(cx))
			.child(self.about(cx))
			.child(self.switches(cx))
			.child(self.patch_tools(cx))
			.children(self.cache(cx))
			.child(self.reports(cx))
			.overflow_y_scrollbar()
	}
}
