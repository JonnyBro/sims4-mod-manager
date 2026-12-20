use std::cmp::Ordering;
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;

use gpui_kit::assets::IconName;
use gpui_kit::component::menu::{PopupMenu, PopupMenuItem};
use gpui_kit::component::table::{Column, ColumnSort, TableDelegate, TableState};
use gpui_kit::component::{ActiveTheme, Icon, Sizable, h_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use jonny_rust_ui::badge::{Badge, Tone};
use jonny_rust_ui::theme;
use rust_i18n::t;
use s4mm_core::mods::Problem;
use s4mm_core::tree::{Node, NodeId, Tree};

use super::columns::{Remembered, SavedWidths, centered};
use crate::cli::kind_label;
use crate::model::Model;
use crate::widgets::{self, format_date, format_size};

pub const ROW_HEIGHT: f32 = 34.;
const PREVIEW_SIZE: f32 = 28.;
const INDENT: f32 = 18.;

const PREVIEW: usize = 0;
const NAME: usize = 1;
const OWNER: usize = 2;
const KIND: usize = 3;
const FILES: usize = 4;
const SIZE: usize = 5;
const MODIFIED: usize = 6;
const PROBLEMS: usize = 7;

/// Whose files a row holds, with a library.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Owner {
	/// No library, or an empty folder.
	Unknown,
	Outside,
	Mod(String),
	/// Files of several mods, or of mods and files outside the library.
	Several,
}

pub struct Row {
	pub id: NodeId,
	depth: usize,
}

#[derive(Default)]
pub struct ModsTable {
	widths: SavedWidths,
	tree: Arc<Tree>,
	/// Where the tree's relative paths start.
	mods_dir: PathBuf,
	/// The menu turns mods on and off through it.
	model: Option<WeakEntity<Model>>,
	/// Paths of open folders, so they stay open after a rescan.
	expanded: HashSet<PathBuf>,
	/// Per node: passes the filter itself or has a descendant that does.
	shown: Vec<bool>,
	rows: Vec<Row>,
	sort: Option<(usize, ColumnSort)>,
	filter: String,
	problems_only: bool,
	/// Per node; empty without a library.
	owners: Vec<Owner>,
	/// Library mod names by id.
	names: std::collections::HashMap<String, String>,
}

impl ModsTable {
	pub fn set_tree(&mut self, tree: Arc<Tree>, mods_dir: PathBuf) {
		self.tree = tree;
		self.mods_dir = mods_dir;
		self.owners.clear();
		self.apply_filter();
	}

	/// Works out whose files each row holds; `None` when there is no library.
	pub fn set_library(&mut self, library: Option<&s4mm_core::library::Snapshot>) {
		let Some(library) = library else {
			self.owners.clear();
			self.names.clear();
			return;
		};
		self.names = library
			.mods
			.iter()
			.map(|m| (m.id.clone(), m.name.clone()))
			.collect();
		let nodes = &self.tree.nodes;
		let mut owners = vec![Owner::Unknown; nodes.len()];
		// Children always come after their parent, so going backwards sees them first.
		for id in (0..nodes.len()).rev() {
			let node = &nodes[id];
			owners[id] = if node.is_folder() {
				node.children
					.iter()
					.map(|&c| owners[c].clone())
					.filter(|o| *o != Owner::Unknown)
					.reduce(|a, b| if a == b { a } else { Owner::Several })
					.unwrap_or(Owner::Unknown)
			} else {
				match library.owners.get(&node.path) {
					Some(mod_id) => Owner::Mod(mod_id.clone()),
					None => Owner::Outside,
				}
			};
		}
		self.owners = owners;
	}

	pub fn owner(&self, id: NodeId) -> &Owner {
		self.owners.get(id).unwrap_or(&Owner::Unknown)
	}

	fn owner_name(&self, id: NodeId) -> String {
		match self.owner(id) {
			Owner::Unknown => String::new(),
			Owner::Outside => t!("lib.outside").into_owned(),
			Owner::Mod(mod_id) => self.names.get(mod_id).cloned().unwrap_or_default(),
			Owner::Several => t!("mods.owner_several").into_owned(),
		}
	}

