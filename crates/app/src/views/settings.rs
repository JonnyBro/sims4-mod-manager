use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::{ActiveTheme, Disableable, Sizable, WindowExt, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use jonny_rust_ui::appearance::AppearanceSettings;
use jonny_rust_ui::badge::{Badge, Tone};
use jonny_rust_ui::settings::{Section, Setting, SettingsPage, setting_group};
use jonny_rust_ui::theme::{Appearance, Mode, Mono};
use rust_i18n::t;
use s4mm_core::settings::{Language, Theme};

use crate::icons::AppIcon;
use crate::model::Model;
use crate::widgets;

/// Language names stay in their own language.
const LANGUAGES: &[(&str, &str)] = &[("en", "English"), ("ru", "Русский")];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Category {
	Look,
	Game,
	Accounts,
	App,
}

impl Category {
	const ALL: [Self; 4] = [Self::Look, Self::Game, Self::Accounts, Self::App];

	fn section(self) -> Section {
		match self {
			Self::Look => Section::look(),
			Self::Game => Section::new(AppIcon::Game, t!("set.game").into_owned()),
			Self::Accounts => Section::new(AppIcon::Accounts, t!("set.accounts").into_owned()),
			Self::App => Section::app(),
		}
	}
}

/// Sites whose sign-in can be taken from the browser.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Signin {
	Patreon,
	LoversLab,
}

pub struct SettingsView {
	category: Category,
	model: Entity<Model>,
	cf_key: Entity<InputState>,
	patreon: Entity<InputState>,
	loverslab: Entity<InputState>,
	importing: Option<(s4mm_core::engine::RequestId, Signin)>,
	nexus_key: Entity<InputState>,
	nexus_checking: Option<s4mm_core::engine::RequestId>,
	/// Whose key it is, after a check.
	nexus_user: Option<Result<s4mm_core::links::nexus::User, String>>,
	_subscriptions: Vec<Subscription>,
}

impl SettingsView {
	pub fn new(model: Entity<Model>, window: &mut Window, cx: &mut Context<Self>) -> Self {
		let key = model.read(cx).settings.curseforge_key.clone();
		let cf_key =
			widgets::new_input(&key, t!("set.cf_key_placeholder").into_owned(), window, cx);
		let session = model.read(cx).settings.patreon_session.clone();
		let patreon = widgets::new_input(
			&session,
			t!("set.patreon_placeholder").into_owned(),
			window,
			cx,
		);
		let nexus = model.read(cx).settings.nexus_key.clone();
		let nexus_key =
			widgets::new_input(&nexus, t!("set.nexus_placeholder").into_owned(), window, cx);
		let cookies = model.read(cx).settings.loverslab_cookies.clone();
		let loverslab =
			widgets::new_input(&cookies, t!("set.ll_placeholder").into_owned(), window, cx);
		let subscriptions = vec![
			cx.observe(&model, |_, _, cx| cx.notify()),
			cx.subscribe(&loverslab, |this, input, event: &InputEvent, cx| {
				if matches!(event, InputEvent::Blur | InputEvent::PressEnter { .. }) {
					let text = input.read(cx).value().trim().to_owned();
					this.model.update(cx, |m, cx| {
						if m.settings.loverslab_cookies != text {
							m.update_settings(|s| s.loverslab_cookies = text, cx);
						}
					});
				}
			}),
			cx.subscribe(&nexus_key, |this, input, event: &InputEvent, cx| {
				if matches!(event, InputEvent::Blur | InputEvent::PressEnter { .. }) {
					let text = input.read(cx).value().trim().to_owned();
					this.model.update(cx, |m, cx| {
						if m.settings.nexus_key != text {
							m.update_settings(|s| s.nexus_key = text, cx);
						}
					});
				}
			}),
			cx.subscribe(&patreon, |this, input, event: &InputEvent, cx| {
				if matches!(event, InputEvent::Blur | InputEvent::PressEnter { .. }) {
					let text = input.read(cx).value().trim().to_owned();
					this.model.update(cx, |m, cx| {
						if m.settings.patreon_session != text {
							m.update_settings(|s| s.patreon_session = text, cx);
						}
					});
				}
			}),
			cx.subscribe_in(
				&model,
				window,
				|this, _, event: &crate::model::EngineEvent, window, cx| match &event.0 {
					s4mm_core::Event::CookieFound { request, result }
						if this.importing.is_some_and(|(r, _)| r == *request) =>
					{
						if let Some((_, site)) = this.importing.take() {
							this.cookie_found(site, result, window, cx);
						}
					}
					s4mm_core::Event::NexusUser { request, result }
						if Some(*request) == this.nexus_checking =>
					{
						this.nexus_checking = None;
						this.nexus_user = Some(result.clone());
						cx.notify();
					}
					_ => {}
				},
			),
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
			category: Category::Look,
			model,
			cf_key,
			patreon,
			loverslab,
			importing: None,
			nexus_key,
			nexus_checking: None,
			nexus_user: None,
			_subscriptions: subscriptions,
		}
	}

