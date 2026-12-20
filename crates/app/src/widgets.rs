//! Pieces every page builds with.

use std::path::{Path, PathBuf};

use gpui_kit::component::button::Button;
use gpui_kit::component::input::InputState;
use gpui_kit::component::scroll::Scrollbar;
use gpui_kit::component::{ActiveTheme, Selectable, Sizable, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use jonny_rust_ui::badge::Tone;
use rust_i18n::t;

/// A message over a page with its own buttons, tinted by `tone`.
pub fn notice(tone: Tone, cx: &App) -> Div {
	let theme = cx.theme();
	let color = tone.color(cx);
	div()
		.flex_shrink_0()
		.px_3()
		.py_2()
		.rounded(theme.radius)
		.border_1()
		.border_color(color.opacity(0.5))
		.bg(color.opacity(0.08))
		.text_sm()
}

/// `notice` with a text and what to do about it.
pub fn notice_row(tone: Tone, text: String, button: Button, cx: &App) -> Div {
	notice(tone, cx).child(
		h_flex()
			.gap_3()
			.child(div().flex_1().min_w_0().child(text))
			.child(button.flex_shrink_0().small()),
	)
}

/// A vertical scrollbar over the right edge of a `relative` list.
pub fn scrollbar(handle: &UniformListScrollHandle) -> Div {
	div()
		.absolute()
		.top_0()
		.right_0()
		.bottom_0()
		.w(Scrollbar::width())
		.child(Scrollbar::vertical(handle).viewport_from_layout())
}

/// A title over a part of a page.
pub fn heading(text: impl Into<SharedString>) -> Div {
	div().font_weight(FontWeight::SEMIBOLD).child(text.into())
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

/// One of many filters that wrap over several rows; `segments` can't.
pub fn chip(id: impl Into<ElementId>, label: impl Into<SharedString>, selected: bool) -> Button {
	Button::new(id)
		.label(label)
		.small()
		.outline()
		.selected(selected)
}

pub fn open_with_desktop(target: impl AsRef<std::ffi::OsStr>) {
	let target = target.as_ref();
	if let Err(e) = std::process::Command::new("xdg-open").arg(target).spawn() {
		tracing::warn!("could not open {}: {e}", target.to_string_lossy());
	}
}

/// Opens the file's folder with the file selected, or just the folder if the file manager can't.
pub fn show_in_folder(path: &Path) {
	let uri = file_uri(path);
	let shown = std::process::Command::new("dbus-send")
		.args([
			"--session",
			"--dest=org.freedesktop.FileManager1",
			"--type=method_call",
			"/org/freedesktop/FileManager1",
			"org.freedesktop.FileManager1.ShowItems",
			&format!("array:string:{uri}"),
			"string:",
		])
		.stdout(std::process::Stdio::null())
		.stderr(std::process::Stdio::null())
		.status()
		.is_ok_and(|s| s.success());
	if !shown {
		open_folder_of(path);
	}
}

pub fn open_folder_of(path: &Path) {
	if path.is_dir() {
		open_with_desktop(path);
	} else if let Some(parent) = path.parent() {
		open_with_desktop(parent);
	}
}

/// Commas are escaped too: dbus-send splits array items on them.
fn file_uri(path: &Path) -> String {
	use std::os::unix::ffi::OsStrExt;

	let mut uri = String::from("file://");
	for &byte in path.as_os_str().as_bytes() {
		if byte.is_ascii_alphanumeric() || b"/-_.~".contains(&byte) {
			uri.push(byte as char);
		} else {
			uri.push_str(&format!("%{byte:02X}"));
		}
	}
	uri
}

/// The trimmed text of an input.
pub fn text(input: &Entity<InputState>, cx: &App) -> String {
	input.read(cx).value().trim().to_owned()
}

pub fn set_text(input: &Entity<InputState>, value: String, window: &mut Window, cx: &mut App) {
	input.update(cx, |state, cx| state.set_value(value, window, cx));
}

pub fn new_input(
	value: &str,
	placeholder: String,
	window: &mut Window,
	cx: &mut App,
) -> Entity<InputState> {
	let value = value.to_owned();
	cx.new(|cx| {
		InputState::new(window, cx)
			.placeholder(placeholder)
			.default_value(value)
	})
}

/// A dialog with one text field; `on_ok` gets the trimmed text.
pub fn ask_text(
	input: &Entity<InputState>,
	title: String,
	initial: String,
	ok: String,
	on_ok: impl Fn(String, &mut App) + 'static,
	window: &mut Window,
	cx: &mut App,
) {
	use gpui_kit::component::WindowExt;
	use gpui_kit::component::button::ButtonVariants;
	use gpui_kit::component::dialog::DialogFooter;
	use gpui_kit::component::input::Input;

	set_text(input, initial, window, cx);
	let input = input.clone();
	let on_ok = std::rc::Rc::new(on_ok);
	let focus = std::cell::Cell::new(true);
	// Opened on the next frame: a menu that opens this dialog is still closing now.
	window.defer(cx, move |window, cx| {
		// Enter in the field does what the button does; the dialog owns the subscription,
		// so it ends when the dialog closes.
		let enter = {
			let on_ok = on_ok.clone();
			window.subscribe(
				&input,
				cx,
				move |input, event: &gpui_kit::component::input::InputEvent, window, cx| {
					if matches!(
						event,
						gpui_kit::component::input::InputEvent::PressEnter { .. }
					) {
						let text = input.read(cx).value().trim().to_owned();
						on_ok(text, cx);
						window.close_dialog(cx);
					}
				},
			)
		};
		window.open_dialog(cx, move |dialog, window, cx| {
			let _ = &enter;
			if focus.replace(false) {
				input.focus_handle(cx).focus(window, cx);
			}
			let (field, submit) = (input.clone(), on_ok.clone());
			// Lines after the first are shown as a list under the title.
			let mut lines = title.lines();
			let heading = lines.next().unwrap_or_default().to_owned();
			let theme = cx.theme().clone();
			let items = lines.filter(|l| !l.trim().is_empty()).map(|line| {
				h_flex()
					.gap_2()
					.items_start()
					.child(
						div()
							.mt(px(7.))
							.size(px(4.))
							.flex_shrink_0()
							.rounded_full()
							.bg(theme.muted_foreground),
					)
					.child(
						div()
							.flex_1()
							.min_w_0()
							.whitespace_normal()
							.text_sm()
							.child(line.trim().to_owned()),
					)
			});
			dialog
				.title(heading)
				.w(px(440.))
				.child(v_flex().gap_1().mb_2().children(items))
				.child(Input::new(&input))
				.footer(
					DialogFooter::new()
						.child(
							Button::new("ask-cancel")
								.label(t!("common.cancel"))
								.outline()
								.on_click(|_, window, cx| window.close_dialog(cx)),
						)
						.child(Button::new("ask-ok").label(ok.clone()).primary().on_click(
							move |_, window, cx| {
								let text = field.read(cx).value().trim().to_owned();
								submit(text, cx);
								window.close_dialog(cx);
							},
						)),
				)
		});
	});
}

/// A yes or no dialog; `on_ok` runs on yes.
pub fn confirm(
	title: String,
	text: String,
	ok: String,
	danger: bool,
	on_ok: impl Fn(&mut App) + 'static,
	window: &mut Window,
	cx: &mut App,
) {
	use gpui_kit::component::WindowExt;
	use gpui_kit::component::button::ButtonVariants;
	use gpui_kit::component::dialog::DialogFooter;

	let on_ok = std::rc::Rc::new(on_ok);
	// Opened on the next frame: a menu that opens this dialog is still closing now.
	window.defer(cx, move |window, cx| {
		window.open_dialog(cx, move |dialog, _, _| {
			let on_ok = on_ok.clone();
			let button = Button::new("confirm-ok").label(ok.clone());
			let button = if danger {
				button.danger()
			} else {
				button.primary()
			};
			dialog
				.title(title.clone())
				.w(px(480.))
				.child(div().whitespace_normal().child(text.clone()))
				.footer(
					DialogFooter::new()
						.child(
							Button::new("confirm-cancel")
								.label(t!("common.cancel"))
								.outline()
								.on_click(|_, window, cx| window.close_dialog(cx)),
						)
						.child(button.on_click(move |_, window, cx| {
							on_ok(cx);
							window.close_dialog(cx);
						})),
				)
		});
	});
}

/// Opens the system file picker for several files.
pub fn pick_files<V: 'static>(
	window: &mut Window,
	cx: &mut Context<V>,
	on_pick: impl FnOnce(&mut V, Vec<PathBuf>, &mut Window, &mut Context<V>) + 'static,
) {
	let paths = cx.prompt_for_paths(PathPromptOptions {
		files: true,
		directories: false,
		multiple: true,
		prompt: None,
	});
	cx.spawn_in(window, async move |this, cx| {
		if let Ok(Ok(Some(paths))) = paths.await
			&& !paths.is_empty()
		{
			let _ = this.update_in(cx, |this, window, cx| on_pick(this, paths, window, cx));
		}
	})
	.detach();
}

/// Opens the system folder picker; `on_pick` gets the chosen folder.
pub fn pick_folder<V: 'static>(
	window: &mut Window,
	cx: &mut Context<V>,
	on_pick: impl FnOnce(&mut V, PathBuf, &mut Window, &mut Context<V>) + 'static,
) {
	let paths = cx.prompt_for_paths(PathPromptOptions {
		files: false,
		directories: true,
		multiple: false,
		prompt: None,
	});
	cx.spawn_in(window, async move |this, cx| {
		if let Ok(Ok(Some(mut paths))) = paths.await
			&& let Some(path) = paths.pop()
		{
			let _ = this.update_in(cx, |this, window, cx| on_pick(this, path, window, cx));
		}
	})
	.detach();
}