	pub fn set_filter(&mut self, filter: &str, problems_only: bool) {
		self.filter = filter.to_lowercase();
		self.problems_only = problems_only;
		self.apply_filter();
	}

	pub fn set_model(&mut self, model: WeakEntity<Model>) {
		self.model = Some(model);
	}

	/// With a library: which files under `id` it laid out, and which it does not own.
	fn split_managed(&self, id: NodeId, cx: &App) -> Option<(Vec<PathBuf>, Vec<PathBuf>)> {
		let model = self.model.as_ref()?.upgrade()?;
		let model = model.read(cx);
		model.library.as_ref()?;
		let (managed, loose) = self
			.tree
			.files_under(id)
			.into_iter()
			.map(|f| f.path.clone())
			.partition(|p| model.is_managed(p));
		Some((managed, loose))
	}

	pub fn tree(&self) -> &Tree {
		&self.tree
	}

	pub fn row(&self, row_ix: usize) -> Option<&Node> {
		self.rows.get(row_ix).map(|r| &self.tree.nodes[r.id])
	}

	pub fn row_id(&self, row_ix: usize) -> Option<NodeId> {
		self.rows.get(row_ix).map(|r| r.id)
	}

	/// Files that pass the filter.
	pub fn shown_files(&self) -> usize {
		self.tree
			.nodes
			.iter()
			.zip(&self.shown)
			.filter(|(n, shown)| **shown && !n.is_folder())
			.count()
	}

	pub fn toggle(&mut self, id: NodeId) {
		let path = self.tree.nodes[id].path.clone();
		if !self.expanded.remove(&path) {
			self.expanded.insert(path);
		}
		self.flatten();
	}

	/// Opens or closes `id` and every folder inside it.
	pub fn expand_under(&mut self, id: NodeId, open: bool) {
		let mut stack = vec![id];
		while let Some(id) = stack.pop() {
			let node = &self.tree.nodes[id];
			if node.is_folder() {
				if open {
					self.expanded.insert(node.path.clone());
				} else {
					self.expanded.remove(&node.path);
				}
				stack.extend(&node.children);
			}
		}
		self.flatten();
	}

	pub fn expand_all(&mut self, open: bool) {
		self.expanded.clear();
		if open {
			self.expanded.extend(
				self.tree
					.nodes
					.iter()
					.filter(|n| n.is_folder())
					.map(|n| n.path.clone()),
			);
		}
		self.flatten();
	}

	fn filtering(&self) -> bool {
		!self.filter.is_empty() || self.problems_only
	}

	fn is_open(&self, node: &Node) -> bool {
		self.filtering() || self.expanded.contains(&node.path)
	}

	fn apply_filter(&mut self) {
		let nodes = &self.tree.nodes;
		let text_match = |node: &Node| {
			!self.filter.is_empty() && node.name.to_lowercase().contains(&self.filter)
		};
		let problems_ok = |node: &Node| !self.problems_only || node.problems > 0;
		// A folder that matches the search brings everything inside it along.
		let mut inside_match = vec![false; nodes.len()];
		for id in 1..nodes.len() {
			let parent = nodes[id].parent.unwrap_or(Tree::ROOT);
			inside_match[id] =
				inside_match[parent] || (parent != Tree::ROOT && text_match(&nodes[parent]));
		}
		let mut shown = vec![false; nodes.len()];
		// Children always come after their parent, so going backwards sees them first.
		for id in (0..nodes.len()).rev() {
			let node = &nodes[id];
			let own = (self.filter.is_empty() || text_match(node) || inside_match[id])
				&& problems_ok(node)
				&& (!node.is_folder() || !self.problems_only);
			shown[id] = own || node.children.iter().any(|&c| shown[c]);
		}
		self.shown = shown;
		self.flatten();
	}

	fn flatten(&mut self) {
		let mut rows = Vec::new();
		self.push_children(Tree::ROOT, 0, &mut rows);
		self.rows = rows;
	}

