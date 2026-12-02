use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::menu::{DropdownMenu, PopupMenu, PopupMenuItem};
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::{ActiveTheme, Disableable, Icon, IconName, Sizable, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use rust_i18n::t;
use s4mm_core::Event;
use s4mm_core::curseforge::{
	self, Category, Dependency, File, Mod, ModPage, PAGE_SIZE, Search, Sort,
};
use s4mm_core::engine::RequestId;

use crate::model::{EngineEvent, Model, SiteMod};
use crate::widgets::{self, empty_state, format_size, hint, page_header};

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
	/// The sort, category and author of the search; its text comes from `query`.
	filter: Search,
	categories: Vec<Category>,
	loading_categories: Option<RequestId>,
	/// Mod and author pages opened over the tab, the last one on top.
	stack: Vec<Screen>,
	/// Screenshots by address.
	pictures: HashMap<String, Arc<Image>>,
	fetching_pictures: HashMap<RequestId, String>,
	/// The screenshot shown over the whole window.
	viewer: bool,
	viewer_focus: FocusHandle,
	/// One page of search results.
	results: Vec<Mod>,
	total: u32,
	/// The page shown, from 0.
	page: u32,
	/// All results are here, ranked by the app; pages are cut from them.
	complete: bool,
	/// Back to the top when the page changes.
	list_scroll: ScrollHandle,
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

enum Screen {
	Mod(Opened),
	Author(AuthorPage),
}

/// A mod page being read or shown.
struct Opened {
	name: String,
	request: Option<RequestId>,
	page: Option<Arc<ModPage>>,
	error: Option<String>,
	/// The screenshot shown large.
	shot: usize,
	/// Files whose changelog is open.
	expanded: HashSet<u64>,
	/// By file; `None` while it loads.
	changelogs: HashMap<u64, Option<String>>,
	changelog_requests: HashMap<RequestId, u64>,
}

struct AuthorPage {
	name: String,
	url: String,
	request: Option<RequestId>,
	mods: Vec<Mod>,
	error: Option<String>,
	/// The section shown; `None` for all.
	class: Option<u64>,
	/// A category inside that section.
	category: Option<u64>,
	/// The page of the list shown, from 0.
	page: usize,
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
			filter: Search::default(),
			categories: Vec::new(),
			loading_categories: None,
			stack: Vec::new(),
			pictures: HashMap::new(),
			fetching_pictures: HashMap::new(),
			viewer: false,
			viewer_focus: cx.focus_handle(),
			results: Vec::new(),
			total: 0,
			page: 0,
			complete: false,
			list_scroll: ScrollHandle::new(),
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

	/// `index` 0 starts a new search; later ones show another page.
	fn search(&mut self, index: u32, cx: &mut Context<Self>) {
		let Some(key) = self.key(cx) else {
			return;
		};
		self.filter.query = widgets::text(&self.query, cx);
		let request = self.model.update(cx, |m, _| m.request_id());
		self.searching = Some(request);
		self.error = None;
		self.results.clear();
		if index == 0 {
			self.total = 0;
		}
		self.page = index / PAGE_SIZE;
		self.list_scroll.set_offset(point(px(0.), px(0.)));
		self.model.read(cx).send(s4mm_core::Command::CfSearch {
			request,
			key,
			search: self.filter.clone(),
			index,
		});
		cx.notify();
	}

	fn open_mod(&mut self, mod_id: u64, name: String, cx: &mut Context<Self>) {
		let Some(key) = self.key(cx) else {
			return;
		};
		let request = self.model.update(cx, |m, _| m.request_id());
		self.stack.push(Screen::Mod(Opened {
			name,
			request: Some(request),
			page: None,
			error: None,
			shot: 0,
			expanded: HashSet::new(),
			changelogs: HashMap::new(),
			changelog_requests: HashMap::new(),
		}));
		self.model.read(cx).send(s4mm_core::Command::CfModPage {
			request,
			key,
			mod_id,
		});
		cx.notify();
	}

	fn open_author(&mut self, author: &curseforge::Author, cx: &mut Context<Self>) {
		let (id, name, url) = (author.id, author.name.clone(), author.url.clone());
		let Some(key) = self.key(cx) else {
			return;
		};
		self.load_categories(cx);
		let request = self.model.update(cx, |m, _| m.request_id());
		self.stack.push(Screen::Author(AuthorPage {
			name,
			url,
			request: Some(request),
			mods: Vec::new(),
			error: None,
			class: None,
			category: None,
			page: 0,
		}));
		self.model.read(cx).send(s4mm_core::Command::CfAuthor {
			request,
			key,
			author: id,
		});
		cx.notify();
	}

	fn top_mod(&mut self) -> Option<&mut Opened> {
		match self.stack.last_mut() {
			Some(Screen::Mod(open)) => Some(open),
			_ => None,
		}
	}

	/// Opens or closes a file's changelog, reading it the first time.
	fn toggle_changelog(&mut self, mod_id: u64, file_id: u64, cx: &mut Context<Self>) {
		let Some(key) = self.key(cx) else {
			return;
		};
		let request = self.model.update(cx, |m, _| m.request_id());
		let Some(open) = self.top_mod() else {
			return;
		};
		if !open.expanded.remove(&file_id) {
			open.expanded.insert(file_id);
		}
		if open.changelogs.contains_key(&file_id) {
			cx.notify();
			return;
		}
		open.changelogs.insert(file_id, None);
		open.changelog_requests.insert(request, file_id);
		self.model.read(cx).send(s4mm_core::Command::CfChangelog {
			request,
			key,
			mod_id,
			file_id,
		});
		cx.notify();
	}

	/// A screenshot if it is here; asks for it otherwise.
	fn picture(&mut self, url: &str, cx: &mut Context<Self>) -> Option<Arc<Image>> {
		if url.is_empty() {
			return None;
		}
		if let Some(image) = self.pictures.get(url) {
			return Some(image.clone());
		}
		if !self.fetching_pictures.values().any(|u| u == url) {
			let request = self.model.update(cx, |m, _| m.request_id());
			self.fetching_pictures.insert(request, url.to_owned());
			self.model.read(cx).send(s4mm_core::Command::FetchImage {
				request,
				url: url.to_owned(),
			});
		}
		None
	}

	fn load_categories(&mut self, cx: &mut Context<Self>) {
		if !self.categories.is_empty() || self.loading_categories.is_some() {
			return;
		}
		let Some(key) = self.key(cx) else {
			return;
		};
		let request = self.model.update(cx, |m, _| m.request_id());
		self.loading_categories = Some(request);
		self.model
			.read(cx)
			.send(s4mm_core::Command::CfCategories { request, key });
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
						self.results = page.mods.clone();
						self.complete = page.complete;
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
			Event::CfModPage { request, result } => {
				let open = self.stack.iter_mut().find_map(|s| match s {
					Screen::Mod(open) if open.request == Some(*request) => Some(open),
					_ => None,
				});
				let Some(open) = open else {
					return;
				};
				open.request = None;
				match result {
					Ok(page) => {
						open.name = page.item.name.clone();
						open.page = Some(page.clone());
						let mut mods = vec![page.item.clone()];
						mods.extend(page.dependencies.iter().cloned());
						let (mod_id, main) = (page.item.id, page.item.main_file().map(|f| f.id));
						self.fetch_logos(&mods, cx);
						// What changed in the main file shows without a click.
						if let Some(file_id) = main {
							self.toggle_changelog(mod_id, file_id, cx);
						}
					}
					Err(e) => open.error = Some(e.clone()),
				}
				cx.notify();
			}
			Event::CfChangelog { request, result } => {
				for screen in &mut self.stack {
					if let Screen::Mod(open) = screen
						&& let Some(file_id) = open.changelog_requests.remove(request)
					{
						let text = result.clone().unwrap_or_else(|e| e);
						open.changelogs.insert(file_id, Some(text));
						cx.notify();
					}
				}
			}
			Event::CfAuthor { request, result } => {
				let page = self.stack.iter_mut().find_map(|s| match s {
					Screen::Author(page) if page.request == Some(*request) => Some(page),
					_ => None,
				});
				let Some(page) = page else {
					return;
				};
				page.request = None;
				match result {
					Ok(mods) => page.mods = mods.to_vec(),
					Err(e) => page.error = Some(e.clone()),
				}
				let mods = page.mods.clone();
				self.fetch_logos(&mods, cx);
				cx.notify();
			}
			Event::CfCategories { request, result }
				if Some(*request) == self.loading_categories =>
			{
				self.loading_categories = None;
				if let Ok(list) = result {
					let mut list = list.to_vec();
					list.sort_by_cached_key(|c| c.name.to_lowercase());
					self.categories = list;
				}
				cx.notify();
			}
			Event::Image { request, result } if self.fetching_pictures.contains_key(request) => {
				let url = self.fetching_pictures.remove(request).unwrap_or_default();
				if let Ok(bytes) = result
					&& let Some(format) = widgets::image_format(bytes)
				{
					self.pictures
						.insert(url, Arc::new(Image::from_bytes(format, bytes.to_vec())));
					cx.notify();
				}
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
		self.model.read(cx).cf_install(item, cx);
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
		let (open_id, open_name) = (item.id, item.name.clone());
		let (name_id, name_name) = (item.id, item.name.clone());
		h_flex()
			.gap_3()
			.py_2()
			.border_b_1()
			.border_color(theme.border)
			.child(
				div()
					.id(("cf-logo", ix))
					.cursor_pointer()
					.on_click(cx.listener(move |this, _, _, cx| {
						this.open_mod(open_id, open_name.clone(), cx)
					}))
					.child(self.logo(item.id, cx)),
			)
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
									.id(("cf-name", ix))
									.truncate()
									.cursor_pointer()
									.hover(|this| this.underline())
									.font_weight(FontWeight::SEMIBOLD)
									.on_click(cx.listener(move |this, _, _, cx| {
										this.open_mod(name_id, name_name.clone(), cx)
									}))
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
						h_flex()
							.gap_1()
							.min_w_0()
							.text_sm()
							.text_color(theme.muted_foreground)
							.children(self.author_links(&format!("cf-author-{ix}"), item, cx))
							.child(
								div().truncate().child(
									t!(
										"cf.stats",
										downloads = compact(item.download_count),
										date = date
									)
									.into_owned(),
								),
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

	/// Each author as a link to their mods in the app.
	fn author_links(&self, base: &str, item: &Mod, cx: &mut Context<Self>) -> Vec<AnyElement> {
		let theme = cx.theme().clone();
		item.authors
			.iter()
			.enumerate()
			.map(|(n, author)| {
				let (id, chosen) = (author.id, author.clone());
				let label = if n + 1 < item.authors.len() {
					format!("{},", author.name)
				} else {
					author.name.clone()
				};
				div()
					.id(ElementId::NamedInteger(base.to_owned().into(), n as u64))
					.flex_shrink_0()
					.text_color(theme.link)
					.when(id != 0, |this| {
						this.cursor_pointer()
							.hover(|this| this.underline())
							.tooltip(move |window, cx| {
								gpui_kit::component::tooltip::Tooltip::new(
									t!("cf.author_tip").into_owned(),
								)
								.build(window, cx)
							})
							.on_click(
								cx.listener(move |this, _, _, cx| this.open_author(&chosen, cx)),
							)
					})
					.child(label)
					.into_any_element()
			})
			.collect()
	}

	/// Install for mods the API may download, the browser for the rest.
	fn install_button(
		&self,
		id: impl Into<ElementId>,
		item: Mod,
		label: SharedString,
		primary: bool,
		cx: &mut Context<Self>,
	) -> Button {
		let has_game = self.model.read(cx).game.is_some();
		let button = Button::new(id)
			.small()
			.disabled(!has_game)
			.on_click(cx.listener(move |this, _, _, cx| this.install(item.clone(), cx)));
		if primary {
			button.label(label).primary()
		} else {
			button.label(label).outline()
		}
	}

	/// The open mod: what it is, what it needs, its files and description.
	fn mod_page(&mut self, cx: &mut Context<Self>) -> AnyElement {
		let theme = cx.theme().clone();
		let Some(Screen::Mod(open)) = self.stack.last() else {
			return div().into_any_element();
		};
		let back = back_button(cx);
		let mut body = v_flex().gap_4();
		let Some(page) = open.page.clone() else {
			body = body.child(match &open.error {
				Some(error) => div().text_color(theme.danger).child(error.clone()),
				None => div().child(hint(t!("cf.loading", name = open.name), cx)),
			});
			return v_flex()
				.flex_1()
				.min_h_0()
				.gap_3()
				.child(h_flex().child(back))
				.child(body)
				.into_any_element();
		};
		let (shot, expanded, changelogs) =
			(open.shot, open.expanded.clone(), open.changelogs.clone());
		let item = page.item.clone();
		let record = self.record_of(item.id, cx);
		let main = item
			.main_file()
			.cloned()
			.or_else(|| page.files.first().cloned());
		let date = item.date_modified.get(..10).unwrap_or_default().to_owned();

		// Header: logo, name, authors, the main install.
		let mut actions = h_flex().gap_2().flex_shrink_0();
		if let Some(main) = &main {
			let label = match (&record, item.downloads_allowed()) {
				(_, false) => t!("cf.browser_download"),
				(Some(_), true) => t!("cf.reinstall"),
				(None, true) => t!("cf.install"),
			};
			actions = actions.child(self.install_button(
				"cf-page-install",
				item.with_file(main),
				label.into_owned().into(),
				true,
				cx,
			));
		}
		let website = item.links.website_url.clone();
		actions = actions.child(
			Button::new("cf-page-site")
				.icon(Icon::new(IconName::ExternalLink))
				.tooltip(t!("cf.open_site"))
				.small()
				.ghost()
				.on_click(move |_, _, cx| cx.open_url(&website)),
		);
		body = body.child(
			h_flex()
				.gap_3()
				.items_start()
				.child(self.logo(item.id, cx))
				.child(
					v_flex()
						.flex_1()
						.min_w_0()
						.gap_0p5()
						.child(
							div()
								.text_lg()
								.font_weight(FontWeight::SEMIBOLD)
								.child(item.name.clone()),
						)
						.child(
							h_flex()
								.gap_1()
								.text_sm()
								.text_color(theme.muted_foreground)
								.children(self.author_links("cf-page-author", &item, cx))
								.child(
									div().truncate().child(
										t!(
											"cf.stats",
											downloads = compact(item.download_count),
											date = date
										)
										.into_owned(),
									),
								),
						)
						.child(div().text_sm().child(item.summary.clone())),
				)
				.child(actions),
		);

		body = body.children(self.carousel(&item, shot, cx));
		// The main file's changelog, which is usually what a new version changed.
		if let Some(main) = &main
			&& let Some(Some(text)) = changelogs.get(&main.id)
			&& !text.trim().is_empty()
		{
			body = body
				.child(section(
					t!("cf.whats_new", version = main.display_name).into_owned(),
					&theme,
				))
				.child(div().text_sm().whitespace_normal().child(text.clone()));
		}

		// What the main file needs, and whether it is here already.
		let installed: Vec<u64> = self
			.model
			.read(cx)
			.site_mods()
			.iter()
			.map(|m| m.mod_id)
			.collect();
		let needs: Vec<(Dependency, Mod)> = main
			.iter()
			.flat_map(|f| &f.dependencies)
			.filter_map(|d| {
				let found = page.dependencies.iter().find(|m| m.id == d.mod_id)?;
				matches!(
					d.relation_type,
					Dependency::REQUIRED | Dependency::OPTIONAL | Dependency::INCOMPATIBLE
				)
				.then(|| (d.clone(), found.clone()))
			})
			.collect();
		let missing: Vec<Mod> = needs
			.iter()
			.filter(|(d, m)| d.relation_type == Dependency::REQUIRED && !installed.contains(&m.id))
			.map(|(_, m)| m.clone())
			.collect();
		if !needs.is_empty() {
			let mut list = v_flex().gap_1();
			for (ix, (dependency, needed)) in needs.iter().enumerate() {
				let (tag, color) = match dependency.relation_type {
					Dependency::REQUIRED => (t!("cf.dep_required"), theme.primary),
					Dependency::OPTIONAL => (t!("cf.dep_optional"), theme.muted_foreground),
					_ => (t!("cf.dep_incompatible"), theme.danger),
				};
				let here = installed.contains(&needed.id);
				let (open_id, open_name) = (needed.id, needed.name.clone());
				list = list.child(
					h_flex()
						.gap_2()
						.text_sm()
						.child(
							div()
								.id(("cf-dep", ix))
								.flex_1()
								.min_w_0()
								.truncate()
								.cursor_pointer()
								.hover(|this| this.underline())
								.on_click(cx.listener(move |this, _, _, cx| {
									this.open_mod(open_id, open_name.clone(), cx)
								}))
								.child(needed.name.clone()),
						)
						.child(
							div()
								.flex_shrink_0()
								.text_color(color)
								.child(tag.into_owned()),
						)
						.map(|this| {
							if here {
								this.child(
									div()
										.flex_shrink_0()
										.text_color(theme.success)
										.child(t!("cf.installed_tag").into_owned()),
								)
							} else if dependency.relation_type == Dependency::INCOMPATIBLE {
								this
							} else {
								this.child(self.install_button(
									("cf-dep-install", ix),
									needed.clone(),
									t!("cf.install").into_owned().into(),
									false,
									cx,
								))
							}
						}),
				);
			}
			let with_deps = main.as_ref().filter(|_| !missing.is_empty()).map(|main| {
				let (item, missing) = (item.with_file(main), missing.clone());
				Button::new("cf-install-deps")
					.label(t!("cf.install_with_deps", n = missing.len()))
					.small()
					.primary()
					.disabled(self.model.read(cx).game.is_none())
					.on_click(cx.listener(move |this, _, _, cx| {
						for needed in &missing {
							this.install(needed.clone(), cx);
						}
						this.install(item.clone(), cx);
					}))
			});
			body = body
				.child(section(t!("cf.dependencies").into_owned(), &theme))
				.child(list)
				.children(with_deps);
		}

		// Every file, newest first.
		let mut files = v_flex();
		for (ix, file) in page.files.iter().enumerate() {
			let open = expanded.contains(&file.id);
			let changelog = changelogs.get(&file.id).cloned();
			files = files.child(self.file_row(
				ix,
				(&item, file),
				record.as_ref(),
				(open, changelog),
				cx,
			));
		}
		body = body
			.child(section(t!("cf.files").into_owned(), &theme))
			.child(files);

		body = body
			.child(section(t!("cf.description").into_owned(), &theme))
			.child(
				div()
					.text_sm()
					.whitespace_normal()
					.child(if page.description.is_empty() {
						t!("cf.no_description").into_owned()
					} else {
						page.description.clone()
					}),
			);
		v_flex()
			.flex_1()
			.min_h_0()
			.gap_3()
			.child(h_flex().child(back))
			.child(body.overflow_y_scrollbar())
			.into_any_element()
	}

	/// A file with its install; a click opens what changed in it.
	fn file_row(
		&self,
		ix: usize,
		(item, file): (&Mod, &File),
		record: Option<&SiteMod>,
		(open, changelog): (bool, Option<Option<String>>),
		cx: &mut Context<Self>,
	) -> AnyElement {
		let theme = cx.theme().clone();
		let tag = |text: String, color: Hsla| {
			div()
				.flex_shrink_0()
				.px_1p5()
				.rounded(theme.radius)
				.bg(color.opacity(0.12))
				.text_xs()
				.text_color(color)
				.child(text)
		};
		let date = file.file_date.get(..10).unwrap_or_default().to_owned();
		let here = record.is_some_and(|r| r.file_id == file.id);
		let (mod_id, file_id) = (item.id, file.id);
		let row =
			h_flex()
				.gap_2()
				.py_1p5()
				.child(
					h_flex()
						.id(("cf-file", ix))
						.flex_1()
						.min_w_0()
						.gap_1()
						.cursor_pointer()
						.tooltip(move |window, cx| {
							gpui_kit::component::tooltip::Tooltip::new(
								t!("cf.changelog_tip").into_owned(),
							)
							.build(window, cx)
						})
						.on_click(cx.listener(move |this, _, _, cx| {
							this.toggle_changelog(mod_id, file_id, cx)
						}))
						.child(
							Icon::new(if open {
								IconName::ChevronDown
							} else {
								IconName::ChevronRight
							})
							.small()
							.text_color(theme.muted_foreground),
						)
						.child(
							div()
								.min_w_0()
								.truncate()
								.text_sm()
								.child(file.display_name.clone()),
						),
				)
				.when(file.id == item.main_file_id, |this| {
					this.child(tag(t!("cf.main_file").into_owned(), theme.primary))
				})
				.when(file.release_type == 2, |this| {
					this.child(tag(t!("cf.beta").into_owned(), theme.warning))
				})
				.when(file.release_type == 3, |this| {
					this.child(tag(t!("cf.alpha").into_owned(), theme.danger))
				})
				.when(here, |this| {
					this.child(tag(t!("cf.installed_tag").into_owned(), theme.success))
				})
				.child(
					div()
						.flex_shrink_0()
						.w(px(90.))
						.text_right()
						.text_sm()
						.text_color(theme.muted_foreground)
						.child(format_size(file.file_length)),
				)
				.child(
					div()
						.flex_shrink_0()
						.w(px(90.))
						.text_sm()
						.text_color(theme.muted_foreground)
						.child(date),
				)
				.child(
					self.install_button(
						("cf-file-install", ix),
						item.with_file(file),
						if item.downloads_allowed() {
							t!("cf.install")
						} else {
							t!("cf.browser_download")
						}
						.into_owned()
						.into(),
						false,
						cx,
					),
				);
		let text = match changelog {
			Some(Some(text)) if text.trim().is_empty() => t!("cf.no_changelog").into_owned(),
			Some(Some(text)) => text,
			_ => t!("cf.loading_changelog").into_owned(),
		};
		v_flex()
			.border_b_1()
			.border_color(theme.border)
			.child(row)
			.when(open, |this| {
				this.child(
					div()
						.pl_6()
						.pb_2()
						.text_sm()
						.text_color(theme.muted_foreground)
						.whitespace_normal()
						.child(text),
				)
			})
			.into_any_element()
	}

	/// The screenshots: one large, with arrows, and a strip of all of them below. A click
	/// on the large one opens it over the whole window.
	fn carousel(&mut self, item: &Mod, shot: usize, cx: &mut Context<Self>) -> Option<AnyElement> {
		let count = item.screenshots.len();
		if count == 0 {
			return None;
		}
		let theme = cx.theme().clone();
		let shot = shot.min(count - 1);
		let current = item.screenshots[shot].clone();
		let large = self.picture(&current.url, cx);
		let height = px(360.);
		Some(
			v_flex()
				.gap_2()
				.child(
					h_flex()
						.id("cf-shot")
						.relative()
						.w_full()
						.h(height)
						.justify_center()
						.items_center()
						.rounded(theme.radius)
						.overflow_hidden()
						.bg(theme.muted)
						.cursor_pointer()
						.on_click(cx.listener(|this, _, window, cx| {
							this.viewer = true;
							window.focus(&this.viewer_focus, cx);
							cx.notify();
						}))
						.children(large.map(|image| fitted(image, height)))
						.when(count > 1, |this| this.child(arrows("cf-shot", cx))),
				)
				.child(
					h_flex()
						.gap_2()
						.text_sm()
						.text_color(theme.muted_foreground)
						.child(div().flex_1().min_w_0().truncate().child(current.title))
						.child(
							div()
								.flex_shrink_0()
								.child(format!("{} / {count}", shot + 1)),
						),
				)
				.when(count > 1, |this| {
					this.child(
						div()
							.id("cf-strip")
							.overflow_x_scroll()
							.child(self.strip(item, shot, "cf-thumb", cx)),
					)
				})
				.into_any_element(),
		)
	}

	/// Small pictures of every screenshot; a click shows that one.
	fn strip(&mut self, item: &Mod, shot: usize, id: &'static str, cx: &mut Context<Self>) -> Div {
		let theme = cx.theme().clone();
		let mut strip = h_flex().gap_2();
		for (ix, picture) in item.screenshots.iter().enumerate() {
			let thumb = self.picture(&picture.thumbnail_url, cx);
			strip = strip.child(
				div()
					.id((id, ix))
					.flex_shrink_0()
					.w(px(96.))
					.h(px(54.))
					.rounded(theme.radius)
					.overflow_hidden()
					.cursor_pointer()
					.bg(theme.muted)
					.border_2()
					.border_color(if ix == shot {
						theme.primary
					} else {
						theme.transparent
					})
					.on_click(cx.listener(move |this, _, _, cx| {
						this.set_shot(ix, cx);
						cx.stop_propagation();
					}))
					.children(
						thumb.map(|image| img(image).size_full().object_fit(ObjectFit::Cover)),
					),
			);
		}
		strip
	}

	fn set_shot(&mut self, shot: usize, cx: &mut Context<Self>) {
		if let Some(open) = self.top_mod() {
			open.shot = shot;
			cx.notify();
		}
	}

	/// The next or previous screenshot, round the end.
	fn step_shot(&mut self, delta: isize, cx: &mut Context<Self>) {
		let count = match self.stack.last() {
			Some(Screen::Mod(Opened {
				page: Some(page), ..
			})) => page.item.screenshots.len(),
			_ => 0,
		};
		if count == 0 {
			return;
		}
		if let Some(open) = self.top_mod() {
			open.shot = (open.shot as isize + delta).rem_euclid(count as isize) as usize;
			cx.notify();
		}
	}

	/// The screenshot over the whole window, with the same arrows and strip.
	fn viewer(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
		if !self.viewer {
			return None;
		}
		let (item, shot) = match self.stack.last() {
			Some(Screen::Mod(Opened {
				page: Some(page),
				shot,
				..
			})) if !page.item.screenshots.is_empty() => (page.item.clone(), *shot),
			_ => {
				self.viewer = false;
				return None;
			}
		};
		let count = item.screenshots.len();
		let shot = shot.min(count - 1);
		let current = item.screenshots[shot].clone();
		let large = self.picture(&current.url, cx);
		let viewport = window.viewport_size();
		// Room for the caption and the strip under the picture.
		let height = (viewport.height - px(140.)).max(px(100.));
		let overlay = v_flex()
			.id("cf-viewer")
			.track_focus(&self.viewer_focus)
			.on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
				match event.keystroke.key.as_str() {
					"escape" => {
						this.viewer = false;
						cx.notify();
					}
					"left" => this.step_shot(-1, cx),
					"right" => this.step_shot(1, cx),
					_ => return,
				}
				cx.stop_propagation();
			}))
			.w(viewport.width)
			.h(viewport.height)
			.p_4()
			.gap_2()
			.bg(gpui_kit::black().opacity(0.92))
			.text_color(gpui_kit::white())
			.child(
				h_flex()
					.gap_2()
					.child(div().flex_1().min_w_0().truncate().child(current.title))
					.child(
						div()
							.flex_shrink_0()
							.child(format!("{} / {count}", shot + 1)),
					)
					.child(
						Button::new("cf-viewer-close")
							.icon(Icon::new(IconName::Close))
							.small()
							.ghost()
							.tooltip(t!("cf.viewer_close"))
							.on_click(cx.listener(|this, _, _, cx| {
								this.viewer = false;
								cx.notify();
							})),
					),
			)
			.child(
				h_flex()
					.relative()
					.flex_1()
					.min_h_0()
					.w_full()
					.justify_center()
					.items_center()
					.children(large.map(|image| fitted(image, height)))
					.when(count > 1, |this| this.child(arrows("cf-viewer", cx))),
			)
			.when(count > 1, |this| {
				this.child(
					h_flex().justify_center().child(
						div()
							.id("cf-viewer-strip")
							.overflow_x_scroll()
							.child(self.strip(&item, shot, "cf-viewer-thumb", cx)),
					),
				)
			});
		Some(
			deferred(anchored().position(point(px(0.), px(0.))).child(overlay))
				.with_priority(1)
				.into_any_element(),
		)
	}

	/// An author's mods with what can be told from them, split by section.
	fn author_page(&mut self, cx: &mut Context<Self>) -> AnyElement {
		let theme = cx.theme().clone();
		let Some(Screen::Author(page)) = self.stack.last() else {
			return div().into_any_element();
		};
		let (name, url, class, category, number) = (
			page.name.clone(),
			page.url.clone(),
			page.class,
			page.category,
			page.page,
		);
		let (loading, error) = (page.request.is_some(), page.error.clone());
		let mods = page.mods.clone();
		let downloads: f64 = mods.iter().map(|m| m.download_count).sum();
		let updated = mods
			.iter()
			.map(|m| m.date_modified.get(..10).unwrap_or_default())
			.max()
			.unwrap_or_default()
			.to_owned();
		let initial = name
			.chars()
			.next()
			.map(|c| c.to_uppercase().to_string())
			.unwrap_or_default();
		let mut stats = h_flex()
			.gap_3()
			.text_sm()
			.text_color(theme.muted_foreground);
		if !loading {
			stats = stats
				.child(t!("cf.author_mods", n = mods.len()).into_owned())
				.child(t!("cf.author_downloads", n = compact(downloads)).into_owned());
			if !updated.is_empty() {
				stats = stats.child(t!("cf.author_updated", date = updated).into_owned());
			}
		}
		let header = h_flex()
			.gap_4()
			.child(
				div()
					.size(px(72.))
					.flex_shrink_0()
					.rounded_full()
					.bg(theme.primary.opacity(0.2))
					.text_color(theme.primary)
					.text_2xl()
					.font_weight(FontWeight::SEMIBOLD)
					.flex()
					.items_center()
					.justify_center()
					.child(initial),
			)
			.child(
				v_flex()
					.flex_1()
					.min_w_0()
					.gap_1()
					.child(
						h_flex()
							.gap_2()
							.child(
								div()
									.text_2xl()
									.font_weight(FontWeight::SEMIBOLD)
									.truncate()
									.child(name.clone()),
							)
							.child(
								div()
									.px_1p5()
									.rounded(theme.radius)
									.bg(theme.muted)
									.text_xs()
									.child(t!("cf.author_tag").into_owned()),
							),
					)
					.child(stats),
			)
			.when(!url.is_empty(), |this| {
				this.child(
					Button::new("cf-author-site")
						.icon(Icon::new(IconName::ExternalLink))
						.label(t!("cf.author_profile"))
						.small()
						.outline()
						.on_click(move |_, _, cx| cx.open_url(&url)),
				)
			});

		// Sections the author has mods in, with counts.
		let mut counts: Vec<(u64, usize)> = Vec::new();
		for id in mods.iter().filter_map(|m| m.class_id) {
			match counts.iter_mut().find(|(c, _)| *c == id) {
				Some((_, n)) => *n += 1,
				None => counts.push((id, 1)),
			}
		}
		counts.sort_by_key(|a| std::cmp::Reverse(a.1));
		let class_name = |id: u64| {
			self.categories
				.iter()
				.find(|c| c.id == id)
				.map_or_else(|| id.to_string(), |c| c.name.clone())
		};
		let mut chips = h_flex().gap_1().flex_wrap().child(
			widgets::choice(
				"cf-class-all",
				t!("cf.author_all", n = mods.len()),
				class.is_none(),
			)
			.on_click(cx.listener(|this, _, _, cx| this.set_author_class(None, cx))),
		);
		for (ix, (id, n)) in counts.iter().enumerate() {
			let id = *id;
			chips = chips.child(
				widgets::choice(
					("cf-class", ix),
					format!("{} ({n})", class_name(id)),
					class == Some(id),
				)
				.on_click(cx.listener(move |this, _, _, cx| this.set_author_class(Some(id), cx))),
			);
		}

		// Categories inside the chosen section, like Hair or Tops.
		let mut inner: Vec<(Category, usize)> = Vec::new();
		if let Some(class) = class {
			for c in mods
				.iter()
				.filter(|m| m.class_id == Some(class))
				.flat_map(|m| &m.categories)
				.filter(|c| c.class_id == Some(class) && c.id != class)
			{
				match inner.iter_mut().find(|(k, _)| k.id == c.id) {
					Some((_, n)) => *n += 1,
					None => inner.push((c.clone(), 1)),
				}
			}
			inner.sort_by_key(|a| std::cmp::Reverse(a.1));
		}
		let mut sub = h_flex().gap_1().flex_wrap();
		for (ix, (c, n)) in inner.iter().enumerate() {
			let id = c.id;
			sub = sub.child(
				widgets::choice(
					("cf-cat", ix),
					format!("{} ({n})", c.name),
					category == Some(id),
				)
				.on_click(cx.listener(move |this, _, _, cx| {
					this.set_author_category(if category == Some(id) { None } else { Some(id) }, cx)
				})),
			);
		}

		let mut list = v_flex();
		if let Some(error) = error {
			list = list.child(div().text_color(theme.danger).child(error));
		} else if loading {
			list = list.child(hint(t!("cf.loading", name = name), cx));
		}
		let shown: Vec<&Mod> = mods
			.iter()
			.filter(|m| class.is_none() || m.class_id == class)
			.filter(|m| category.is_none_or(|c| m.categories.iter().any(|k| k.id == c)))
			.collect();
		let size = PAGE_SIZE as usize;
		let pages = shown.len().div_ceil(size).max(1);
		let number = number.min(pages - 1);
		for (ix, item) in shown.iter().skip(number * size).take(size).enumerate() {
			list = list.child(self.mod_row(ix, item, cx));
		}
		v_flex()
			.flex_1()
			.min_h_0()
			.gap_3()
			.child(h_flex().child(back_button(cx)))
			.child(header)
			.when(counts.len() > 1, |this| this.child(chips))
			.when(inner.len() > 1, |this| this.child(sub))
			.child(scrolled(list, &self.list_scroll))
			.children(pager(Pager::Author, number, pages, cx))
			.into_any_element()
	}

	fn set_author_class(&mut self, class: Option<u64>, cx: &mut Context<Self>) {
		if let Some(Screen::Author(page)) = self.stack.last_mut() {
			page.class = class;
			page.category = None;
			page.page = 0;
			cx.notify();
		}
	}

	/// Shows page `number` of the search or the author's list.
	fn go_to(&mut self, which: Pager, number: usize, cx: &mut Context<Self>) {
		self.list_scroll.set_offset(point(px(0.), px(0.)));
		match which {
			Pager::Search if self.complete => {
				self.page = number as u32;
				cx.notify();
			}
			Pager::Search => self.search(number as u32 * PAGE_SIZE, cx),
			Pager::Author => {
				if let Some(Screen::Author(page)) = self.stack.last_mut() {
					page.page = number;
				}
				cx.notify();
			}
		}
	}

	fn set_author_category(&mut self, category: Option<u64>, cx: &mut Context<Self>) {
		if let Some(Screen::Author(page)) = self.stack.last_mut() {
			page.category = category;
			page.page = 0;
			cx.notify();
		}
	}

	fn sort_button(&self) -> Button {
		let label = |sort: Sort| {
			match sort {
				Sort::Relevance => t!("cf.sort_relevance"),
				Sort::Popularity => t!("cf.sort_popular"),
				Sort::Updated => t!("cf.sort_updated"),
				Sort::Name => t!("cf.sort_name"),
				Sort::Downloads => t!("cf.sort_downloads"),
			}
			.into_owned()
		};
		let current = self.filter.sort;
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
		self.load_categories(cx);
		let view = cx.entity().downgrade();
		let current = self.filter.sort;
		let sort = self.sort_button().dropdown_menu(move |mut menu, _, _| {
			for (sort, label) in [
				(Sort::Relevance, t!("cf.sort_relevance")),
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
								this.filter.sort = sort;
								this.search(0, cx);
							});
						}),
				);
			}
			menu
		});
		let searching = self.searching.is_some();
		let toolbar =
			h_flex()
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
				.child(sort)
				.child({
					let view = cx.entity().downgrade();
					Button::new("cf-category")
						.label(self.filter.category.as_ref().map_or_else(
							|| t!("cf.all_categories").into_owned(),
							|c| c.name.clone(),
						))
						.small()
						.outline()
						.dropdown_caret(true)
						.disabled(self.categories.is_empty())
						.dropdown_menu({
							let categories = std::rc::Rc::new(self.categories.clone());
							let current = self.filter.category.as_ref().map(|c| c.id);
							move |menu, window, cx| {
								category_menu(menu, &view, &categories, current, window, cx)
							}
						})
				});
		let mut list = v_flex();
		if let Some(error) = &self.error {
			list = list.child(div().text_color(cx.theme().danger).child(error.clone()));
		}
		if self.results.is_empty() && !searching && self.error.is_none() {
			list = list.child(hint(t!("cf.nothing"), cx));
		}
		// Ranked results are all here; the API's come one page at a time.
		let results: Vec<Mod> = if self.complete {
			let start = self.page as usize * PAGE_SIZE as usize;
			self.results
				.iter()
				.skip(start)
				.take(PAGE_SIZE as usize)
				.cloned()
				.collect()
		} else {
			self.results.clone()
		};
		for (ix, item) in results.iter().enumerate() {
			list = list.child(self.mod_row(ix, item, cx));
		}
		// The API gives no results past the first 10 000.
		let pages = self.total.div_ceil(PAGE_SIZE).clamp(1, 10_000 / PAGE_SIZE) as usize;
		let pager = (!searching || self.total > 0)
			.then(|| pager(Pager::Search, self.page as usize, pages, cx))
			.flatten();
		v_flex()
			.flex_1()
			.min_h_0()
			.gap_3()
			.child(toolbar)
			.child(scrolled(list, &self.list_scroll))
			.children(pager)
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
							.child({
								let name = record.name.clone();
								div()
									.id(("cf-installed-name", ix))
									.truncate()
									.cursor_pointer()
									.hover(|this| this.underline())
									.font_weight(FontWeight::SEMIBOLD)
									.on_click(cx.listener(move |this, _, _, cx| {
										this.open_mod(mod_id, name.clone(), cx)
									}))
									.child(record.name.clone())
							})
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

