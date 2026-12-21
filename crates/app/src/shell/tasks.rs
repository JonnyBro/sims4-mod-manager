//! The panel over the status bar: every task, and the log of the one selected.

use std::ops::Range;

use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::progress::Progress;
use gpui_kit::component::{
	ActiveTheme, Disableable, Icon, IconName, Selectable, Sizable, StyledExt, h_flex, v_flex,
};
use gpui_kit::prelude::*;
use gpui_kit::*;
use jonny_rust_ui::badge::{Badge, Tone};
use jonny_rust_ui::shell::panel;
use jonny_rust_ui::theme::{self, Mono};
use rust_i18n::t;
use s4mm_core::Command;
use s4mm_core::engine::{TaskId, TaskState};

use crate::model::{LogLine, Model, Severity};

const PANEL_HEIGHT: f32 = 280.;
const LINE_HEIGHT: f32 = 20.;

pub struct TasksPanel {
	model: Entity<Model>,
	selected: Option<TaskId>,
	/// The log keeps scrolling to its end while the task writes to it.
	follow_log: bool,
	known: usize,
	shown_lines: usize,
	scroll: UniformListScrollHandle,
}

impl TasksPanel {
	pub fn new(model: Entity<Model>, cx: &mut Context<Self>) -> Self {
		cx.observe(&model, |this, model, cx| {
			let tasks = &model.read(cx).tasks;
			if tasks.len() > this.known {
				this.selected = tasks.last().map(|t| t.snapshot.id);
				this.follow_log = true;
			}
			this.known = tasks.len();
			if this
				.selected
				.is_some_and(|id| !tasks.iter().any(|t| t.snapshot.id == id))
			{
				this.selected = tasks.last().map(|t| t.snapshot.id);
			}
			cx.notify();
		})
		.detach();
		Self {
			model,
			selected: None,
			follow_log: true,
			known: 0,
			shown_lines: 0,
			scroll: UniformListScrollHandle::new(),
		}
	}

	fn list_toolbar(&self, cx: &mut Context<Self>) -> impl IntoElement {
		let tasks = &self.model.read(cx).tasks;
		toolbar(cx)
			.child(
				div()
					.flex_1()
					.min_w_0()
					.truncate()
					.text_sm()
					.font_medium()
					.child(t!("tasks.title").into_owned()),
			)
			.child(
				Button::new("tasks-clear")
					.label(t!("tasks.clear"))
					.ghost()
					.xsmall()
					.disabled(tasks.iter().all(|t| !t.snapshot.state.is_finished()))
					.on_click(cx.listener(|this, _, _, cx| {
						this.model.update(cx, |m, cx| m.clear_finished(cx));
					})),
			)
	}

	fn list(&self, cx: &mut Context<Self>) -> impl IntoElement {
		let theme = cx.theme().clone();
		let rows: Vec<_> = self
			.model
			.read(cx)
			.tasks
			.iter()
			.rev()
			.map(|task| {
				let snapshot = &task.snapshot;
				let id = snapshot.id;
				let badge = state_badge(snapshot.state);
				let selected = self.selected == Some(id);
				v_flex()
					.id(("task", id as usize))
					.px_3()
					.py_1p5()
					.gap_1()
					.cursor_pointer()
					.border_b_1()
					.border_color(theme.border.opacity(0.5))
					.when(selected, |row| row.bg(theme.list_active))
					.hover(|row| row.bg(theme.list_hover))
					.on_click(cx.listener(move |this, _, _, cx| {
						this.selected = Some(id);
						this.follow_log = true;
						cx.notify();
					}))
					.child(
						h_flex()
							.gap_2()
							.child(
								div()
									.flex_1()
									.min_w_0()
									.truncate()
									.child(snapshot.title.clone()),
							)
							.child(badge),
					)
					.when(snapshot.state == TaskState::Running, |row| {
						row.child(match snapshot.progress {
							Some(p) => {
								Progress::new(("task-progress", id as usize)).value(p * 100.)
							}
							None => Progress::new(("task-progress", id as usize)).loading(true),
						})
					})
			})
			.collect();
		v_flex()
			.w(rems(21.5))
			.flex_shrink_0()
			.h_full()
			.border_r_1()
			.border_color(theme.border)
			.child(self.list_toolbar(cx))
			.child(
				v_flex()
					.id("task-list")
					.flex_1()
					.min_h_0()
					.overflow_y_scroll()
					.children(rows),
			)
	}

