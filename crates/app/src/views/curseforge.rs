use std::collections::HashMap;
use std::sync::Arc;

use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::menu::{DropdownMenu, PopupMenuItem};
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::{ActiveTheme, Disableable, Icon, IconName, Sizable, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use rust_i18n::t;
use s4mm_core::Event;
use s4mm_core::curseforge::{self, Mod, PAGE_SIZE, Sort};
use s4mm_core::engine::RequestId;

use crate::model::{EngineEvent, Model, SiteMod};
use crate::widgets::{self, empty_state, hint, page_header};

const LOGO_SIZE: f32 = 56.;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
	Search,
	Installed,
}

pub struct CurseForgeView {
	model: Entity<Model>,
	query: Entity<InputState>,
	tab: Tab,
	sort: Sort,
	results: Vec<Mod>,
	total: u32,
	searching: Option<RequestId>,
	error: Option<String>,
	started: bool,
	logos: HashMap<u64, Arc<Image>>,
	fetching: HashMap<RequestId, u64>,
	/// Current details of installed mods, by id, from the last update check.
	latest: HashMap<u64, Mod>,
	checking: Option<RequestId>,
	_subscriptions: Vec<Subscription>,
}

impl CurseForgeView {
	pub fn new(model: Entity<Model>, window: &mut Window, cx: &mut Context<Self>) -> Self {
		let query = widgets::new_input("", t!("cf.search").into_owned(), window, cx);
		let subscriptions = vec![
			cx.observe(&model, |_, _, cx| cx.notify()),
			cx.subscribe(&model, |this, _, event: &EngineEvent, cx| {
				this.on_event(&event.0, cx)
			}),
			cx.subscribe(&query, |this, _, event: &InputEvent, cx| {
				if matches!(event, InputEvent::PressEnter { .. }) {
					this.search(0, cx);
				}
			}),
		];
		Self {
			model,
			query,
			tab: Tab::Search,
			sort: Sort::Popularity,
			results: Vec::new(),
			total: 0,
			searching: None,
			error: None,
			started: false,
			logos: HashMap::new(),
			fetching: HashMap::new(),
			latest: HashMap::new(),
			checking: None,
			_subscriptions: subscriptions,
		}
	}

	fn key(&self, cx: &App) -> Option<String> {
		curseforge::key(&self.model.read(cx).settings.curseforge_key)
	}

	/// `index` 0 starts a new search; later ones add a page.
	fn search(&mut self, index: u32, cx: &mut Context<Self>) {
		let Some(key) = self.key(cx) else {
			return;
		};
		let query = widgets::text(&self.query, cx);
		let request = self.model.update(cx, |m, _| m.request_id());
		self.searching = Some(request);
		self.error = None;
		if index == 0 {
			self.results.clear();
			self.total = 0;
		}
		self.model.read(cx).send(s4mm_core::Command::CfSearch {
			request,
			key,
			query,
			sort: self.sort,
			index,
		});
		cx.notify();
	}

	fn check_updates(&mut self, cx: &mut Context<Self>) {
		let Some(key) = self.key(cx) else {
			return;
		};
		let ids: Vec<u64> = self
			.model
			.read(cx)
			.site_mods()
			.iter()
			.map(|m| m.mod_id)
			.collect();
		let request = self.model.update(cx, |m, _| m.request_id());
		self.checking = Some(request);
		self.model
			.read(cx)
			.send(s4mm_core::Command::CfMods { request, key, ids });
		cx.notify();
	}

	fn on_event(&mut self, event: &Event, cx: &mut Context<Self>) {
		match event {
			Event::CfPage {
				request, result, ..
			} if Some(*request) == self.searching => {
				self.searching = None;
				match result {
					Ok(page) => {
						self.total = page.total;
						self.results.extend(page.mods.iter().cloned());
						self.fetch_logos(&page.mods.clone(), cx);
					}
					Err(e) => self.error = Some(e.clone()),
				}
				cx.notify();
			}
			Event::CfMods { request, result } if Some(*request) == self.checking => {
				self.checking = None;
				match result {
					Ok(mods) => {
						self.latest = mods.iter().map(|m| (m.id, m.clone())).collect();
						self.fetch_logos(&mods.to_vec(), cx);
					}
					Err(e) => self.error = Some(e.clone()),
				}
				cx.notify();
			}
			Event::Image { request, result } => {
				if let Some(id) = self.fetching.remove(request)
					&& let Ok(bytes) = result
					&& let Some(format) = widgets::image_format(bytes)
				{
					self.logos
						.insert(id, Arc::new(Image::from_bytes(format, bytes.to_vec())));
					cx.notify();
				}
			}
			_ => {}
		}
	}

