use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::scroll::{ScrollableElement, Scrollbar};
use gpui_kit::component::{ActiveTheme, Disableable, Icon, Sizable, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use rust_i18n::t;
use s4mm_core::installed::Source;
use s4mm_core::library::{Action, FileInfo, ModInfo};

use crate::model::{Model, OUTSIDE};
use crate::widgets::{empty_state, format_date, format_size, hint};

const FILE_ROW: f32 = 30.;

/// The side tab about the mod picked in the list.
pub struct ModDetails {
	model: Entity<Model>,
	/// Open folders of the file tree, as paths inside the mod.
	open: HashSet<PathBuf>,
	/// The mod the open folders belong to; another pick starts over.
	shown: Option<String>,
	files_scroll: UniformListScrollHandle,
	_subscription: Subscription,
}

const INDENT: f32 = 18.;

/// One row of the file tree.
struct Line {
	depth: usize,
	name: String,
	/// The folder's path inside the mod; `None` for a file.
	folder: Option<PathBuf>,
	/// Indexes into the mod's file list: the file, or every file under the folder.
	files: Vec<usize>,
}

#[derive(Default)]
struct Dir {
	dirs: BTreeMap<String, Dir>,
	files: Vec<(String, usize)>,
}

impl Dir {
	fn all(&self, out: &mut Vec<usize>) {
		out.extend(self.files.iter().map(|(_, ix)| *ix));
		for dir in self.dirs.values() {
			dir.all(out);
		}
	}
}

/// Folders first, each chain of single folders shown as one row, like the Mods folder tree.
fn lines(files: &[FileInfo], open: &HashSet<PathBuf>) -> Vec<Line> {
	let mut root = Dir::default();
	for (ix, file) in files.iter().enumerate() {
		let parts: Vec<String> = file
			.path
			.components()
			.map(|c| c.as_os_str().to_string_lossy().into_owned())
			.collect();
		let Some((name, folders)) = parts.split_last() else {
			continue;
		};
		let mut dir = &mut root;
		for folder in folders {
			dir = dir.dirs.entry(folder.clone()).or_default();
		}
		dir.files.push((name.clone(), ix));
	}
	let mut out = Vec::new();
	emit(&root, Path::new(""), 0, open, &mut out);
	out
}

fn emit(dir: &Dir, path: &Path, depth: usize, open: &HashSet<PathBuf>, out: &mut Vec<Line>) {
	for (name, mut child) in &dir.dirs {
		let mut name = name.clone();
		let mut child_path = path.join(&name);
		while child.files.is_empty() && child.dirs.len() == 1 {
			let Some((next, inner)) = child.dirs.iter().next() else {
				break;
			};
			name = format!("{name}/{next}");
			child_path = child_path.join(next);
			child = inner;
		}
		let mut files = Vec::new();
		child.all(&mut files);
		out.push(Line {
			depth,
			name,
			folder: Some(child_path.clone()),
			files,
		});
		if open.contains(&child_path) {
			emit(child, &child_path, depth + 1, open, out);
		}
	}
	let mut sorted: Vec<&(String, usize)> = dir.files.iter().collect();
	sorted.sort_by_key(|(name, _)| name.to_lowercase());
	for (name, ix) in sorted {
		out.push(Line {
			depth,
			name: name.clone(),
			folder: None,
			files: vec![*ix],
		});
	}
}

/// Top folders open, so a mod in one wrapper folder shows its insides at once.
fn first_open(files: &[FileInfo]) -> HashSet<PathBuf> {
	lines(files, &HashSet::new())
		.into_iter()
		.filter_map(|line| line.folder)
		.collect()
}

impl ModDetails {
	pub fn new(model: Entity<Model>, cx: &mut Context<Self>) -> Self {
		let subscription = cx.observe(&model, |_, _, cx| cx.notify());
		Self {
			model,
			open: HashSet::new(),
			shown: None,
			files_scroll: UniformListScrollHandle::new(),
			_subscription: subscription,
		}
	}

	fn names(&self, cx: &App) -> BTreeMap<String, String> {
		self.model
			.read(cx)
			.library
			.as_ref()
			.map(|l| {
				l.mods
					.iter()
					.map(|m| (m.id.clone(), m.name.clone()))
					.collect()
			})
			.unwrap_or_default()
	}

	fn act(&self, action: Action, cx: &mut Context<Self>) {
		self.model.update(cx, |m, _| m.library_action(action));
	}

	fn source_link(source: &Source) -> (String, String) {
		match source {
			Source::Curseforge { mod_id, .. } => (
				"CurseForge".to_owned(),
				format!("https://www.curseforge.com/projects/{mod_id}"),
			),
			Source::Link { url, .. } => (
				s4mm_core::links::host_of(url)
					.map(s4mm_core::links::Host::label)
					.filter(|l| !l.is_empty())
					.unwrap_or("Link")
					.to_owned(),
				url.clone(),
			),
		}
	}

	fn mod_view(&self, info: &ModInfo, cx: &mut Context<Self>) -> AnyElement {
		let theme = cx.theme().clone();
		let names = self.names(cx);
		let name_of = |id: &String| names.get(id).cloned().unwrap_or_else(|| id.clone());
		// Whom this mod hides and who hides it, counted in files.
		let mut hides: BTreeMap<String, usize> = BTreeMap::new();
		let mut hidden_by: BTreeMap<String, usize> = BTreeMap::new();
		for file in &info.file_list {
			match &file.lost_to {
				Some(winner) => *hidden_by.entry(name_of(winner)).or_default() += 1,
				None => {
					for loser in &file.hides {
						*hides.entry(name_of(loser)).or_default() += 1;
					}
				}
			}
		}
		let list = |map: &BTreeMap<String, usize>| {
			map.iter()
				.map(|(name, n)| format!("{name} ({n})"))
				.collect::<Vec<_>>()
				.join(", ")
		};
		let line = |label: String, value: String| {
			h_flex()
				.gap_2()
				.text_sm()
				.child(
					div()
						.w(px(130.))
						.flex_shrink_0()
						.text_color(theme.muted_foreground)
						.child(label),
				)
				.child(div().flex_1().min_w_0().whitespace_normal().child(value))
		};
		let source = info.source.as_ref().map(Self::source_link);
		let id = info.id.clone();
		let files: std::rc::Rc<Vec<FileInfo>> = std::rc::Rc::new(info.file_list.clone());
		let lines = std::rc::Rc::new(lines(&files, &self.open));
		let mod_on = info.enabled;
		let file_rows = uniform_list(
			"mod-files",
			lines.len(),
			cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
				let theme = cx.theme().clone();
				let names = this.names(cx);
				range
					.map(|ix| {
						let line = &lines[ix];
						let under: Vec<&FileInfo> = line.files.iter().map(|&f| &files[f]).collect();
						let on = under.iter().filter(|f| f.enabled).count();
						let checked = on == under.len();
						let paths: Vec<PathBuf> = under.iter().map(|f| f.path.clone()).collect();
						let hidden = under.iter().filter(|f| f.lost_to.is_some()).count();
						let hiding = under
							.iter()
							.filter(|f| f.lost_to.is_none() && !f.hides.is_empty())
							.count();
						let (status, color) = match (&line.folder, under.first()) {
							(None, Some(file)) => match (&file.lost_to, file.hides.is_empty()) {
								(Some(winner), _) => (
									t!(
										"details.hidden_by",
										name = names.get(winner).cloned().unwrap_or_default()
									)
									.into_owned(),
									theme.danger,
								),
								(None, false) => (
									t!("details.hides", n = file.hides.len()).into_owned(),
									theme.success,
								),
								(None, true) => (String::new(), theme.muted_foreground),
							},
							_ if hidden > 0 => (
								t!("details.folder_hidden", n = hidden).into_owned(),
								theme.danger,
							),
							_ if hiding > 0 => (
								t!("details.folder_hides", n = hiding).into_owned(),
								theme.success,
							),
							_ => (String::new(), theme.muted_foreground),
						};
						let mod_id = id.clone();
						let folder = line.folder.clone();
						let open = folder.as_ref().is_some_and(|f| this.open.contains(f));
						let chevron = div()
							.id(("mod-file-chevron", ix))
							.size(px(16.))
							.flex_shrink_0()
							.flex()
							.items_center()
							.justify_center()
							.when_some(folder, |this, folder| {
								this.cursor_pointer()
									.child(
										Icon::new(if open {
											IconName::ChevronDown
										} else {
											IconName::ChevronRight
										})
										.xsmall()
										.text_color(theme.muted_foreground),
									)
									.on_click(cx.listener(move |this, _, _, cx| {
										if !this.open.remove(&folder) {
											this.open.insert(folder.clone());
										}
										cx.notify();
									}))
							});
						let icon = match &line.folder {
							Some(_) if open => IconName::FolderOpen,
							Some(_) => IconName::Folder,
							None if line.name.ends_with(".ts4script") => IconName::FileCode,
							None => IconName::Package,
						};
						h_flex()
							.id(("mod-file", ix))
							.h(px(FILE_ROW))
							.gap_1p5()
							.pr_3()
							.pl(px(line.depth as f32 * INDENT))
							.child(chevron)
							.child(
								Checkbox::new(("mod-file-on", ix))
									.checked(checked)
									.disabled(!mod_on)
									.on_click(cx.listener(move |this, _: &bool, _, cx| {
										this.act(
											Action::SetModFilesEnabled {
												id: mod_id.clone(),
												paths: paths.clone(),
												enabled: !checked,
											},
											cx,
										);
									})),
							)
							.child(Icon::new(icon).small().flex_shrink_0().text_color(
								if line.folder.is_some() {
									theme.primary
								} else {
									theme.muted_foreground
								},
							))
							.child(
								div()
									.flex_1()
									.min_w_0()
									.truncate()
									.text_sm()
									.when(on == 0, |this| {
										this.text_color(theme.muted_foreground).line_through()
									})
									.child(line.name.clone()),
							)
							.when(
								line.folder.is_some() && on > 0 && on < under.len(),
								|this| {
									this.child(
										div()
											.flex_shrink_0()
											.text_xs()
											.text_color(theme.muted_foreground)
											.child(
												t!("mods.tag_some_off", n = under.len() - on)
													.into_owned(),
											),
									)
								},
							)
							.child(
								div()
									.flex_shrink_0()
									.max_w(px(220.))
									.truncate()
									.text_xs()
									.text_color(color)
									.child(status),
							)
					})
					.collect::<Vec<_>>()
			}),
		)
		.track_scroll(&self.files_scroll)
		.size_full();
		v_flex()
			.size_full()
			.gap_2()
			.child(
				h_flex()
					.gap_2()
					.child(
						div()
							.flex_1()
							.min_w_0()
							.truncate()
							.text_lg()
							.font_weight(FontWeight::SEMIBOLD)
							.when(!info.enabled, |this| {
								this.text_color(theme.muted_foreground)
							})
							.child(info.name.clone()),
					)
					.when_some(source.clone(), |this, (_, url)| {
						this.child(
							Button::new("details-open-source")
								.label(t!("details.open_source"))
								.small()
								.outline()
								.on_click(move |_, _, cx| cx.open_url(&url)),
						)
					}),
			)
			.child(line(
				t!("details.state").into_owned(),
				if info.enabled {
					t!("details.on").into_owned()
				} else {
					t!("details.off").into_owned()
				},
			))
			.when_some(source, |this, (label, url)| {
				let open = url.clone();
				this.child(
					h_flex()
						.gap_2()
						.text_sm()
						.child(
							div()
								.w(px(130.))
								.flex_shrink_0()
								.text_color(theme.muted_foreground)
								.child(t!("details.source").into_owned()),
						)
						.child(
							div()
								.id("details-source-link")
								.flex_1()
								.min_w_0()
								.whitespace_normal()
								.cursor_pointer()
								.text_color(theme.link)
								.hover(|this| this.underline())
								.on_click(move |_, _, cx| cx.open_url(&open))
								.child(label),
						),
				)
			})
			.when(!info.version.is_empty(), |this| {
				this.child(line(
					t!("details.version").into_owned(),
					info.version.clone(),
				))
			})
			.child(line(
				t!("details.files").into_owned(),
				t!(
					"details.files_value",
					n = info.files,
					size = format_size(info.size),
					off = info.disabled_files
				)
				.into_owned(),
			))
			.child(line(
				t!("details.added").into_owned(),
				format_date(info.added),
			))
			.when(!hides.is_empty(), |this| {
				this.child(line(t!("details.hides_mods").into_owned(), list(&hides)))
			})
			.when(!hidden_by.is_empty(), |this| {
				this.child(line(
					t!("details.hidden_by_mods").into_owned(),
					list(&hidden_by),
				))
			})
			.child(
				div()
					.pt_2()
					.text_sm()
					.font_weight(FontWeight::SEMIBOLD)
					.child(t!("details.file_list").into_owned()),
			)
			.child(
				v_flex()
					.flex_1()
					.min_h_0()
					.rounded(theme.radius)
					.border_1()
					.border_color(theme.border)
					.px_2()
					.relative()
					.child(file_rows)
					.child(
						div()
							.absolute()
							.top_0()
							.right_0()
							.bottom_0()
							.w(Scrollbar::width())
							.child(Scrollbar::vertical(&self.files_scroll)),
					),
			)
			.into_any_element()
	}

	/// Files in Mods no library mod owns, by top folder, each movable into the library.
	fn outside_view(&self, cx: &mut Context<Self>) -> AnyElement {
		let theme = cx.theme().clone();
		let files = self.model.read(cx).outside_files();
		if files.is_empty() {
			return empty_state(t!("details.outside_empty"), cx);
		}
		let mut groups: BTreeMap<String, Vec<PathBuf>> = BTreeMap::new();
		for file in files {
			let top = match file.components().count() {
				1 => s4mm_core::mods::active_path(&file)
					.file_stem()
					.map(|s| s.to_string_lossy().into_owned())
					.unwrap_or_default(),
				_ => file
					.components()
					.next()
					.map(|c| c.as_os_str().to_string_lossy().into_owned())
					.unwrap_or_default(),
			};
			groups.entry(top).or_default().push(file);
		}
		let all: Vec<(String, Vec<PathBuf>)> = groups.clone().into_iter().collect();
		let mut list = v_flex().gap_1();
		for (ix, (name, files)) in groups.into_iter().enumerate() {
			let count = files.len();
			let action = Action::Adopt {
				name: name.clone(),
				files,
			};
			list = list.child(
				h_flex()
					.gap_2()
					.py_1()
					.border_b_1()
					.border_color(theme.border)
					.child(div().flex_1().min_w_0().truncate().child(name))
					.child(
						div()
							.text_sm()
							.text_color(theme.muted_foreground)
							.child(t!("details.n_files", n = count).into_owned()),
					)
					.child(
						Button::new(("adopt-group", ix))
							.label(t!("details.adopt"))
							.xsmall()
							.outline()
							.on_click(cx.listener(move |this, _, _, cx| {
								this.act(action.clone(), cx);
							})),
					),
			);
		}
		v_flex()
			.size_full()
			.gap_2()
			.child(
				h_flex()
					.gap_2()
					.child(
						div()
							.flex_1()
							.text_lg()
							.font_weight(FontWeight::SEMIBOLD)
							.child(t!("lib.outside").into_owned()),
					)
					.child(
						Button::new("adopt-all")
							.label(t!("details.adopt_all", n = all.len()))
							.small()
							.primary()
							.on_click(cx.listener(move |this, _, _, cx| {
								for (name, files) in &all {
									this.act(
										Action::Adopt {
											name: name.clone(),
											files: files.clone(),
										},
										cx,
									);
								}
							})),
					),
			)
			.child(hint(t!("details.outside_hint"), cx))
			.child(
				div()
					.flex_1()
					.min_h_0()
					.child(list.size_full().overflow_y_scrollbar()),
			)
			.into_any_element()
	}
}

impl Render for ModDetails {
	fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
		let model = self.model.read(cx);
		let selected = model.selected_mod.clone();
		let info = selected
			.as_deref()
			.and_then(|id| model.library.as_ref()?.get(id).cloned());
		if selected != self.shown {
			self.open = info
				.as_ref()
				.map(|i| first_open(&i.file_list))
				.unwrap_or_default();
			self.shown = selected.clone();
		}
		match (selected.as_deref(), info) {
			(Some(OUTSIDE), _) => self.outside_view(cx),
			(_, Some(info)) => self.mod_view(&info, cx),
			_ => empty_state(t!("details.none"), cx),
		}
	}
}