/// Cuts the middle out of a long text, keeping both ends.
pub fn shorten_middle(text: &str, max: usize) -> String {
	let chars: Vec<char> = text.chars().collect();
	if chars.len() <= max || max < 8 {
		return text.to_owned();
	}
	let keep = max - 3;
	let head: String = chars[..keep / 2].iter().collect();
	let tail: String = chars[chars.len() - (keep - keep / 2)..].iter().collect();
	format!("{head}...{tail}")
}

/// The format of an image file by its first bytes, for the ones gpui shows.
pub fn image_format(data: &[u8]) -> Option<ImageFormat> {
	if data.starts_with(b"\x89PNG") {
		Some(ImageFormat::Png)
	} else if data.starts_with(&[0xff, 0xd8, 0xff]) {
		Some(ImageFormat::Jpeg)
	} else if data.starts_with(b"GIF8") {
		Some(ImageFormat::Gif)
	} else if data.starts_with(b"BM") {
		Some(ImageFormat::Bmp)
	} else if data.len() > 12 && data.starts_with(b"RIFF") && &data[8..12] == b"WEBP" {
		Some(ImageFormat::Webp)
	} else {
		None
	}
}

pub fn file_name(path: &Path) -> String {
	path.file_name()
		.map(|n| n.to_string_lossy().into_owned())
		.unwrap_or_else(|| path.display().to_string())
}

