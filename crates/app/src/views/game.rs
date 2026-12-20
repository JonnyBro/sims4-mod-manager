use std::path::PathBuf;

use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::dialog::DialogFooter;
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::{ActiveTheme, Disableable, Sizable, WindowExt, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use rust_i18n::t;
use s4mm_core::maintenance::{Action, Report};
use s4mm_core::mods::ModList;

use crate::model::{Model, Mods};
use crate::widgets::{empty_state, field, format_size, hint, page_header};
use jonny_rust_ui::theme::Mono;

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

	/// Script files that are on (`enabled`) or off, for the patch buttons.
	fn scripts(&self, enabled: bool, cx: &App) -> Vec<PathBuf> {
		self.list(cx)
			.map(|list| {
				list.mods
					.iter()
					.flat_map(|m| &m.files)
					.filter(|f| f.is_script() && f.enabled == enabled)
					.map(|f| f.path.clone())
					.collect()
			})
			.unwrap_or_default()
	}

	fn section(title: String) -> Div {
		div().pt_2().font_weight(FontWeight::SEMIBOLD).child(title)
	}

	fn warning(text: String, cx: &App) -> Div {
		let theme = cx.theme();
		div()
			.px_3()
			.py_2()
			.rounded(theme.radius)
			.border_1()
			.border_color(theme.warning.opacity(0.5))
			.bg(theme.warning.opacity(0.08))
			.text_sm()
			.child(text)
	}

	fn update_banner(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
		let model = self.model.read(cx);
		let from = model.updated_from.clone()?;
		let to = model.game.as_ref()?.version.clone()?;
		let scripts_on = self.scripts(true, cx);
		let theme = cx.theme().clone();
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
						.child(t!("game.updated", from = from, to = to).into_owned()),
				)
				.child(div().text_sm().child(t!("game.updated_hint").into_owned()))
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

	fn switches(&self, cx: &mut Context<Self>) -> Div {
		let model = self.model.read(cx);
		let Some(state) = model.game_state.clone() else {
			return div().child(hint(t!("game.reading"), cx));
		};
		let on_off = |value: Option<bool>| match value {
			Some(true) => t!("game.on").into_owned(),
			Some(false) => t!("game.off").into_owned(),
			None => t!("game.unknown").into_owned(),
		};
		let mods_on = state.options.mods_enabled.unwrap_or(true);
		let running = state.running;
		v_flex()
			.gap_3()
			.when(running, |this| {
				this.child(Self::warning(t!("game.running").into_owned(), cx))
			})
			.child(field(
				t!("game.custom_content").into_owned(),
				h_flex()
					.gap_3()
					.child(on_off(state.options.mods_enabled))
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
					),
				cx,
			))
			.child(field(
				t!("game.script_mods").into_owned(),
				div().child(on_off(state.options.scripts_enabled)),
				cx,
			))
			.child(hint(t!("game.switches_hint"), cx))
	}

	fn patch_tools(&self, cx: &mut Context<Self>) -> Div {
		let on = self.scripts(true, cx);
		let off = self.scripts(false, cx);
		v_flex()
			.gap_2()
			.child(
				h_flex()
					.gap_2()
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
					),
			)
			.child(hint(t!("game.patch_hint"), cx))
	}

	fn confirm_clear(&mut self, window: &mut Window, cx: &mut Context<Self>) {
		let model = self.model.clone();
		window.open_dialog(cx, move |dialog, _, _| {
			let model = model.clone();
			dialog
				.title(t!("game.clear_title").into_owned())
				.w(px(440.))
				.child(t!("game.clear_text").into_owned())
				.footer(
					DialogFooter::new()
						.child(
							Button::new("clear-cancel")
								.label(t!("common.cancel"))
								.outline()
								.on_click(|_, window, cx| window.close_dialog(cx)),
						)
						.child(
							Button::new("clear-ok")
								.label(t!("game.clear"))
								.danger()
								.on_click(move |_, window, cx| {
									model.update(cx, |m, _| m.game_action(Action::ClearCache));
									window.close_dialog(cx);
								}),
						),
				)
		});
	}

	fn cache(&self, cx: &mut Context<Self>) -> Div {
		let Some(state) = self.model.read(cx).game_state.clone() else {
			return div();
		};
		let total: u64 = state.caches.iter().map(|c| c.size).sum();
		let names = state
			.caches
			.iter()
			.map(|c| format!("{} ({})", c.name, format_size(c.size)))
			.collect::<Vec<_>>()
			.join(", ");
		v_flex()
			.gap_2()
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
							.on_click(
								cx.listener(|this, _, window, cx| this.confirm_clear(window, cx)),
							),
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
			.child(hint(t!("game.cache_hint"), cx))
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
					.child(
						div()
							.font_weight(FontWeight::SEMIBOLD)
							.child(title.into_owned()),
					)
					.child(
						div()
							.text_sm()
							.text_color(theme.muted_foreground)
							.child(format!("{}, {}", report.created, report.file)),
					)
					.when(old, |this| {
						this.child(
							div()
								.px_1p5()
								.rounded(theme.radius)
								.bg(theme.muted)
								.text_xs()
								.text_color(theme.muted_foreground)
								.child(
									t!(
										"game.report_old",
										version = report.game_version.clone().unwrap_or_default()
									)
									.into_owned(),
								),
						)
					})
					.child(div().flex_1())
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
			return div().child(hint(t!("game.no_reports"), cx));
		}
		v_flex()
			.gap_3()
			.child(hint(t!("game.reports_hint"), cx))
			.children(
				reports
					.iter()
					.enumerate()
					.map(|(ix, report)| self.report(ix, report, cx)),
			)
	}
}

impl Render for GameView {
	fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
		let model = self.model.read(cx);
		let Some(game) = model.game.clone() else {
			let text = if model.games_loaded {
				t!("mods.no_game")
			} else {
				t!("game.loading")
			};
			return v_flex()
				.size_full()
				.p_5()
				.child(page_header(t!("page.game").into_owned(), None, cx))
				.child(empty_state(text, cx))
				.into_any_element();
		};
		let subtitle = match &game.version {
			Some(version) => t!("game.version", version = version).into_owned(),
			None => game.user_dir.display().to_string(),
		};
		v_flex()
			.size_full()
			.p_5()
			.gap_4()
			.child(
				h_flex()
					.child(div().flex_1().child(page_header(
						t!("page.game").into_owned(),
						Some(subtitle),
						cx,
					)))
					.child(
						Button::new("game-refresh")
							.label(t!("mods.refresh"))
							.small()
							.outline()
							.on_click(cx.listener(|this, _, _, cx| {
								this.model.update(cx, |m, _| m.game_action(Action::Read));
							})),
					),
			)
			.children(self.update_banner(cx))
			.child(Self::section(t!("game.settings").into_owned()))
			.child(self.switches(cx))
			.child(Self::section(t!("game.patch").into_owned()))
			.child(self.patch_tools(cx))
			.child(Self::section(t!("game.cache").into_owned()))
			.child(self.cache(cx))
			.child(Self::section(t!("game.reports").into_owned()))
			.child(self.reports(cx))
			.overflow_y_scrollbar()
			.into_any_element()
	}
}