	fn push_children(&self, id: NodeId, depth: usize, rows: &mut Vec<Row>) {
		let mut children: Vec<NodeId> = self.tree.nodes[id]
			.children
			.iter()
			.copied()
			.filter(|&c| self.shown.get(c).copied().unwrap_or(true))
			.collect();
		self.sort_children(&mut children);
		for child in children {
			rows.push(Row { id: child, depth });
			let node = &self.tree.nodes[child];
			if node.is_folder() && self.is_open(node) {
				self.push_children(child, depth + 1, rows);
			}
		}
	}

	/// Folders stay above files; the sort orders each group.
	fn sort_children(&self, children: &mut [NodeId]) {
		let (col, sort) = self.sort.unwrap_or((NAME, ColumnSort::Default));
		let nodes = &self.tree.nodes;
		children.sort_by(|&a_id, &b_id| {
			let (a, b) = (&nodes[a_id], &nodes[b_id]);
			let folders = b.is_folder().cmp(&a.is_folder());
			if folders != Ordering::Equal || sort == ColumnSort::Default {
				return folders;
			}
			let ordering = match col {
				KIND => a.kind.cmp(&b.kind),
				FILES => a.files.cmp(&b.files),
				OWNER => self.owner_name(a_id).cmp(&self.owner_name(b_id)),
				SIZE => a.size.cmp(&b.size),
				MODIFIED => a.modified.cmp(&b.modified),
				PROBLEMS => a.problems.cmp(&b.problems),
				_ => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
			};
			if sort == ColumnSort::Descending {
				ordering.reverse()
			} else {
				ordering
			}
		});
	}
}

impl ModsTable {
	fn cell(&self, row_ix: usize, col_ix: usize, cx: &mut Context<TableState<Self>>) -> AnyElement {
		let theme = cx.theme().clone();
		let Some(row) = self.rows.get(row_ix) else {
			return div().into_any_element();
		};
		let (id, depth) = (row.id, row.depth);
		let node = &self.tree.nodes[id];
		let muted = theme.muted_foreground;
		let off = node.files > 0 && node.disabled == node.files;
		let right = |text: String| div().w_full().text_right().whitespace_nowrap().child(text);
		match col_ix {
			// Real previews come from the packages later; until then files get the same box.
			PREVIEW if !node.is_folder() => div()
				// The column has a fixed width, so the box only shrinks.
				.size(px(PREVIEW_SIZE * theme::scale(cx).min(1.)))
				.flex_shrink_0()
				.rounded(theme.radius)
				.bg(theme.muted)
				.flex()
				.items_center()
				.justify_center()
				.child(
					Icon::new(IconName::Image)
						.xsmall()
						.text_color(muted.opacity(0.6)),
				)
				.into_any_element(),
			NAME => {
				let open = node.is_folder() && self.is_open(node);
				let icon = if node.is_folder() {
					if open {
						IconName::FolderOpen
					} else {
						IconName::Folder
					}
				} else if node.file.as_ref().is_some_and(|f| f.is_script()) {
					IconName::FileCode
				} else {
					IconName::Package
				};
				let chevron = div()
					.id(("toggle", id))
					.size(px(16.))
					.flex_shrink_0()
					.flex()
					.items_center()
					.justify_center()
					.when(node.is_folder(), |this| {
						this.cursor_pointer()
							.child(
								Icon::new(if open {
									IconName::ChevronDown
								} else {
									IconName::ChevronRight
								})
								.xsmall()
								.text_color(muted),
							)
							.on_click(cx.listener(move |table, _, _, cx| {
								cx.stop_propagation();
								table.delegate_mut().toggle(id);
								table.refresh(cx);
							}))
					});
				h_flex()
					.w_full()
					.gap_1p5()
					.pl(px(depth as f32 * INDENT))
					.child(chevron)
					.child(Icon::new(icon).small().flex_shrink_0().text_color(
						if node.is_folder() {
							theme.primary
						} else {
							muted
						},
					))
					.child(
						div()
							.flex_1()
							.min_w_0()
							.truncate()
							.when(off, |this| this.text_color(muted).line_through())
							.child(node.name.clone()),
					)
					.when(node.disabled > 0, |this| {
						let tag = if off && !node.is_folder() {
							t!("mods.tag_off").into_owned()
						} else if off {
							t!("mods.tag_all_off").into_owned()
						} else {
							t!("mods.tag_some_off", n = node.disabled).into_owned()
						};
						this.child(Badge::new(Tone::Muted, tag).hollow())
					})
					.into_any_element()
			}
			OWNER => {
				let outside = matches!(self.owner(id), Owner::Outside | Owner::Several);
				div()
					.truncate()
					.when(outside, |this| this.text_color(muted))
					.child(self.owner_name(id))
					.into_any_element()
			}
			KIND => div()
				.truncate()
				.when(off, |this| this.text_color(muted))
				.child(kind_label(node.kind))
				.into_any_element(),
			FILES if node.is_folder() => right(node.files.to_string()).into_any_element(),
			SIZE => right(format_size(node.size)).into_any_element(),
			MODIFIED => div()
				.text_color(muted)
				.whitespace_nowrap()
				.child(format_date(node.modified))
				.into_any_element(),
			PROBLEMS if node.problems > 0 => right(node.problems.to_string())
				.text_color(theme.warning)
				.font_weight(FontWeight::SEMIBOLD)
				.into_any_element(),
			_ => div().into_any_element(),
		}
	}
}