	pub fn show_accounts(&mut self, cx: &mut Context<Self>) {
		self.category = Category::Accounts;
		cx.notify();
	}

	pub fn show_game(&mut self, cx: &mut Context<Self>) {
		self.category = Category::Game;
		cx.notify();
	}

	/// Saves the key as typed and asks Nexus whose it is.
	fn check_nexus(&mut self, cx: &mut Context<Self>) {
		let key = self.nexus_key.read(cx).value().trim().to_owned();
		if key.is_empty() {
			return;
		}
		let request = self.model.update(cx, |m, cx| {
			if m.settings.nexus_key != key {
				let key = key.clone();
				m.update_settings(|s| s.nexus_key = key, cx);
			}
			m.request_id()
		});
		self.nexus_checking = Some(request);
		self.nexus_user = None;
		self.model
			.read(cx)
			.send(s4mm_core::Command::CheckNexusKey { request, key });
		cx.notify();
	}

	fn nexus_status(&self, cx: &App) -> Option<AnyElement> {
		let theme = cx.theme();
		let (text, color) = match self.nexus_user.as_ref()? {
			Ok(user) if user.is_premium => {
				(t!("set.nexus_premium", name = user.name), theme.success)
			}
			Ok(user) => (t!("set.nexus_free", name = user.name), theme.warning),
			Err(error) => (error.clone().into(), theme.danger),
		};
		Some(
			div()
				.text_sm()
				.text_color(color)
				.child(text.into_owned())
				.into_any_element(),
		)
	}

	/// Says what will be read before anything is.
	fn ask_import(&mut self, site: Signin, window: &mut Window, cx: &mut Context<Self>) {
		let view = cx.entity().downgrade();
		let (title, text) = match site {
			Signin::Patreon => (
				t!("set.patreon_import_title"),
				t!("set.patreon_import_text"),
			),
			Signin::LoversLab => (t!("set.ll_import_title"), t!("set.ll_import_text")),
		};
		widgets::confirm(
			title.into_owned(),
			text.into_owned(),
			t!("set.patreon_import_ok").into_owned(),
			false,
			move |cx| {
				let _ = view.update(cx, |this, cx| {
					let request = this.model.update(cx, |m, _| m.request_id());
					this.importing = Some((request, site));
					let command = match site {
						Signin::Patreon => s4mm_core::Command::ImportPatreonCookie { request },
						Signin::LoversLab => s4mm_core::Command::ImportLoversLabCookies { request },
					};
					this.model.read(cx).send(command);
					cx.notify();
				});
			},
			window,
			cx,
		);
	}

	fn cookie_found(
		&mut self,
		site: Signin,
		result: &Result<s4mm_core::cookies::Found, String>,
		window: &mut Window,
		cx: &mut Context<Self>,
	) {
		match result {
			Ok(found) => {
				let input = match site {
					Signin::Patreon => &self.patreon,
					Signin::LoversLab => &self.loverslab,
				};
				widgets::set_text(input, found.value.clone(), window, cx);
				let value = found.value.clone();
				self.model.update(cx, |m, cx| {
					m.update_settings(
						|s| match site {
							Signin::Patreon => s.patreon_session = value,
							Signin::LoversLab => s.loverslab_cookies = value,
						},
						cx,
					)
				});
				let key = match site {
					Signin::Patreon => "set.patreon_imported",
					Signin::LoversLab => "set.ll_imported",
				};
				let text = t!(key, browser = found.browser, profile = found.profile);
				window.push_notification(Notification::success(text.into_owned()), cx);
			}
			Err(error) => window.push_notification(Notification::error(error.clone()), cx),
		}
		cx.notify();
	}