/// The whole picture at `height`, never wider than its frame.
fn fitted(image: Arc<Image>, height: Pixels) -> Img {
	img(image)
		.h(height)
		.max_w_full()
		.object_fit(ObjectFit::Contain)
}

/// Previous and next over a picture; they must not open it as well.
fn arrows(id: &'static str, cx: &mut Context<CurseForgeView>) -> Div {
	h_flex()
		.absolute()
		.inset_0()
		.px_2()
		.justify_between()
		.items_center()
		.child(
			Button::new((id, 0usize))
				.icon(Icon::new(IconName::ChevronLeft))
				.small()
				.on_click(cx.listener(|this, _, _, cx| {
					this.step_shot(-1, cx);
					cx.stop_propagation();
				})),
		)
		.child(
			Button::new((id, 1usize))
				.icon(Icon::new(IconName::ChevronRight))
				.small()
				.on_click(cx.listener(|this, _, _, cx| {
					this.step_shot(1, cx);
					cx.stop_propagation();
				})),
		)
}

#[derive(Clone, Copy)]
enum Pager {
	Search,
	Author,
}

/// A list that scrolls, kept by `handle` so a new page starts at the top.
fn scrolled(list: Div, handle: &ScrollHandle) -> impl IntoElement {
	div()
		.id("cf-list")
		.flex_1()
		.min_h_0()
		.overflow_y_scroll()
		.track_scroll(handle)
		.vertical_scrollbar(handle)
		.child(list)
}