	fn log(&mut self, cx: &mut Context<Self>) -> AnyElement {
		let model = self.model.read(cx);
		let Some(task) = self.selected.and_then(|id| model.task(id)) else {
			return div()
				.flex_1()
				.flex()
				.items_center()
				.justify_center()
				.text_color(cx.theme().muted_foreground)
				.child(t!("tasks.select").into_owned())
				.into_any_element();
		};
		let id = task.snapshot.id;
		let running = task.snapshot.state == TaskState::Running;
		let lines = task.log.len();
		let outputs = task.snapshot.outputs.clone();
		let log_text: String = task
			.log
			.iter()
			.map(|line| line.text.as_ref())
			.collect::<Vec<_>>()
			.join("\n");
		if self.follow_log && lines != self.shown_lines && lines > 0 {
			self.scroll
				.scroll_to_item(lines - 1, ScrollStrategy::Bottom);
		}
		self.shown_lines = lines;

		let toolbar = toolbar(cx)
			.child(
				Button::new("log-follow")
					.icon(Icon::new(IconName::ArrowDown))
					.ghost()
					.xsmall()
					.selected(self.follow_log)
					.tooltip(t!("tasks.follow"))
					.on_click(cx.listener(|this, _, _, cx| {
						this.follow_log = !this.follow_log;
						cx.notify();
					})),
			)
			.child(
				Button::new("log-copy")
					.icon(Icon::new(IconName::Copy))
					.label(t!("tasks.copy"))
					.ghost()
					.xsmall()
					.on_click(move |_, _, cx| {
						cx.write_to_clipboard(ClipboardItem::new_string(log_text.clone()));
					}),
			)
			.when_some(outputs.first().cloned(), |bar, output| {
				bar.child(
					Button::new("log-output")
						.icon(Icon::new(IconName::FolderOpen))
						.label(t!("tasks.show_output"))
						.ghost()
						.xsmall()
						.on_click(move |_, _, _| crate::widgets::open_folder_of(&output)),
				)
			})
			.child(div().flex_1())
			.when(running, |bar| {
				bar.child(
					Button::new("log-cancel")
						.icon(Icon::new(IconName::Close))
						.label(t!("common.cancel"))
						.danger()
						.xsmall()
						.on_click(cx.listener(move |this, _, _, cx| {
							this.model.read(cx).send(Command::Cancel(id));
						})),
				)
			});

		let list = uniform_list("task-log", lines, cx.processor(Self::render_lines))
			.track_scroll(&self.scroll)
			.size_full()
			.px_3()
			.py_1();
		v_flex()
			.flex_1()
			.min_w_0()
			.h_full()
			.child(toolbar)
			.child(
				div()
					.relative()
					.flex_1()
					.min_h_0()
					.child(list)
					.child(crate::widgets::scrollbar(&self.scroll)),
			)
			.into_any_element()
	}

	fn render_lines(
		&mut self,
		range: Range<usize>,
		_: &mut Window,
		cx: &mut Context<Self>,
	) -> Vec<AnyElement> {
		let theme = cx.theme().clone();
		let model = self.model.read(cx);
		let Some(task) = self.selected.and_then(|id| model.task(id)) else {
			return Vec::new();
		};
		range
			.filter_map(|ix| task.log.get(ix).map(|line| (ix, line)))
			.map(|(ix, line)| render_line(ix, line, &theme, cx))
			.collect()
	}
}

fn render_line(
	ix: usize,
	line: &LogLine,
	colors: &gpui_kit::component::Theme,
	cx: &App,
) -> AnyElement {
	let color = match line.severity {
		Severity::Error => colors.danger,
		Severity::Warning => colors.warning,
		Severity::Normal => colors.foreground,
	};
	h_flex()
		.id(("log-line", ix))
		.w_full()
		.h(px(LINE_HEIGHT * theme::scale(cx)))
		.mono(cx)
		.text_sm()
		.text_color(color)
		.whitespace_nowrap()
		.child(line.text.clone())
		.into_any_element()
}

/// The same height over the list and the log, with or without buttons.
fn toolbar(cx: &App) -> Div {
	h_flex()
		.flex_shrink_0()
		.h(rems(2.25))
		.px_3()
		.gap_2()
		.border_b_1()
		.border_color(cx.theme().border)
}

fn state_badge(state: TaskState) -> Badge {
	match state {
		TaskState::Running => Badge::new(Tone::Accent, t!("tasks.state_running").into_owned()),
		TaskState::Succeeded => Badge::new(Tone::Success, t!("tasks.state_done").into_owned()),
		TaskState::Failed => Badge::new(Tone::Danger, t!("tasks.state_failed").into_owned()),
		TaskState::Cancelled => {
			Badge::new(Tone::Muted, t!("tasks.state_cancelled").into_owned()).hollow()
		}
	}
}

impl Render for TasksPanel {
	fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
		let list = self.list(cx).into_any_element();
		let log = self.log(cx);
		panel(cx)
			.mx_2()
			.mt_2()
			.h(px(PANEL_HEIGHT))
			.flex_shrink_0()
			.child(h_flex().size_full().child(list).child(log))
	}
}