	fn fetch_logos(&mut self, mods: &[Mod], cx: &mut Context<Self>) {
		for item in mods {
			let Some(url) = item.logo.as_ref().map(|l| l.thumbnail_url.clone()) else {
				continue;
			};
			if url.is_empty()
				|| self.logos.contains_key(&item.id)
				|| self.fetching.values().any(|&id| id == item.id)
			{
				continue;
			}
			let request = self.model.update(cx, |m, _| m.request_id());
			self.fetching.insert(request, item.id);
			self.model
				.read(cx)
				.send(s4mm_core::Command::FetchImage { request, url });
		}
	}

	/// Downloads itself, or opens the file's page in the browser and waits for the download.
	fn install(&mut self, item: Mod, cx: &mut Context<Self>) {
		let Some(key) = self.key(cx) else {
			return;
		};
		let model = self.model.read(cx);
		let Some(game) = &model.game else {
			return;
		};
		let user_dir = game.user_dir.clone();
		if item.downloads_allowed() {
			model.send(s4mm_core::Command::CfInstall {
				key,
				user_dir,
				item: Box::new(item),
			});
			return;
		}
		if let Some(file) = item.main_file() {
			cx.open_url(&item.download_page(file.id));
		}
		model.send(s4mm_core::Command::CfWait {
			key,
			user_dir,
			item: Box::new(item),
		});
	}

	fn awaiting(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
		let awaiting = self.model.read(cx).awaiting.clone();
		if awaiting.is_empty() {
			return None;
		}
		let theme = cx.theme().clone();
		let dir = self
			.model
			.read(cx)
			.settings
			.downloads_dir()
			.map(|d| d.display().to_string())
			.unwrap_or_default();
		Some(
			v_flex()
				.gap_1()
				.px_3()
				.py_2()
				.rounded(theme.radius)
				.border_1()
				.border_color(theme.primary.opacity(0.5))
				.bg(theme.primary.opacity(0.08))
				.child(
					div()
						.font_weight(FontWeight::SEMIBOLD)
						.child(t!("cf.awaiting", n = awaiting.len()).into_owned()),
				)
				.child(hint(t!("cf.awaiting_hint", dir = dir), cx))
				.children(awaiting.iter().enumerate().map(|(ix, item)| {
					let page = item.page.clone();
					let mod_id = item.mod_id;
					h_flex()
						.gap_2()
						.child(
							div()
								.flex_1()
								.min_w_0()
								.truncate()
								.text_sm()
								.child(format!("{} ({})", item.name, item.file_name)),
						)
						.child(
							Button::new(("await-open", ix))
								.label(t!("cf.open_again"))
								.xsmall()
								.ghost()
								.on_click(move |_, _, cx| cx.open_url(&page)),
						)
						.child(
							Button::new(("await-cancel", ix))
								.label(t!("common.cancel"))
								.xsmall()
								.ghost()
								.on_click(cx.listener(move |this, _, _, cx| {
									this.model
										.read(cx)
										.send(s4mm_core::Command::CfCancelWait { mod_id });
								})),
						)
				}))
				.into_any_element(),
		)
	}

	fn record_of(&self, id: u64, cx: &App) -> Option<SiteMod> {
		self.model
			.read(cx)
			.site_mods()
			.into_iter()
			.find(|m| m.mod_id == id)
	}

	fn logo(&self, id: u64, cx: &App) -> AnyElement {
		let theme = cx.theme();
		match self.logos.get(&id) {
			Some(image) => img(image.clone())
				.size(px(LOGO_SIZE))
				.flex_shrink_0()
				.rounded(theme.radius)
				.into_any_element(),
			None => div()
				.size(px(LOGO_SIZE))
				.flex_shrink_0()
				.rounded(theme.radius)
				.bg(theme.muted)
				.into_any_element(),
		}
	}

