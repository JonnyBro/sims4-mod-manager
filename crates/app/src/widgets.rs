//! Pieces every page builds with.

use std::path::Path;

use gpui_kit::component::button::Button;
use gpui_kit::component::{ActiveTheme, Selectable, Sizable, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;

/// A page's heading and the line under it.
pub fn page_header(title: String, subtitle: Option<String>, cx: &App) -> Div {
	v_flex()
		.gap_1()
		.child(
			div()
				.text_xl()
				.font_weight(FontWeight::SEMIBOLD)
				.child(title),
		)
		.when_some(subtitle, |this, subtitle| {
			this.child(
				div()
					.text_sm()
					.text_color(cx.theme().muted_foreground)
					.child(subtitle),
			)
		})
}

/// A label on the left, its control on the right.
pub fn field(label: String, control: impl IntoElement, cx: &App) -> Div {
	h_flex()
		.gap_4()
		.items_center()
		.child(
			div()
				.w(px(180.))
				.flex_shrink_0()
				.text_color(cx.theme().muted_foreground)
				.child(label),
		)
		.child(div().flex_1().min_w_0().child(control))
}

pub fn hint(text: impl Into<SharedString>, cx: &App) -> Div {
	div()
		.text_sm()
		.text_color(cx.theme().muted_foreground)
		.child(text.into())
}

pub fn empty_state(text: impl Into<SharedString>, cx: &App) -> AnyElement {
	// gpui wraps text only at a known width; without w_full it spills over its neighbours.
	div()
		.size_full()
		.flex()
		.items_center()
		.justify_center()
		.p_4()
		.child(
			div()
				.w_full()
				.text_center()
				.text_sm()
				.text_color(cx.theme().muted_foreground)
				.child(text.into()),
		)
		.into_any_element()
}

/// One button of a group where one is selected.
pub fn choice(id: impl Into<ElementId>, label: impl Into<SharedString>, selected: bool) -> Button {
	Button::new(id)
		.label(label)
		.small()
		.outline()
		.selected(selected)
}

/// Opens a file, folder or link with the desktop's default program.
pub fn open_with_desktop(target: impl AsRef<std::ffi::OsStr>) {
	let target = target.as_ref();
	if let Err(e) = std::process::Command::new("xdg-open").arg(target).spawn() {
		tracing::warn!("could not open {}: {e}", target.to_string_lossy());
	}
}

pub fn open_folder_of(path: &Path) {
	if path.is_dir() {
		open_with_desktop(path);
	} else if let Some(parent) = path.parent() {
		open_with_desktop(parent);
	}
}