/// Page buttons: the first and last, two around the current one, and gaps between.
fn pager(
	which: Pager,
	current: usize,
	pages: usize,
	cx: &mut Context<CurseForgeView>,
) -> Option<AnyElement> {
	if pages < 2 {
		return None;
	}
	let mut numbers: Vec<usize> = vec![0, pages - 1];
	numbers.extend(current.saturating_sub(2)..=(current + 2).min(pages - 1));
	numbers.sort_unstable();
	numbers.dedup();
	let button = |id: usize, label: String, target: usize, cx: &mut Context<CurseForgeView>| {
		Button::new(("cf-page-btn", id))
			.label(label)
			.xsmall()
			.map(|b| {
				if target == current {
					b.primary()
				} else {
					b.ghost()
				}
			})
			.on_click(cx.listener(move |this, _, _, cx| this.go_to(which, target, cx)))
	};
	let mut row = h_flex().gap_1().justify_center().child(
		Button::new("cf-page-prev")
			.icon(Icon::new(IconName::ChevronLeft))
			.xsmall()
			.ghost()
			.disabled(current == 0)
			.on_click(
				cx.listener(move |this, _, _, cx| this.go_to(which, current.saturating_sub(1), cx)),
			),
	);
	let mut last = None;
	for n in numbers {
		if last.is_some_and(|l: usize| n > l + 1) {
			row = row.child(div().px_1().text_sm().child("..."));
		}
		row = row.child(button(n, (n + 1).to_string(), n, cx));
		last = Some(n);
	}
	row = row.child(
		Button::new("cf-page-next")
			.icon(Icon::new(IconName::ChevronRight))
			.xsmall()
			.ghost()
			.disabled(current + 1 >= pages)
			.on_click(cx.listener(move |this, _, _, cx| this.go_to(which, current + 1, cx))),
	);
	Some(row.into_any_element())
}