pub fn format_size(bytes: u64) -> String {
	const UNITS: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
	let mut value = bytes as f64;
	let mut unit = 0;
	while value >= 1024. && unit + 1 < UNITS.len() {
		value /= 1024.;
		unit += 1;
	}
	if unit == 0 {
		format!("{bytes} B")
	} else {
		format!("{value:.1} {}", UNITS[unit])
	}
}

pub fn format_date(unix: i64) -> String {
	chrono::DateTime::from_timestamp(unix, 0)
		.map(|t| {
			t.with_timezone(&chrono::Local)
				.format("%Y-%m-%d")
				.to_string()
		})
		.unwrap_or_default()
}

#[cfg(test)]
mod tests {
	use super::*;
	// gpui_kit's prelude has a `test` attribute of its own.
	use ::core::prelude::v1::test;

	#[test]
	fn uris() {
		assert_eq!(
			file_uri(Path::new("/a b/Kritical´s, x.package")),
			"file:///a%20b/Kritical%C2%B4s%2C%20x.package"
		);
	}

	#[test]
	fn shortens() {
		assert_eq!(shorten_middle("abcdefghijklmnop", 11), "abcd...mnop");
		assert_eq!(shorten_middle("short", 11), "short");
	}

	#[test]
	fn sizes() {
		assert_eq!(format_size(512), "512 B");
		assert_eq!(format_size(1536), "1.5 KiB");
		assert_eq!(format_size(3 * 1024 * 1024 * 1024), "3.0 GiB");
	}
}
