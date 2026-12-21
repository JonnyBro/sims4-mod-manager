use std::path::Path;

use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::{ActiveTheme, Disableable, Sizable, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use jonny_rust_ui::page::toolbar;
use jonny_rust_ui::theme::Mono;
use rust_i18n::t;
use s4mm_core::conflicts::{Overlap, Report, type_name};

use crate::model::{Conflicts, Model};
use crate::ui_state::ConflictsPrefs;
use crate::widgets::{empty_state, format_size, heading, hint};

/// Overlaps past this many are counted but not drawn.
const MAX_SHOWN: usize = 200;

/// Whether an overlap is listed with these filters.
fn shown(overlap: &Overlap, prefs: &ConflictsPrefs) -> bool {
	(prefs.show_same || !overlap.same_size) && (prefs.show_same_folder || !overlap.same_folder)
}

/// Conflicts the last check listed, for the tab's label.
pub fn count(model: &Model) -> usize {
	let Conflicts::Ready(report) = &model.conflicts else {
		return 0;
	};
	let prefs = &model.ui.conflicts;
	let overlaps = report.overlaps.iter().filter(|o| shown(o, prefs)).count();
	report.scripts.len() + report.duplicates.len() + overlaps
}

pub struct ConflictsView {
	model: Entity<Model>,
	_subscription: Subscription,
}

impl ConflictsView {
	pub fn new(model: Entity<Model>, cx: &mut Context<Self>) -> Self {
		Self {
			_subscription: cx.observe(&model, |_, _, cx| cx.notify()),
			model,
		}
	}

	/// A file with Turn Off and, if `trash`, Move to Trash.
	fn file_row(
		&self,
		id: (&'static str, usize),
		path: &Path,
		trash: bool,
		cx: &mut Context<Self>,
	) -> Div {
		let (off, bin) = (path.to_path_buf(), path.to_path_buf());
		h_flex()
			.gap_2()
			.child(
				div()
					.flex_1()
					.min_w_0()
					.truncate()
					.text_sm()
					.mono(cx)
					.child(path.display().to_string()),
			)
			.child(
				Button::new((id.0, id.1 * 2))
					.label(t!("conflicts.turn_off"))
					.xsmall()
					.outline()
					.on_click(cx.listener(move |this, _, _, cx| {
						let files = vec![off.clone()];
						this.model.update(cx, |m, _| m.set_enabled(files, false));
					})),
			)
			.when(trash, |this| {
				this.child(
					Button::new((id.0, id.1 * 2 + 1))
						.label(t!("conflicts.trash"))
						.xsmall()
						.ghost()
						.on_click(cx.listener(move |this, _, _, cx| {
							let paths = vec![bin.clone()];
							this.model.update(cx, |m, _| m.trash(paths));
						})),
				)
			})
	}

	fn card(title: String, body: Vec<Div>, cx: &App) -> Div {
		let theme = cx.theme();
		v_flex()
			.gap_1p5()
			.p_3()
			.rounded(theme.radius)
			.border_1()
			.border_color(theme.border)
			.child(heading(title))
			.children(body)
	}

	fn section(title: String, count: usize, hint_text: String, cx: &App) -> Div {
		v_flex()
			.gap_1()
			.pt_2()
			.child(heading(format!("{title} ({count})")))
			.child(hint(hint_text, cx))
	}

	fn results(&self, report: &Report, cx: &mut Context<Self>) -> Div {
		let prefs = self.model.read(cx).ui.conflicts.clone();
		let mut out = v_flex().gap_3();
		if report.scripts.is_empty() && report.duplicates.is_empty() && report.overlaps.is_empty() {
			return out.child(hint(t!("conflicts.none"), cx));
		}

		out = out.child(Self::section(
			t!("conflicts.scripts").into_owned(),
			report.scripts.len(),
			t!("conflicts.scripts_hint").into_owned(),
			cx,
		));
		let mut n = 0;
		for clash in &report.scripts {
			let rows = clash
				.files
				.iter()
				.map(|f| {
					n += 1;
					self.file_row(("script", n), f, true, cx)
				})
				.collect();
			out = out.child(Self::card(
				t!("conflicts.module", module = clash.module).into_owned(),
				rows,
				cx,
			));
		}

		out = out.child(Self::section(
			t!("conflicts.duplicates").into_owned(),
			report.duplicates.len(),
			t!("conflicts.duplicates_hint").into_owned(),
			cx,
		));
		for dupe in &report.duplicates {
			let rows = dupe
				.files
				.iter()
				.map(|f| {
					n += 1;
					self.file_row(("dupe", n), f, true, cx)
				})
				.collect();
			out = out.child(Self::card(
				t!(
					"conflicts.copies",
					n = dupe.files.len(),
					size = format_size(dupe.size)
				)
				.into_owned(),
				rows,
				cx,
			));
		}

		let overlaps: Vec<_> = report
			.overlaps
			.iter()
			.filter(|o| shown(o, &prefs))
			.collect();
		let hidden_same = report
			.overlaps
			.iter()
			.filter(|o| o.same_size && !prefs.show_same)
			.count();
		let hidden_folder = report
			.overlaps
			.iter()
			.filter(|o| {
				o.same_folder && !prefs.show_same_folder && (prefs.show_same || !o.same_size)
			})
			.count();
		out = out.child(Self::section(
			t!("conflicts.overlaps").into_owned(),
			overlaps.len(),
			t!("conflicts.overlaps_hint").into_owned(),
			cx,
		));
		if hidden_same > 0 {
			out = out.child(hint(t!("conflicts.hidden_same", n = hidden_same), cx));
		}
		if hidden_folder > 0 {
			out = out.child(hint(t!("conflicts.hidden_folder", n = hidden_folder), cx));
		}
		for overlap in overlaps.iter().take(MAX_SHOWN) {
			let types = overlap
				.types
				.iter()
				.map(|&id| type_name(id).map_or_else(|| format!("0x{id:08X}"), str::to_owned))
				.collect::<Vec<_>>()
				.join(", ");
			let mut title =
				t!("conflicts.shared", n = overlap.resources, types = types).into_owned();
			if overlap.same_size {
				title = format!("{title} {}", t!("conflicts.same_size"));
			}
			let rows = overlap
				.files
				.iter()
				.map(|f| {
					n += 1;
					self.file_row(("overlap", n), f, false, cx)
				})
				.collect();
			out = out.child(Self::card(title, rows, cx));
		}
		if overlaps.len() > MAX_SHOWN {
			out = out.child(hint(
				t!("conflicts.more", n = overlaps.len() - MAX_SHOWN),
				cx,
			));
		}
		out
	}
}

impl Render for ConflictsView {
	fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
		let model = self.model.read(cx);
		let has_game = model.game.is_some();
		let checking = model.checking_conflicts();
		let show_same = model.ui.conflicts.show_same;
		let show_same_folder = model.ui.conflicts.show_same_folder;
		let body = match &model.conflicts {
			_ if !has_game => empty_state(t!("mods.no_game"), cx),
			Conflicts::NotChecked => empty_state(t!("conflicts.not_checked"), cx),
			Conflicts::Checking => empty_state(t!("conflicts.checking"), cx),
			Conflicts::Failed(error) => empty_state(error.clone(), cx),
			Conflicts::Ready(report) => {
				let report = report.clone();
				self.results(&report, cx)
					.size_full()
					.px_5()
					.pb_5()
					.overflow_y_scrollbar()
					.into_any_element()
			}
		};
		v_flex()
			.size_full()
			.child(
				toolbar()
					.gap_3()
					.child(
						Button::new("conflicts-check")
							.label(t!("conflicts.check"))
							.small()
							.primary()
							.loading(checking)
							.disabled(!has_game || checking)
							.on_click(cx.listener(|this, _, _, cx| {
								this.model.update(cx, |m, cx| m.find_conflicts(cx));
							})),
					)
					.child(
						Checkbox::new("show-same")
							.label(t!("conflicts.show_same").into_owned())
							.checked(show_same)
							.on_click(cx.listener(|this, checked: &bool, _, cx| {
								let checked = *checked;
								this.model.update(cx, |m, cx| {
									m.ui.conflicts.show_same = checked;
									m.save_ui();
									cx.notify();
								});
							})),
					)
					.child(
						Checkbox::new("show-same-folder")
							.label(t!("conflicts.show_same_folder").into_owned())
							.checked(show_same_folder)
							.on_click(cx.listener(|this, checked: &bool, _, cx| {
								let checked = *checked;
								this.model.update(cx, |m, cx| {
									m.ui.conflicts.show_same_folder = checked;
									m.save_ui();
									cx.notify();
								});
							})),
					),
			)
			.child(div().flex_1().min_h_0().child(body))
	}
}