impl Remembered for ModsTable {
	const KEY: &'static str = "mods-folder";

	fn widths_mut(&mut self) -> &mut SavedWidths {
		&mut self.widths
	}
}

impl TableDelegate for ModsTable {
	fn columns_count(&self, _: &App) -> usize {
		8
	}

	fn rows_count(&self, _: &App) -> usize {
		self.rows.len()
	}

	fn column(&self, col_ix: usize, _: &App) -> Column {
		let column = match col_ix {
			PREVIEW => Column::new("preview", "").width(px(48.)).resizable(false),
			NAME => Column::new("name", t!("mods.col_name"))
				.width(px(360.))
				.min_width(px(160.))
				.sortable(),
			OWNER => Column::new("owner", t!("mods.col_owner"))
				.width(px(180.))
				.sortable(),
			KIND => Column::new("kind", t!("mods.col_kind"))
				.width(px(140.))
				.sortable(),
			FILES => Column::new("files", t!("mods.col_files"))
				.width(px(70.))
				.text_right()
				.sortable(),
			SIZE => Column::new("size", t!("mods.col_size"))
				.width(px(90.))
				.text_right()
				.sortable(),
			MODIFIED => Column::new("modified", t!("mods.col_modified"))
				.width(px(110.))
				.sortable(),
			_ => Column::new("problems", t!("mods.col_problems"))
				.width(px(90.))
				.text_right()
				.sortable(),
		};
		self.widths.apply(col_ix, column)
	}

	fn perform_sort(
		&mut self,
		col_ix: usize,
		sort: ColumnSort,
		_: &mut Window,
		cx: &mut Context<TableState<Self>>,
	) {
		self.sort = Some((col_ix, sort));
		self.flatten();
		cx.notify();
	}

	fn render_td(
		&mut self,
		row_ix: usize,
		col_ix: usize,
		_: &mut Window,
		cx: &mut Context<TableState<Self>>,
	) -> impl IntoElement {
		centered(self.cell(row_ix, col_ix, cx))
	}

