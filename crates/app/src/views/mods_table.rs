use std::cmp::Ordering;
use std::sync::Arc;

use gpui_kit::component::ActiveTheme;
use gpui_kit::component::table::{Column, ColumnSort, TableDelegate, TableState};
use gpui_kit::prelude::*;
use gpui_kit::*;
use rust_i18n::t;
use s4mm_core::mods::{Mod, ModList};

use super::columns::{Remembered, SavedWidths};
use crate::cli::kind_label;
use crate::theme::Mono;
use crate::widgets::{format_date, format_size};

const NAME: usize = 0;
const FOLDER: usize = 1;
const KIND: usize = 2;
const FILES: usize = 3;
const SIZE: usize = 4;
const MODIFIED: usize = 5;
const PROBLEMS: usize = 6;

#[derive(Default)]
pub struct ModsTable {
	widths: SavedWidths,
	list: Arc<ModList>,
	/// Indexes into `list.mods` that pass the filter, in display order.
	order: Vec<usize>,
	sort: Option<(usize, ColumnSort)>,
	filter: String,
	problems_only: bool,
}

impl ModsTable {
	pub fn set_list(&mut self, list: Arc<ModList>) {
		self.list = list;
		self.apply();
	}

	pub fn set_filter(&mut self, filter: &str, problems_only: bool) {
		self.filter = filter.to_lowercase();
		self.problems_only = problems_only;
		self.apply();
	}

	pub fn row(&self, row_ix: usize) -> Option<&Mod> {
		self.list.mods.get(*self.order.get(row_ix)?)
	}

	pub fn shown(&self) -> usize {
		self.order.len()
	}

	fn apply(&mut self) {
		let filter = &self.filter;
		self.order = self
			.list
			.mods
			.iter()
			.enumerate()
			.filter(|(_, m)| !self.problems_only || m.problems() > 0)
			.filter(|(_, m)| {
				filter.is_empty()
					|| m.name.to_lowercase().contains(filter)
					|| m.folder.to_string_lossy().to_lowercase().contains(filter)
			})
			.map(|(ix, _)| ix)
			.collect();
		let (col, sort) = self.sort.unwrap_or((NAME, ColumnSort::Default));
		if sort == ColumnSort::Default {
			return;
		}
		let mods = &self.list.mods;
		self.order.sort_by(|&a, &b| {
			let (a, b) = (&mods[a], &mods[b]);
			let ordering = match col {
				NAME => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
				FOLDER => a.folder.cmp(&b.folder),
				KIND => a.kind().cmp(&b.kind()),
				FILES => a.files.len().cmp(&b.files.len()),
				SIZE => a.size().cmp(&b.size()),
				MODIFIED => a.modified().cmp(&b.modified()),
				PROBLEMS => a.problems().cmp(&b.problems()),
				_ => Ordering::Equal,
			};
			if sort == ColumnSort::Descending {
				ordering.reverse()
			} else {
				ordering
			}
		});
	}
}

impl Remembered for ModsTable {
	const KEY: &'static str = "mods";

	fn widths_mut(&mut self) -> &mut SavedWidths {
		&mut self.widths
	}
}

impl TableDelegate for ModsTable {
	fn columns_count(&self, _: &App) -> usize {
		7
	}

	fn rows_count(&self, _: &App) -> usize {
		self.order.len()
	}

	fn column(&self, col_ix: usize, _: &App) -> Column {
		let column = match col_ix {
			NAME => Column::new("name", t!("mods.col_name"))
				.width(px(300.))
				.min_width(px(120.))
				.sortable(),
			FOLDER => Column::new("folder", t!("mods.col_folder"))
				.width(px(260.))
				.sortable(),
			KIND => Column::new("kind", t!("mods.col_kind"))
				.width(px(150.))
				.sortable(),
			FILES => Column::new("files", t!("mods.col_files"))
				.width(px(80.))
				.text_right()
				.sortable(),
			SIZE => Column::new("size", t!("mods.col_size"))
				.width(px(100.))
				.text_right()
				.sortable(),
			MODIFIED => Column::new("modified", t!("mods.col_modified"))
				.width(px(110.))
				.sortable(),
			_ => Column::new("problems", t!("mods.col_problems"))
				.width(px(100.))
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
		self.apply();
		cx.notify();
	}

	fn render_td(
		&mut self,
		row_ix: usize,
		col_ix: usize,
		_: &mut Window,
		cx: &mut Context<TableState<Self>>,
	) -> impl IntoElement {
		let theme = cx.theme().clone();
		let Some(m) = self.row(row_ix) else {
			return div().into_any_element();
		};
		let muted = theme.muted_foreground;
		let right = |text: String| div().w_full().text_right().whitespace_nowrap().child(text);
		match col_ix {
			NAME => div().truncate().child(m.name.clone()).into_any_element(),
			FOLDER => div()
				.truncate()
				.mono(cx)
				.text_sm()
				.text_color(muted)
				.child(m.folder.display().to_string())
				.into_any_element(),
			KIND => div()
				.truncate()
				.text_sm()
				.child(kind_label(m.kind()))
				.into_any_element(),
			FILES => right(m.files.len().to_string()).into_any_element(),
			SIZE => right(format_size(m.size())).into_any_element(),
			MODIFIED => div()
				.text_sm()
				.text_color(muted)
				.whitespace_nowrap()
				.child(format_date(m.modified()))
				.into_any_element(),
			PROBLEMS if m.problems() > 0 => right(m.problems().to_string())
				.text_color(theme.warning)
				.font_weight(FontWeight::SEMIBOLD)
				.into_any_element(),
			_ => div().into_any_element(),
		}
	}

	fn cell_text(&self, row_ix: usize, col_ix: usize, _: &App) -> String {
		let Some(m) = self.row(row_ix) else {
			return String::new();
		};
		match col_ix {
			NAME => m.name.clone(),
			FOLDER => m.folder.display().to_string(),
			KIND => kind_label(m.kind()),
			FILES => m.files.len().to_string(),
			SIZE => format_size(m.size()),
			MODIFIED => format_date(m.modified()),
			PROBLEMS => m.problems().to_string(),
			_ => String::new(),
		}
	}
}