	fn mod_row(&self, ix: usize, item: &Mod, cx: &mut Context<Self>) -> AnyElement {
		let theme = cx.theme().clone();
		let has_game = self.model.read(cx).game.is_some();
		let record = self.record_of(item.id, cx);
		let website = item.links.website_url.clone();
		let date = item.date_modified.get(..10).unwrap_or_default().to_owned();
		let action = if !item.downloads_allowed() {
			let chosen = item.clone();
			Button::new(("cf-browser", ix))
				.label(t!("cf.browser_download"))
				.tooltip(t!("cf.browser_tooltip"))
				.small()
				.outline()
				.disabled(!has_game)
				.on_click(cx.listener(move |this, _, _, cx| this.install(chosen.clone(), cx)))
		} else {
			let chosen = item.clone();
			Button::new(("cf-install", ix))
				.label(if record.is_some() {
					t!("cf.reinstall")
				} else {
					t!("cf.install")
				})
				.small()
				.primary()
				.disabled(!has_game)
				.on_click(cx.listener(move |this, _, _, cx| this.install(chosen.clone(), cx)))
		};
		h_flex()
			.gap_3()
			.py_2()
			.border_b_1()
			.border_color(theme.border)
			.child(self.logo(item.id, cx))
			.child(
				v_flex()
					.flex_1()
					.min_w_0()
					.gap_0p5()
					.child(
						h_flex()
							.gap_2()
							.child(
								div()
									.truncate()
									.font_weight(FontWeight::SEMIBOLD)
									.child(item.name.clone()),
							)
							.when(record.is_some(), |this| {
								this.child(
									div()
										.flex_shrink_0()
										.px_1p5()
										.rounded(theme.radius)
										.bg(theme.muted)
										.text_xs()
										.text_color(theme.muted_foreground)
										.child(t!("cf.installed_tag").into_owned()),
								)
							}),
					)
					.child(
						div()
							.text_sm()
							.text_color(theme.muted_foreground)
							.truncate()
							.child(
								t!(
									"cf.by",
									author = item.author(),
									downloads = compact(item.download_count),
									date = date
								)
								.into_owned(),
							),
					)
					.child(div().text_sm().line_clamp(2).child(item.summary.clone())),
			)
			.child(
				h_flex().gap_1().flex_shrink_0().child(action).child(
					Button::new(("cf-page", ix))
						.icon(Icon::new(IconName::ExternalLink))
						.tooltip(t!("cf.open_site"))
						.small()
						.ghost()
						.on_click(move |_, _, cx| cx.open_url(&website)),
				),
			)
			.into_any_element()
	}

	fn sort_button(&self) -> Button {
		let label = |sort: Sort| {
			match sort {
				Sort::Popularity => t!("cf.sort_popular"),
				Sort::Updated => t!("cf.sort_updated"),
				Sort::Name => t!("cf.sort_name"),
				Sort::Downloads => t!("cf.sort_downloads"),
			}
			.into_owned()
		};
		let current = self.sort;
		Button::new("cf-sort")
			.label(label(current))
			.small()
			.outline()
			.dropdown_caret(true)
	}

	fn search_tab(&mut self, cx: &mut Context<Self>) -> AnyElement {
		if !self.started {
			self.started = true;
			self.search(0, cx);
		}
		let view = cx.entity().downgrade();
		let current = self.sort;
		let sort = self.sort_button().dropdown_menu(move |mut menu, _, _| {
			for (sort, label) in [
				(Sort::Popularity, t!("cf.sort_popular")),
				(Sort::Updated, t!("cf.sort_updated")),
				(Sort::Downloads, t!("cf.sort_downloads")),
				(Sort::Name, t!("cf.sort_name")),
			] {
				let view = view.clone();
				menu = menu.item(
					PopupMenuItem::new(label.into_owned())
						.checked(sort == current)
						.on_click(move |_, _, cx| {
							let _ = view.update(cx, |this, cx| {
								this.sort = sort;
								this.search(0, cx);
							});
						}),
				);
			}
			menu
		});
		let searching = self.searching.is_some();
		let toolbar = h_flex()
			.gap_2()
			.child(div().w(px(320.)).child(Input::new(&self.query).small()))
			.child(
				Button::new("cf-go")
					.label(t!("cf.find"))
					.small()
					.primary()
					.loading(searching)
					.on_click(cx.listener(|this, _, _, cx| this.search(0, cx))),
			)
			.child(sort);
		let mut list = v_flex();
		if let Some(error) = &self.error {
			list = list.child(div().text_color(cx.theme().danger).child(error.clone()));
		}
		if self.results.is_empty() && !searching && self.error.is_none() {
			list = list.child(hint(t!("cf.nothing"), cx));
		}
		let results = self.results.clone();
		for (ix, item) in results.iter().enumerate() {
			list = list.child(self.mod_row(ix, item, cx));
		}
		let more = (self.results.len() as u32) < self.total && !self.results.is_empty();
		if more {
			let next = self.results.len() as u32;
			list = list.child(
				div().pt_2().child(
					Button::new("cf-more")
						.label(t!(
							"cf.more",
							shown = self.results.len(),
							total = self.total
						))
						.small()
						.outline()
						.loading(searching)
						.disabled(searching || next + PAGE_SIZE > 10_000)
						.on_click(cx.listener(move |this, _, _, cx| this.search(next, cx))),
				),
			);
		}
		v_flex()
			.flex_1()
			.min_h_0()
			.gap_3()
			.child(toolbar)
			.child(list.overflow_y_scrollbar())
			.into_any_element()
	}

