use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::{ActiveTheme, Sizable, WindowExt, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use rust_i18n::t;
use s4mm_core::settings::{Language, Theme};

use crate::model::Model;
use crate::theme::Mono;
use crate::widgets::{self, choice, field, hint, page_header};

pub struct SettingsView {
	model: Entity<Model>,
	cf_key: Entity<InputState>,
	_subscriptions: Vec<Subscription>,
}

impl SettingsView {
	pub fn new(model: Entity<Model>, window: &mut Window, cx: &mut Context<Self>) -> Self {
		let key = model.read(cx).settings.curseforge_key.clone();
		let cf_key =
			widgets::new_input(&key, t!("set.cf_key_placeholder").into_owned(), window, cx);
		let subscriptions = vec![
			cx.observe(&model, |_, _, cx| cx.notify()),
			cx.subscribe(&cf_key, |this, input, event: &InputEvent, cx| {
				if matches!(event, InputEvent::Blur | InputEvent::PressEnter { .. }) {
					let text = input.read(cx).value().trim().to_owned();
					this.model.update(cx, |m, cx| {
						if m.settings.curseforge_key != text {
							m.update_settings(|s| s.curseforge_key = text, cx);
						}
					});
				}
			}),
		];
		Self {
			model,
			cf_key,
			_subscriptions: subscriptions,
		}
	}

	fn set_language(&mut self, language: Language, window: &mut Window, cx: &mut Context<Self>) {
		rust_i18n::set_locale(language.locale());
		self.model
			.update(cx, |m, cx| m.update_settings(|s| s.language = language, cx));
		window.refresh();
	}

	fn set_appearance(
		&mut self,
		change: impl FnOnce(&mut s4mm_core::Settings),
		window: &mut Window,
		cx: &mut Context<Self>,
	) {
		self.model.update(cx, |m, cx| m.update_settings(change, cx));
		let settings = self.model.read(cx).settings.clone();
		crate::theme::apply(&settings, window, cx);
		window.refresh();
	}

	fn game_folders(&self, cx: &mut Context<Self>) -> AnyElement {
		let theme = cx.theme().clone();
		let dirs = self.model.read(cx).settings.custom_game_dirs.clone();
		let rows = dirs.into_iter().enumerate().map(|(ix, dir)| {
			let shown = dir.display().to_string();
			h_flex()
				.gap_2()
				.child(
					div()
						.flex_1()
						.min_w_0()
						.truncate()
						.mono(cx)
						.text_sm()
						.child(shown),
				)
				.child(
					Button::new(("game-dir-remove", ix))
						.label(t!("set.desktop_remove"))
						.small()
						.ghost()
						.on_click(cx.listener(move |this, _, _, cx| {
							let dir = dir.clone();
							this.model.update(cx, |m, cx| {
								m.update_game_settings(
									|s| s.custom_game_dirs.retain(|d| *d != dir),
									cx,
								)
							});
						})),
				)
		});
		v_flex()
			.gap_2()
			.children(rows)
			.child(
				h_flex()
					.gap_2()
					.child(
						Button::new("game-dir-add")
							.label(t!("set.game_add"))
							.small()
							.outline()
							.on_click(cx.listener(|_, _, window, cx| {
								widgets::pick_folder(window, cx, |this: &mut Self, dir, _, cx| {
									let dir = s4mm_core::game::user_dir_of(&dir);
									this.model.update(cx, |m, cx| {
										m.update_game_settings(
											|s| {
												if !s.custom_game_dirs.contains(&dir) {
													s.custom_game_dirs.push(dir.clone());
												}
												s.current_game = Some(dir);
											},
											cx,
										)
									});
								});
							})),
					)
					.child(
						Button::new("game-rescan")
							.label(t!("set.game_rescan"))
							.small()
							.ghost()
							.on_click(cx.listener(|this, _, _, cx| {
								this.model.read(cx).send(s4mm_core::Command::RefreshGames);
							})),
					),
			)
			.text_color(theme.foreground)
			.into_any_element()
	}

	/// The folder the browser saves into, watched for files that must come from a website.
	fn downloads_row(&self, cx: &mut Context<Self>) -> AnyElement {
		let settings = &self.model.read(cx).settings;
		let custom = settings.downloads_dir.is_some();
		let shown = settings
			.downloads_dir()
			.map(|d| d.display().to_string())
			.unwrap_or_else(|| t!("set.downloads_none").into_owned());
		h_flex()
			.gap_2()
			.child(
				div()
					.flex_1()
					.min_w_0()
					.truncate()
					.mono(cx)
					.text_sm()
					.child(shown),
			)
			.child(
				Button::new("downloads-pick")
					.label(t!("set.pick"))
					.small()
					.outline()
					.on_click(cx.listener(|_, _, window, cx| {
						widgets::pick_folder(window, cx, |this: &mut Self, dir, _, cx| {
							this.model.update(cx, |m, cx| {
								m.update_settings(|s| s.downloads_dir = Some(dir), cx)
							});
						});
					})),
			)
			.when(custom, |this| {
				this.child(
					Button::new("downloads-reset")
						.label(t!("set.default"))
						.small()
						.ghost()
						.on_click(cx.listener(|this, _, _, cx| {
							this.model.update(cx, |m, cx| {
								m.update_settings(|s| s.downloads_dir = None, cx)
							});
						})),
				)
			})
			.into_any_element()
	}

	fn desktop_buttons(&self, cx: &mut Context<Self>) -> AnyElement {
		let installed = crate::desktop::is_installed();
		let run = |install: bool| {
			move |_: &mut Self, _: &ClickEvent, window: &mut Window, cx: &mut Context<Self>| {
				let result = if install {
					crate::desktop::install()
				} else {
					crate::desktop::uninstall()
				};
				let note = match result {
					Ok(()) if install => {
						Notification::success(t!("set.desktop_added").into_owned())
					}
					Ok(()) => Notification::info(t!("set.desktop_removed").into_owned()),
					Err(e) => Notification::error(e),
				};
				window.push_notification(note, cx);
				cx.notify();
			}
		};
		h_flex()
			.gap_2()
			.child(
				Button::new("desktop-install")
					.small()
					.outline()
					.label(if installed {
						t!("set.desktop_update")
					} else {
						t!("set.desktop_add")
					})
					.on_click(cx.listener(run(true))),
			)
			.when(installed, |this| {
				this.child(
					Button::new("desktop-remove")
						.small()
						.ghost()
						.label(t!("set.desktop_remove"))
						.on_click(cx.listener(run(false))),
				)
			})
			.into_any_element()
	}

	/// A card per scheme of one mode, drawn in its own colors.
	fn scheme_picker(&self, dark: bool, cx: &mut Context<Self>) -> AnyElement {
		let theme = cx.theme().clone();
		let settings = &self.model.read(cx).settings;
		let (current, default) = if dark {
			(settings.dark_scheme.as_str(), crate::theme::DEFAULT_DARK)
		} else {
			(settings.light_scheme.as_str(), crate::theme::DEFAULT_LIGHT)
		};
		let current = if current.is_empty() { default } else { current };
		let mode = settings.theme;
		let cards = crate::theme::schemes()
			.iter()
			.filter(|s| s.dark == dark)
			.enumerate()
			.map(|(ix, scheme)| {
				let selected = scheme.name == current;
				// The scheme of the other mode is remembered, shown fainter.
				let in_use = selected
					&& match mode {
						Theme::System => true,
						Theme::Dark => dark,
						Theme::Light => !dark,
					};
				let label = if scheme.name == default {
					t!("set.scheme_default").into_owned()
				} else {
					scheme.name.clone()
				};
				let name = scheme.name.clone();
				let line = |width: f32| {
					div()
						.h(px(4.))
						.w(px(width))
						.rounded_full()
						.bg(scheme.foreground.opacity(0.6))
				};
				v_flex()
					.id((if dark { "dark-scheme" } else { "light-scheme" }, ix))
					.w(px(150.))
					.gap_1()
					.p_1()
					.rounded(theme.radius_lg)
					.border_2()
					.border_color(if in_use {
						theme.primary
					} else if selected {
						theme.muted_foreground.opacity(0.4)
					} else {
						theme.transparent
					})
					.cursor_pointer()
					.hover(|s| s.bg(theme.list_hover))
					.on_click(cx.listener(move |this, _, window, cx| {
						let name = name.clone();
						this.set_appearance(
							|s| {
								if dark {
									s.dark_scheme = name;
								} else {
									s.light_scheme = name;
								}
							},
							window,
							cx,
						);
					}))
					.child(
						h_flex()
							.h(px(64.))
							.rounded(theme.radius)
							.overflow_hidden()
							.border_1()
							.border_color(theme.border)
							.bg(scheme.background)
							.child(div().w(px(36.)).h_full().bg(scheme.surface))
							.child(
								v_flex()
									.flex_1()
									.p_2()
									.gap_1p5()
									.child(line(70.))
									.child(line(50.))
									.child(
										div()
											.mt_1()
											.h(px(12.))
											.w(px(40.))
											.rounded(px(3.))
											.bg(scheme.accent),
									),
							),
					)
					.child(div().px_1().text_sm().truncate().child(label))
			});
		h_flex()
			.gap_2()
			.flex_wrap()
			.children(cards)
			.into_any_element()
	}
}

impl Render for SettingsView {
	fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
		let settings = self.model.read(cx).settings.clone();
		let languages = h_flex().gap_1().children(
			[
				(
					"lang-system",
					Language::System,
					t!("set.language_system").into_owned(),
				),
				// Language names stay in their own language.
				("lang-en", Language::English, "English".to_owned()),
				("lang-ru", Language::Russian, "Русский".to_owned()),
			]
			.into_iter()
			.map(|(id, value, label)| {
				choice(id, label, settings.language == value).on_click(
					cx.listener(move |this, _, window, cx| this.set_language(value, window, cx)),
				)
			}),
		);
		let themes = h_flex().gap_1().children(
			[
				("theme-system", Theme::System, t!("set.theme_system")),
				("theme-dark", Theme::Dark, t!("set.theme_dark")),
				("theme-light", Theme::Light, t!("set.theme_light")),
			]
			.into_iter()
			.map(|(id, value, label)| {
				choice(id, label.into_owned(), settings.theme == value).on_click(cx.listener(
					move |this, _, window, cx| this.set_appearance(|s| s.theme = value, window, cx),
				))
			}),
		);

		let desktop = self.desktop_buttons(cx);
		let section = |title: String| div().pt_2().font_weight(FontWeight::SEMIBOLD).child(title);
		v_flex()
			.size_full()
			.p_5()
			.gap_4()
			.child(page_header(t!("page.settings").into_owned(), None, cx))
			.child(section(t!("set.appearance").into_owned()))
			.child(field(t!("set.language").into_owned(), languages, cx))
			.child(field(t!("set.theme").into_owned(), themes, cx))
			.child(scheme_row(
				t!("set.dark_scheme").into_owned(),
				self.scheme_picker(true, cx),
				cx,
			))
			.child(scheme_row(
				t!("set.light_scheme").into_owned(),
				self.scheme_picker(false, cx),
				cx,
			))
			.child(section(t!("set.game").into_owned()))
			.child(scheme_row(
				t!("set.game_folders").into_owned(),
				self.game_folders(cx),
				cx,
			))
			.child(hint(t!("set.game_hint"), cx))
			.child(field(
				t!("set.downloads").into_owned(),
				self.downloads_row(cx),
				cx,
			))
			.child(hint(t!("set.downloads_hint"), cx))
			.child(section("CurseForge".into()))
			.child(field(
				t!("set.cf_key").into_owned(),
				Input::new(&self.cf_key).small().mask_toggle(),
				cx,
			))
			.child(hint(
				if s4mm_core::curseforge::built_in_key().is_some() {
					t!("set.cf_key_hint_built_in")
				} else {
					t!("set.cf_key_hint")
				},
				cx,
			))
			.child(section(t!("set.app").into_owned()))
			.child(field(
				t!("set.updates").into_owned(),
				Checkbox::new("check-updates")
					.label(t!("set.check_updates").into_owned())
					.checked(!settings.skip_update_check)
					.on_click(cx.listener(|this, checked: &bool, _, cx| {
						let skip = !*checked;
						this.model.update(cx, |m, cx| {
							m.update_settings(|s| s.skip_update_check = skip, cx)
						});
					})),
				cx,
			))
			.child(field(t!("set.desktop").into_owned(), desktop, cx))
			.child(hint(t!("set.desktop_hint"), cx))
			.overflow_y_scrollbar()
	}
}

/// Like `field`, with the label at the top: the cards wrap over several rows.
fn scheme_row(label: String, picker: AnyElement, cx: &App) -> Div {
	h_flex()
		.gap_4()
		.items_start()
		.child(
			div()
				.w(px(180.))
				.pt_1()
				.flex_shrink_0()
				.text_color(cx.theme().muted_foreground)
				.child(label),
		)
		.child(div().flex_1().min_w_0().child(picker))
}
