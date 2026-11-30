use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::dialog::DialogFooter;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::{ActiveTheme, Icon, Sizable, WindowExt, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use rust_i18n::t;
use s4mm_core::Command;
use s4mm_core::installed::Source;
use s4mm_core::links::{self, Choice, SEPARATE};

use crate::model::Model;
use crate::widgets::{self, hint, shorten_middle};

/// Search results past this many are left out; the search narrows them.
const MAX_FOUND: usize = 200;

/// Which of a mod page's files to install, grouped by the page's own sections.
pub struct LinkChoiceDialog {
	model: Entity<Model>,
	user_dir: PathBuf,
	url: String,
	title: String,
	choices: Arc<Vec<Choice>>,
	filter: Entity<InputState>,
	selected: usize,
	/// Install beside the page's mod instead of over it; follows the pick until changed.
	separate: bool,
	open: HashSet<String>,
	/// The middle number of the game's version, 128 for 1.128.
	game: Option<u32>,
	/// The library mod this page already installed, which a version would replace.
	installed: Option<String>,
	_subscription: Subscription,
}

impl LinkChoiceDialog {
	fn new(
		model: Entity<Model>,
		user_dir: PathBuf,
		url: String,
		title: String,
		choices: Arc<Vec<Choice>>,
		window: &mut Window,
		cx: &mut Context<Self>,
	) -> Self {
		let filter = widgets::new_input("", t!("linkpick.search").into_owned(), window, cx);
		let subscription = cx.subscribe(&filter, |_, _, event: &InputEvent, cx| {
			if matches!(event, InputEvent::Change) {
				cx.notify();
			}
		});
		let state = model.read(cx);
		let game = state
			.game
			.as_ref()
			.and_then(|g| g.version.as_deref())
			.and_then(|v| v.split('.').nth(1))
			.and_then(|minor| minor.parse().ok());
		let installed = state.library.as_ref().and_then(|library| {
			library
				.mods
				.iter()
				.find(|m| match &m.source {
					Some(Source::Link { url: source, pick }) => {
						source.trim() == url.trim()
							&& !pick.as_deref().is_some_and(|p| p.starts_with(SEPARATE))
					}
					_ => false,
				})
				.map(|m| m.name.clone())
		});
		let separate = choices.first().is_some_and(|c| c.separate);
		Self {
			model,
			user_dir,
			url,
			title,
			choices,
			filter,
			selected: 0,
			separate,
			open: HashSet::new(),
			game,
			installed,
			_subscription: subscription,
		}
	}

	fn select(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
		self.selected = ix;
		self.separate = self.choices.get(ix).is_some_and(|c| c.separate);
		cx.notify();
		window.refresh();
	}

	fn install(&self, cx: &App) {
		let Some(choice) = self.choices.get(self.selected) else {
			return;
		};
		let pick = if self.separate {
			format!("{SEPARATE}{}", choice.key)
		} else {
			choice.key.clone()
		};
		self.model.read(cx).send(Command::InstallLink {
			user_dir: self.user_dir.clone(),
			url: self.url.clone(),
			pick: Some(pick),
		});
	}

	fn label(choice: &Choice) -> String {
		match (choice.main, choice.label.is_empty()) {
			(true, true) => t!("linkpick.main").into_owned(),
			(true, false) => t!("linkpick.main_with", label = choice.label).into_owned(),
			(false, true) => t!("linkpick.unnamed").into_owned(),
			(false, false) => choice.label.clone(),
		}
	}

	fn row(&self, id: ElementId, ix: usize, cx: &mut Context<Self>) -> AnyElement {
		let theme = cx.theme().clone();
		let choice = &self.choices[ix];
		let chosen = ix == self.selected;
		let host = links::host_of(&choice.link).map_or("", links::Host::label);
		let games = choice.games.map(|(from, to)| {
			let range = if to == u32::MAX {
				format!("1.{from}+")
			} else {
				format!("1.{from}-1.{to}")
			};
			let fits = self.game.map(|g| g >= from && g <= to);
			(range, fits)
		});
		let tag = |text: String, color: Hsla| {
			div()
				.flex_shrink_0()
				.px_1p5()
				.rounded(theme.radius)
				.bg(color.opacity(0.12))
				.text_color(color)
				.child(text)
		};
		v_flex()
			.id(id)
			.gap_0p5()
			.p_2()
			.rounded(theme.radius)
			.border_1()
			.border_color(if chosen { theme.primary } else { theme.border })
			.when(chosen, |this| this.bg(theme.primary.opacity(0.08)))
			.when(games.as_ref().is_some_and(|g| g.1 == Some(false)), |this| {
				this.opacity(0.6)
			})
			.cursor_pointer()
			.on_click(cx.listener(move |this, _, window, cx| this.select(ix, window, cx)))
			.child(
				div()
					.text_sm()
					.whitespace_normal()
					.child(Self::label(choice)),
			)
			.child(
				h_flex()
					.gap_2()
					.text_xs()
					.text_color(theme.muted_foreground)
					.child(
						div()
							.flex_1()
							.min_w_0()
							.truncate()
							.child(format!("{host}: {}", shorten_middle(&choice.link, 56))),
					)
					.when_some(games, |this, (range, fits)| {
						let (text, color) = match fits {
							Some(true) => (t!("linkpick.fits", range = range), theme.success),
							Some(false) => (
								t!("linkpick.other_game", range = range),
								theme.muted_foreground,
							),
							None => (
								t!("linkpick.for_game", range = range),
								theme.muted_foreground,
							),
						};
						this.child(tag(text.into_owned(), color))
					})
					.when(choice.separate, |this| {
						this.child(tag(t!("linkpick.tag_separate").into_owned(), theme.info))
					}),
			)
			.into_any_element()
	}

	fn header(&self, name: &str, count: usize, cx: &mut Context<Self>) -> AnyElement {
		let open = self.open.contains(name);
		let key = name.to_owned();
		let shown = if name.is_empty() {
			t!("linkpick.other").into_owned()
		} else {
			name.to_owned()
		};
		h_flex()
			.id(SharedString::from(format!("link-section-{name}")))
			.gap_1()
			.py_1()
			.cursor_pointer()
			.text_sm()
			.font_weight(FontWeight::SEMIBOLD)
			.child(
				Icon::new(if open {
					IconName::ChevronDown
				} else {
					IconName::ChevronRight
				})
				.small(),
			)
			.child(div().flex_1().min_w_0().truncate().child(shown))
			.child(
				div()
					.text_color(cx.theme().muted_foreground)
					.child(count.to_string()),
			)
			.on_click(cx.listener(move |this, _, _, cx| {
				if !this.open.remove(&key) {
					this.open.insert(key.clone());
				}
				cx.notify();
			}))
			.into_any_element()
	}

	fn list(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
		let query = widgets::text(&self.filter, cx).to_lowercase();
		let words: Vec<&str> = query.split_whitespace().collect();
		let mut out = Vec::new();
		if !words.is_empty() {
			let found: Vec<usize> = (0..self.choices.len())
				.filter(|&ix| {
					let c = &self.choices[ix];
					let text =
						format!("{} {} {}", Self::label(c), c.section, c.link).to_lowercase();
					words.iter().all(|w| text.contains(w))
				})
				.take(MAX_FOUND)
				.collect();
			if found.is_empty() {
				out.push(hint(t!("linkpick.nothing").into_owned(), cx).into_any_element());
			}
			for ix in found {
				out.push(self.row(("link-found", ix).into(), ix, cx));
			}
			return out;
		}
		let recommended: Vec<usize> = (0..self.choices.len())
			.filter(|&ix| self.choices[ix].recommended)
			.collect();
		if !recommended.is_empty() {
			out.push(
				div()
					.py_1()
					.text_sm()
					.font_weight(FontWeight::SEMIBOLD)
					.child(t!("linkpick.recommended").into_owned())
					.into_any_element(),
			);
			for &ix in &recommended {
				out.push(self.row(("link-rec", ix).into(), ix, cx));
			}
		}
		// Sections in page order; the button already sits among the recommended.
		let mut sections: Vec<(String, Vec<usize>)> = Vec::new();
		for (ix, choice) in self.choices.iter().enumerate() {
			if choice.main {
				continue;
			}
			match sections
				.iter_mut()
				.find(|(name, _)| *name == choice.section)
			{
				Some((_, list)) => list.push(ix),
				None => sections.push((choice.section.clone(), vec![ix])),
			}
		}
		// With nothing to fold away, a short list shows open.
		let few = recommended.is_empty() && self.choices.len() <= 8;
		for (name, list) in sections {
			if !few {
				out.push(self.header(&name, list.len(), cx));
			}
			if few || self.open.contains(&name) {
				for ix in list {
					out.push(self.row(("link-choice", ix).into(), ix, cx));
				}
			}
		}
		out
	}

	/// What pressing Install will do, so a translation does not quietly replace the mod.
	fn outcome(&self) -> String {
		let Some(choice) = self.choices.get(self.selected) else {
			return String::new();
		};
		if self.separate {
			let name = if choice.title.is_empty() {
				Self::label(choice)
			} else {
				choice.title.clone()
			};
			return t!("linkpick.will_add", name = name).into_owned();
		}
		match &self.installed {
			Some(name) => t!("linkpick.will_replace", name = name).into_owned(),
			None => t!("linkpick.will_install", name = self.title).into_owned(),
		}
	}
}

impl Render for LinkChoiceDialog {
	fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
		let list = self.list(cx);
		let theme = cx.theme().clone();
		v_flex()
			.gap_2()
			.child(hint(t!("linkpick.hint").into_owned(), cx))
			.child(Input::new(&self.filter).small())
			.child(
				v_flex()
					.id("link-choices")
					.h(px(400.))
					.gap_1p5()
					.pr_3()
					.children(list)
					.overflow_y_scrollbar(),
			)
			.child(
				h_flex()
					.gap_3()
					.pt_1()
					.child(
						Checkbox::new("link-separate")
							.label(t!("linkpick.separate").into_owned())
							.checked(self.separate)
							.on_click(cx.listener(|this, checked: &bool, window, cx| {
								this.separate = *checked;
								cx.notify();
								window.refresh();
							})),
					)
					.child(
						div()
							.flex_1()
							.min_w_0()
							.text_sm()
							.text_color(theme.muted_foreground)
							.whitespace_normal()
							.child(self.outcome()),
					),
			)
	}
}

/// Asks which of a mod page's files to install; the site's button is picked to start with.
pub fn open(
	model: Entity<Model>,
	user_dir: PathBuf,
	url: String,
	title: String,
	choices: Arc<Vec<Choice>>,
	window: &mut Window,
	cx: &mut App,
) {
	let heading = t!("linkpick.title", name = title).into_owned();
	let view = cx.new(|cx| LinkChoiceDialog::new(model, user_dir, url, title, choices, window, cx));
	window.open_dialog(cx, move |dialog, _, _| {
		let install = view.clone();
		dialog
			.title(heading.clone())
			.w(px(680.))
			.child(view.clone())
			.footer(
				DialogFooter::new()
					.child(
						Button::new("link-choice-cancel")
							.label(t!("common.cancel"))
							.outline()
							.on_click(|_, window, cx| window.close_dialog(cx)),
					)
					.child(
						Button::new("link-choice-ok")
							.label(t!("mods.link_install"))
							.primary()
							.on_click(move |_, window, cx| {
								install.read(cx).install(cx);
								window.close_dialog(cx);
							}),
					),
			)
	});
}