	fn installed_tab(&mut self, cx: &mut Context<Self>) -> AnyElement {
		let records = self.model.read(cx).site_mods();
		let checking = self.checking.is_some();
		let theme = cx.theme().clone();
		let mut list = v_flex();
		if records.is_empty() {
			list = list.child(hint(t!("cf.none_installed"), cx));
		}
		for (ix, record) in records.iter().enumerate() {
			let (mod_id, file_id) = (record.mod_id, record.file_id);
			let latest = self.latest.get(&mod_id).cloned();
			let newer = latest
				.as_ref()
				.and_then(|m| m.main_file().cloned())
				.filter(|f| f.id != file_id);
			let status = match (&latest, &newer) {
				(_, Some(file)) => t!("cf.update_to", version = file.display_name).into_owned(),
				(Some(_), None) => t!("cf.up_to_date").into_owned(),
				(None, _) => String::new(),
			};
			list = list.child(
				h_flex()
					.gap_3()
					.py_2()
					.border_b_1()
					.border_color(theme.border)
					.child(self.logo(mod_id, cx))
					.child(
						v_flex()
							.flex_1()
							.min_w_0()
							.child(
								div()
									.truncate()
									.font_weight(FontWeight::SEMIBOLD)
									.child(record.name.clone()),
							)
							.child(
								div()
									.text_sm()
									.text_color(theme.muted_foreground)
									.truncate()
									.child(
										t!(
											"cf.installed_version",
											version = record.version,
											files = record.files
										)
										.into_owned(),
									),
							)
							.when(!status.is_empty(), |this| {
								this.child(
									div()
										.text_sm()
										.text_color(if newer.is_some() {
											theme.primary
										} else {
											theme.success
										})
										.child(status),
								)
							}),
					)
					.when_some(latest.filter(|_| newer.is_some()), |this, item| {
						this.child(
							Button::new(("cf-update", ix))
								.label(t!("cf.update"))
								.small()
								.primary()
								.on_click(cx.listener(move |this, _, _, cx| {
									this.install(item.clone(), cx)
								})),
						)
					}),
			);
		}
		v_flex()
			.flex_1()
			.min_h_0()
			.gap_3()
			.child(
				h_flex().gap_2().child(
					Button::new("cf-check")
						.label(t!("cf.check_updates"))
						.small()
						.primary()
						.loading(checking)
						.disabled(checking || records.is_empty())
						.on_click(cx.listener(|this, _, _, cx| this.check_updates(cx))),
				),
			)
			.child(list.overflow_y_scrollbar())
			.into_any_element()
	}
}

/// 1234 as "1.2K", 3400000 as "3.4M".
fn compact(n: f64) -> String {
	if n >= 1_000_000. {
		format!("{:.1}M", n / 1_000_000.)
	} else if n >= 1_000. {
		format!("{:.1}K", n / 1_000.)
	} else {
		format!("{n:.0}")
	}
}

impl Render for CurseForgeView {
	fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
		let header = page_header(
			"CurseForge".into(),
			Some(t!("cf.subtitle").into_owned()),
			cx,
		);
		if self.key(cx).is_none() {
			return v_flex()
				.size_full()
				.p_5()
				.gap_4()
				.child(header)
				.child(empty_state(t!("cf.no_key"), cx))
				.into_any_element();
		}
		let installed = self.model.read(cx).site_mods().len();
		let tabs = h_flex()
			.gap_1()
			.child(
				widgets::choice(
					"cf-tab-search",
					t!("cf.tab_search"),
					self.tab == Tab::Search,
				)
				.on_click(cx.listener(|this, _, _, cx| {
					this.tab = Tab::Search;
					cx.notify();
				})),
			)
			.child(
				widgets::choice(
					"cf-tab-installed",
					t!("cf.tab_installed", n = installed),
					self.tab == Tab::Installed,
				)
				.on_click(cx.listener(|this, _, _, cx| {
					this.tab = Tab::Installed;
					cx.notify();
				})),
			);
		let body = match self.tab {
			Tab::Search => self.search_tab(cx),
			Tab::Installed => self.installed_tab(cx),
		};
		v_flex()
			.size_full()
			.p_5()
			.gap_4()
			.child(header)
			.child(tabs)
			.children(self.awaiting(cx))
			.child(body)
			.into_any_element()
	}
}