	fn set_language(
		&mut self,
		code: Option<&'static str>,
		window: &mut Window,
		cx: &mut Context<Self>,
	) {
		let language = match code {
			Some("en") => Language::English,
			Some("ru") => Language::Russian,
			_ => Language::System,
		};
		rust_i18n::set_locale(language.locale());
		self.model
			.update(cx, |m, cx| m.update_settings(|s| s.language = language, cx));
		window.refresh();
	}

	fn set_appearance(&mut self, next: &Appearance, cx: &mut Context<Self>) {
		self.model.update(cx, |m, cx| {
			m.update_settings(
				|s| {
					s.theme = match next.mode {
						Mode::System => Theme::System,
						Mode::Dark => Theme::Dark,
						Mode::Light => Theme::Light,
					};
					s.dark_scheme.clone_from(&next.dark_scheme);
					s.light_scheme.clone_from(&next.light_scheme);
				},
				cx,
			);
		});
	}

	fn look(&self, cx: &mut Context<Self>) -> AppearanceSettings {
		let settings = &self.model.read(cx).settings;
		let language = match settings.language {
			Language::System => None,
			Language::English => Some("en"),
			Language::Russian => Some("ru"),
		};
		let view = cx.entity().downgrade();
		let for_language = view.clone();
		AppearanceSettings::new(crate::appearance(settings), move |next, _, cx| {
			let _ = view.update(cx, |this, cx| this.set_appearance(next, cx));
		})
		.languages(language, LANGUAGES, move |code, window, cx| {
			let _ = for_language.update(cx, |this, cx| this.set_language(code, window, cx));
		})
	}

	fn game(&self, cx: &mut Context<Self>) -> Div {
		setting_group(
			None,
			[
				Setting::new(t!("set.game_found"), self.found_games(cx))
					.hint(t!("set.game_hint"))
					.into_any_element(),
				Setting::new(t!("set.game_folders"), self.game_folders(cx)).into_any_element(),
				Setting::new(t!("set.downloads"), self.downloads_row(cx))
					.hint(t!("set.downloads_hint"))
					.into_any_element(),
			],
		)
	}