	fn context_menu(
		&mut self,
		row_ix: usize,
		menu: PopupMenu,
		_: &mut Window,
		cx: &mut Context<TableState<Self>>,
	) -> PopupMenu {
		let Some(id) = self.row_id(row_ix) else {
			return menu;
		};
		let split = self.split_managed(id, cx);
		let has_managed = split.as_ref().is_some_and(|(m, _)| !m.is_empty());
		let node = &self.tree.nodes[id];
		let path = self.mods_dir.join(&node.path);
		let name = node.name.clone();
		let table = cx.entity().downgrade();
		let expand = move |open: bool| {
			let table = table.clone();
			move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
				let _ = table.update(cx, |table, cx| {
					table.delegate_mut().expand_under(id, open);
					table.refresh(cx);
				});
			}
		};
		let toggle = |enabled: bool| {
			let model = self.model.clone();
			let files: Vec<PathBuf> = self
				.tree
				.files_under(id)
				.into_iter()
				.filter(|f| f.enabled != enabled)
				.map(|f| f.path.clone())
				.collect();
			move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
				if let Some(model) = &model {
					let files = files.clone();
					let _ = model.update(cx, |m, _| m.set_enabled(files, enabled));
				}
			}
		};
		let folder = node.is_folder();
		let mut menu = menu;
		// Library mods are switched in the list; only files outside it are switched here.
		let switchable = !has_managed;
		if switchable && node.disabled < node.files {
			let label = if folder {
				t!("mods.menu_disable_all")
			} else {
				t!("mods.menu_disable")
			};
			menu = menu.item(
				PopupMenuItem::new(label)
					.icon(Icon::new(IconName::EyeOff))
					.on_click(toggle(false)),
			);
		}
		if switchable && node.disabled > 0 {
			let label = if folder {
				t!("mods.menu_enable_all")
			} else {
				t!("mods.menu_enable")
			};
			menu = menu.item(
				PopupMenuItem::new(label)
					.icon(Icon::new(IconName::Eye))
					.on_click(toggle(true)),
			);
		}
		let too_deep: Vec<PathBuf> = self
			.tree
			.files_under(id)
			.into_iter()
			.filter(|f| matches!(f.problem, Some(Problem::TooDeep { .. })))
			.map(|f| f.path.clone())
			.collect();
		// Moving a library file in Mods would only make the library lay it out again.
		if !too_deep.is_empty() && !has_managed {
			let model = self.model.clone();
			menu = menu.item(
				PopupMenuItem::new(t!("mods.menu_fix_depth"))
					.icon(Icon::new(IconName::ArrowUp))
					.on_click(move |_, _, cx| {
						if let Some(model) = &model {
							let files = too_deep.clone();
							let _ = model.update(cx, |m, _| m.fix_depth(files));
						}
					}),
			);
		}
		if let Some((_, loose)) = &split
			&& !loose.is_empty()
		{
			let model = self.model.clone();
			let files = loose.clone();
			let mod_name = if node.is_folder() {
				node.path
					.file_name()
					.map(|n| n.to_string_lossy().into_owned())
					.unwrap_or_else(|| node.name.clone())
			} else {
				s4mm_core::mods::active_path(&node.path)
					.file_stem()
					.map(|n| n.to_string_lossy().into_owned())
					.unwrap_or_default()
			};
			menu = menu.item(
				PopupMenuItem::new(t!("lib.adopt", n = loose.len()))
					.icon(Icon::new(IconName::Package))
					.on_click(move |_, _, cx| {
						if let Some(model) = &model {
							let action = s4mm_core::library::Action::Adopt {
								name: mod_name.clone(),
								files: files.clone(),
							};
							let _ = model.update(cx, |m, _| m.library_action(action));
						}
					}),
			);
		}
		if node.files > 0 {
			menu = menu.separator();
		}
		let mut menu = if folder {
			let open_path = path.clone();
			menu.item(
				PopupMenuItem::new(t!("mods.menu_open_folder"))
					.icon(Icon::new(IconName::FolderOpen))
					.on_click(move |_, _, _| widgets::open_with_desktop(&open_path)),
			)
			.separator()
			.item(PopupMenuItem::new(t!("mods.menu_expand")).on_click(expand(true)))
			.item(PopupMenuItem::new(t!("mods.menu_collapse")).on_click(expand(false)))
		} else {
			let show_path = path.clone();
			menu.item(
				PopupMenuItem::new(t!("mods.menu_show_file"))
					.icon(Icon::new(IconName::FolderOpen))
					.on_click(move |_, _, _| widgets::show_in_folder(&show_path)),
			)
		};
		let path_text = path.display().to_string();
		menu = menu
			.separator()
			.item(
				PopupMenuItem::new(t!("mods.menu_copy_path"))
					.icon(Icon::new(IconName::Copy))
					.on_click(move |_, _, cx| {
						cx.write_to_clipboard(ClipboardItem::new_string(path_text.clone()));
					}),
			)
			.item(
				PopupMenuItem::new(t!("mods.menu_copy_name")).on_click(move |_, _, cx| {
					cx.write_to_clipboard(ClipboardItem::new_string(name.clone()));
				}),
			);
		if has_managed {
			return menu;
		}
		let model = self.model.clone();
		let relative = node.path.clone();
		menu.separator().item(
			PopupMenuItem::new(t!("mods.menu_trash"))
				.icon(Icon::new(IconName::Trash))
				.on_click(move |_, _, cx| {
					if let Some(model) = &model {
						let paths = vec![relative.clone()];
						let _ = model.update(cx, |m, _| m.trash(paths));
					}
				}),
		)
	}

	fn cell_text(&self, row_ix: usize, col_ix: usize, _: &App) -> String {
		let Some(node) = self.row(row_ix) else {
			return String::new();
		};
		match col_ix {
			NAME => node.name.clone(),
			OWNER => self.owner_name(self.row_id(row_ix).unwrap_or(Tree::ROOT)),
			KIND => kind_label(node.kind),
			FILES => node.files.to_string(),
			SIZE => format_size(node.size),
			MODIFIED => format_date(node.modified),
			PROBLEMS => node.problems.to_string(),
			_ => String::new(),
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use s4mm_core::mods::{FileKind, Mod, ModFile, ModList, PackageKind, Problem};
	// gpui_kit's prelude has a `test` attribute of its own.
	use ::core::prelude::v1::test;

	fn table() -> ModsTable {
		let file = |path: &str, problem: bool| ModFile {
			path: PathBuf::from(path),
			enabled: true,
			kind: Some(FileKind::Package {
				kind: PackageKind::Cas,
				resources: 1,
			}),
			size: 1,
			modified: 0,
			problem: problem.then_some(Problem::TooDeep { depth: 9, max: 5 }),
		};
		let list = ModList {
			mods: vec![Mod {
				name: String::new(),
				folder: PathBuf::new(),
				files: vec![
					file("A/one.package", false),
					file("A/Deep/two.package", true),
					file("B/three.package", false),
					file("loose.package", false),
				],
			}],
			other_files: 0,
			resource_cfg: Default::default(),
		};
		let mut table = ModsTable::default();
		table.set_tree(Arc::new(Tree::build(&list)), PathBuf::from("/Mods"));
		table
	}

	fn names(table: &ModsTable) -> Vec<String> {
		(0..table.rows.len())
			.map(|i| {
				let row = &table.rows[i];
				format!("{}{}", " ".repeat(row.depth), table.tree.nodes[row.id].name)
			})
			.collect()
	}

	#[test]
	fn folders_open_and_close() {
		let mut table = table();
		assert_eq!(names(&table), ["A", "B", "loose.package"]);
		let a = table.row_id(0).unwrap();
		table.toggle(a);
		assert_eq!(
			names(&table),
			["A", " Deep", " one.package", "B", "loose.package"]
		);
		table.toggle(a);
		assert_eq!(names(&table), ["A", "B", "loose.package"]);
	}

	#[test]
	fn opens_a_whole_branch() {
		let mut table = table();
		let a = table.row_id(0).unwrap();
		table.expand_under(a, true);
		assert_eq!(
			names(&table),
			[
				"A",
				" Deep",
				"  two.package",
				" one.package",
				"B",
				"loose.package"
			]
		);
		table.expand_under(a, false);
		assert_eq!(names(&table), ["A", "B", "loose.package"]);
	}

	#[test]
	fn filters_keep_parents_open() {
		let mut table = table();
		table.set_filter("", true);
		assert_eq!(names(&table), ["A", " Deep", "  two.package"]);
		table.set_filter("three", false);
		assert_eq!(names(&table), ["B", " three.package"]);
		assert_eq!(table.shown_files(), 1);
		table.set_filter("deep", false);
		assert_eq!(names(&table), ["A", " Deep", "  two.package"]);
		table.set_filter("", false);
		assert_eq!(names(&table), ["A", "B", "loose.package"]);
	}
}
