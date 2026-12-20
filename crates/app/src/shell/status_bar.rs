use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{ActiveTheme, Disableable, Icon, IconName, Selectable, Sizable};
use gpui_kit::prelude::*;
use gpui_kit::*;
use jonny_rust_ui::badge::{Badge, Tone};
use jonny_rust_ui::shell::status_bar;
use rust_i18n::t;
use s4mm_core::engine::TaskState;

use super::top_bar::run;
use super::{MenuAction, Shell, Update};
use crate::icons::AppIcon;

impl Shell {
	pub(super) fn status_bar(&self, compact: bool, cx: &mut Context<Self>) -> impl IntoElement {
		let model = self.model.read(cx);
		let muted = cx.theme().muted_foreground;
		let running = model.running();
		let in_state =
			|state: TaskState| move |t: &&crate::model::TaskView| t.snapshot.state == state;
		let failed = model
			.tasks
			.iter()
			.filter(in_state(TaskState::Failed))
			.count();
		let status = if running > 0 {
			t!("tasks.running", n = running)
		} else if model.tasks.is_empty() {
			t!("tasks.none")
		} else {
			t!("tasks.count", n = model.tasks.len())
		};
		let current = model
			.tasks
			.iter()
			.rev()
			.find(in_state(TaskState::Running))
			.map(|task| match task.snapshot.progress {
				Some(p) => format!("{}, {:.0}%", task.snapshot.title, p * 100.),
				None => task.snapshot.title.clone(),
			});
		let order_hint = model.library.is_some() && !compact && !self.settings_open;
		status_bar(cx)
			.px_2()
			.gap_2()
			.child(
				Button::new("toggle-tasks")
					.icon(Icon::from(AppIcon::Tasks))
					.label(status.into_owned())
					.ghost()
					.xsmall()
					.tooltip(t!("tasks.toggle").into_owned())
					.selected(model.ui.tasks_open)
					.on_click(run(MenuAction::ToggleTasks)),
			)
			.when(failed > 0, |bar| {
				let text = t!("tasks.failed", n = failed).into_owned();
				bar.child(Badge::new(Tone::Danger, text))
			})
			.child(
				div()
					.flex_1()
					.min_w_0()
					.truncate()
					.text_color(muted)
					.children(current),
			)
			.when(order_hint, |bar| {
				bar.child(
					div()
						.id("order-hint")
						.flex_shrink_0()
						.text_color(muted)
						.child(t!("status.order").into_owned())
						.tooltip(|window, cx| {
							Tooltip::element(|_, _| {
								div()
									.w(rems(24.))
									.whitespace_normal()
									.child(t!("lib.order_hint").into_owned())
							})
							.build(window, cx)
						}),
				)
			})
			.children(self.update_button(cx))
			.child(
				div()
					.flex_shrink_0()
					.px_2()
					.text_color(muted)
					.child(format!("v{}", s4mm_core::VERSION)),
			)
	}

	fn update_button(&self, cx: &mut Context<Self>) -> Option<Button> {
		let button = Button::new("app-update").xsmall().flex_shrink_0();
		Some(match &self.update {
			Update::None => return None,
			Update::Available(release)
				if release.installable() && s4mm_core::app_update::can_replace_self() =>
			{
				button
					.primary()
					.icon(Icon::from(AppIcon::Download))
					.label(t!("update.available", version = release.version).into_owned())
					.on_click(cx.listener(|this, _, _, cx| this.install_update(cx)))
			}
			// Installed by a package manager, or nothing to update from.
			Update::Available(release) => {
				let url = release.url.clone();
				button
					.outline()
					.icon(Icon::new(IconName::ExternalLink))
					.label(t!("update.open_page", version = release.version).into_owned())
					.on_click(move |_, _, cx| cx.open_url(&url))
			}
			Update::Installing(_) => button
				.ghost()
				.loading(true)
				.disabled(true)
				.label(t!("update.installing").into_owned()),
			Update::Installed => button
				.primary()
				.icon(Icon::new(IconName::RefreshCw))
				.label(t!("update.restart").into_owned())
				.on_click(cx.listener(|this, _, window, cx| this.restart(window, cx))),
		})
	}
}