	fn accounts(&self, cx: &mut Context<Self>) -> Div {
		let input = |state: &Entity<InputState>| {
			div()
				.flex_1()
				.min_w_0()
				.child(Input::new(state).small().mask_toggle())
		};
		let import = |id: &'static str, site: Signin, cx: &mut Context<Self>| {
			Button::new(id)
				.label(t!("set.patreon_import"))
				.small()
				.outline()
				.loading(self.importing.is_some_and(|(_, s)| s == site))
				.disabled(self.importing.is_some())
				.on_click(cx.listener(move |this, _, window, cx| this.ask_import(site, window, cx)))
		};
		let nexus_check = Button::new("nexus-check")
			.label(t!("set.nexus_check"))
			.small()
			.outline()
			.loading(self.nexus_checking.is_some())
			.disabled(self.nexus_checking.is_some())
			.on_click(cx.listener(|this, _, _, cx| this.check_nexus(cx)));
		setting_group(
			None,
			[
				Setting::new("CurseForge", input(&self.cf_key))
					.hint(if s4mm_core::curseforge::built_in_key().is_some() {
						t!("set.cf_key_hint_built_in")
					} else {
						t!("set.cf_key_hint")
					})
					.into_any_element(),
				Setting::new(
					"Patreon",
					h_flex().gap_2().child(input(&self.patreon)).child(import(
						"patreon-import",
						Signin::Patreon,
						cx,
					)),
				)
				.hint(t!("set.patreon_hint"))
				.into_any_element(),
				Setting::new(
					"LoversLab",
					h_flex().gap_2().child(input(&self.loverslab)).child(import(
						"ll-import",
						Signin::LoversLab,
						cx,
					)),
				)
				.hint(t!("set.ll_hint"))
				.into_any_element(),
				Setting::new(
					"Nexus Mods",
					v_flex()
						.gap_1p5()
						.child(
							h_flex()
								.gap_2()
								.child(input(&self.nexus_key))
								.child(nexus_check),
						)
						.children(self.nexus_status(cx)),
				)
				.hint(t!("set.nexus_hint"))
				.into_any_element(),
			],
		)
	}

	fn app(&self, cx: &mut Context<Self>) -> Div {
		let updates = Checkbox::new("check-updates")
			.label(t!("set.check_updates").into_owned())
			.checked(!self.model.read(cx).settings.skip_update_check)
			.on_click(cx.listener(|this, checked: &bool, _, cx| {
				let skip = !*checked;
				this.model.update(cx, |m, cx| {
					m.update_settings(|s| s.skip_update_check = skip, cx)
				});
			}));
		let mut settings = vec![Setting::new(t!("set.updates"), updates).into_any_element()];
		if !cfg!(debug_assertions) {
			settings.push(
				Setting::new(t!("set.desktop"), self.desktop_buttons(cx))
					.hint(t!("set.desktop_hint"))
					.into_any_element(),
			);
		}
		setting_group(None, settings)
	}

	/// Games in added folders are here too.
	fn found_games(&self, cx: &mut Context<Self>) -> AnyElement {
		let model = self.model.read(cx);
		let current = model.game.as_ref().map(|g| g.user_dir.clone());
		let games = model.games.found.clone();
		let empty = if model.games_loaded {
			t!("game.not_found")
		} else {
			t!("game.loading")
		};
		let rows: Vec<_> = games
			.into_iter()
			.enumerate()
			.map(|(ix, game)| {
				let in_use = current.as_ref() == Some(&game.user_dir);
				h_flex()
					.gap_2()
					.child(
						div()
							.flex_shrink_0()
							.text_sm()
							.child(crate::shell::source_label(&game)),
					)
					.child(
						div()
							.flex_1()
							.min_w_0()
							.truncate()
							.mono(cx)
							.text_sm()
							.text_color(cx.theme().muted_foreground)
							.child(crate::shell::location(&game)),
					)
					.child(if in_use {
						Badge::new(Tone::Accent, t!("set.game_current").into_owned())
							.into_any_element()
					} else {
						Button::new(("game-use", ix))
							.label(t!("set.game_use"))
							.small()
							.ghost()
							.on_click(cx.listener(move |this, _, _, cx| {
								let game = game.clone();
								this.model.update(cx, |m, cx| m.set_game(Some(game), cx));
							}))
							.into_any_element()
					})
			})
			.collect();
		v_flex()
			.gap_2()
			.when(rows.is_empty(), |this| this.child(widgets::hint(empty, cx)))
			.children(rows)
			.child(
				h_flex().child(
					Button::new("game-rescan")
						.label(t!("set.game_rescan"))
						.small()
						.outline()
						.on_click(cx.listener(|this, _, _, cx| {
							this.model.read(cx).send(s4mm_core::Command::RefreshGames);
						})),
				),
			)
			.into_any_element()
	}

	fn game_folders(&self, cx: &mut Context<Self>) -> AnyElement {
		let dirs = self.model.read(cx).settings.custom_game_dirs.clone();
		let rows = dirs.into_iter().enumerate().map(|(ix, dir)| {
			h_flex()
				.gap_2()
				.child(
					div()
						.flex_1()
						.min_w_0()
						.truncate()
						.mono(cx)
						.text_sm()
						.child(dir.display().to_string()),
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
				h_flex().child(
					Button::new("game-dir-add")
						.label(t!("set.game_add"))
						.small()
						.outline()
						.on_click(cx.listener(|this, _, window, cx| {
							pick_game_folder(&this.model, window, cx)
						})),
				),
			)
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
}

/// Adds the chosen folder and switches to it.
pub fn pick_game_folder<V: 'static>(
	model: &Entity<Model>,
	window: &mut Window,
	cx: &mut Context<V>,
) {
	let model = model.clone();
	widgets::pick_folder(window, cx, move |_, dir, _, cx| {
		let dir = s4mm_core::game::user_dir_of(&dir);
		model.update(cx, |m, cx| {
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
}

impl Render for SettingsView {
	fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
		let content = match self.category {
			Category::Look => self.look(cx).into_any_element(),
			Category::Game => self.game(cx).into_any_element(),
			Category::Accounts => self.accounts(cx).into_any_element(),
			Category::App => self.app(cx).into_any_element(),
		};
		let active = Category::ALL
			.iter()
			.position(|c| *c == self.category)
			.unwrap_or(0);
		let view = cx.entity().downgrade();
		SettingsPage::new(
			Category::ALL.map(Category::section),
			active,
			content,
			move |ix, _, cx| {
				let _ = view.update(cx, |this, cx| {
					this.category = Category::ALL[ix];
					cx.notify();
				});
			},
		)
	}
}