fn back_button(cx: &mut Context<CurseForgeView>) -> Button {
	Button::new("cf-back")
		.icon(Icon::new(IconName::ArrowLeft))
		.label(t!("cf.back"))
		.small()
		.ghost()
		.on_click(cx.listener(|this, _, _, cx| {
			this.stack.pop();
			cx.notify();
		}))
}

fn section(title: String, theme: &gpui_kit::component::Theme) -> Div {
	div()
		.pt_2()
		.font_weight(FontWeight::SEMIBOLD)
		.border_b_1()
		.border_color(theme.border)
		.child(title)
}

/// Every section of the website, with its categories in a submenu.
fn category_menu(
	menu: PopupMenu,
	view: &WeakEntity<CurseForgeView>,
	categories: &std::rc::Rc<Vec<Category>>,
	current: Option<u64>,
	window: &mut Window,
	cx: &mut Context<PopupMenu>,
) -> PopupMenu {
	let pick = |category: Option<Category>| {
		let view = view.clone();
		move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
			let category = category.clone();
			let _ = view.update(cx, |this, cx| {
				this.filter.category = category;
				this.search(0, cx);
			});
		}
	};
	let mut menu = menu.item(
		PopupMenuItem::new(t!("cf.all_categories"))
			.checked(current.is_none())
			.on_click(pick(None)),
	);
	for class in categories.iter().filter(|c| c.is_class()) {
		let inner: Vec<Category> = categories
			.iter()
			.filter(|c| !c.is_class() && c.class_id == Some(class.id))
			.cloned()
			.collect();
		if inner.is_empty() {
			menu = menu.item(
				PopupMenuItem::new(class.name.clone())
					.checked(current == Some(class.id))
					.on_click(pick(Some(class.clone()))),
			);
			continue;
		}
		let class_pick = pick(Some(class.clone()));
		let inner: Vec<(Category, _)> = inner
			.into_iter()
			.map(|c| {
				let on_click = pick(Some(c.clone()));
				(c, on_click)
			})
			.collect();
		let class_id = class.id;
		menu = menu.submenu(class.name.clone(), window, cx, move |mut sub, _, _| {
			sub = sub.item(
				PopupMenuItem::new(t!("cf.whole_class"))
					.checked(current == Some(class_id))
					.on_click(class_pick.clone()),
			);
			for (category, on_click) in &inner {
				sub = sub.item(
					PopupMenuItem::new(category.name.clone())
						.checked(current == Some(category.id))
						.on_click(on_click.clone()),
				);
			}
			sub
		});
	}
	menu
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
	fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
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
					this.stack.clear();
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
					this.stack.clear();
					cx.notify();
				})),
			);
		let body = match (self.stack.last(), self.tab) {
			(Some(Screen::Mod(_)), _) => self.mod_page(cx),
			(Some(Screen::Author(_)), _) => self.author_page(cx),
			(None, Tab::Search) => self.search_tab(cx),
			(None, Tab::Installed) => self.installed_tab(cx),
		};
		v_flex()
			.size_full()
			.p_5()
			.gap_4()
			.child(header)
			.child(tabs)
			.children(self.awaiting(cx))
			.children(self.viewer(window, cx))
			.child(body)
			.into_any_element()
	}
}
