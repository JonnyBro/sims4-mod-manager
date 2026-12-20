//! Menus of a mod, of several picked mods and of a separator.

use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::component::Icon;
use gpui_kit::component::menu::{PopupMenu, PopupMenuItem};
use gpui_kit::*;
use rust_i18n::t;
use s4mm_core::installed::Source;
use s4mm_core::library::{Action, ModInfo};

use super::LibraryPanel;
use crate::widgets;

pub(super) fn separator_menu(
	menu: PopupMenu,
	view: &WeakEntity<LibraryPanel>,
	info: &ModInfo,
	ix: usize,
	count: usize,
) -> PopupMenu {
	let (rename, add, on, off, remove, sort) = (
		view.clone(),
		view.clone(),
		view.clone(),
		view.clone(),
		view.clone(),
		view.clone(),
	);
	let sort_id = info.id.clone();
	let (a, id_on, id_off, id_remove) = (
		info.clone(),
		info.id.clone(),
		info.id.clone(),
		info.id.clone(),
	);
	let step = |label: String, slot: Option<usize>| {
		let (view, id) = (view.clone(), info.id.clone());
		PopupMenuItem::new(label)
			.disabled(slot.is_none())
			.on_click(move |_, _, cx| {
				let (id, index) = (id.clone(), slot.unwrap_or_default());
				let _ = view.update(cx, |this, cx| this.act(Action::MoveTo { id, index }, cx));
			})
	};
	menu.item(
		PopupMenuItem::new(t!("lib.group_enable"))
			.icon(Icon::new(IconName::Eye))
			.on_click(move |_, _, cx| {
				let id = id_on.clone();
				let _ = on.update(cx, |this, cx| {
					this.act(Action::SetGroupEnabled { id, enabled: true }, cx);
				});
			}),
	)
	.item(
		PopupMenuItem::new(t!("lib.group_disable"))
			.icon(Icon::new(IconName::EyeOff))
			.on_click(move |_, _, cx| {
				let id = id_off.clone();
				let _ = off.update(cx, |this, cx| {
					this.act(Action::SetGroupEnabled { id, enabled: false }, cx);
				});
			}),
	)
	.item(
		PopupMenuItem::new(t!("lib.sort_group")).on_click(move |_, window, cx| {
			let id = Some(sort_id.clone());
			let _ = sort.update(cx, |this, cx| this.confirm_sort(id, window, cx));
		}),
	)
	.separator()
	.item(step(t!("lib.move_up").into_owned(), ix.checked_sub(1)))
	.item(step(
		t!("lib.move_down").into_owned(),
		(ix + 1 < count).then_some(ix + 1),
	))
	.separator()
	.item(
		PopupMenuItem::new(t!("lib.menu_rename")).on_click(move |_, window, cx| {
			let _ = rename.update(cx, |this, cx| this.rename(&a, window, cx));
		}),
	)
	.item(
		PopupMenuItem::new(t!("lib.separator_above")).on_click(move |_, window, cx| {
			let _ = add.update(cx, |this, cx| this.add_separator(Some(ix), window, cx));
		}),
	)
	.separator()
	.item(
		PopupMenuItem::new(t!("lib.separator_remove"))
			.icon(Icon::new(IconName::Trash))
			.on_click(move |_, _, cx| {
				let id = id_remove.clone();
				let _ = remove.update(cx, |this, cx| this.act(Action::Remove { id }, cx));
			}),
	)
}

/// "No group" and every separator, moving the picked mods there.
pub(super) fn group_items(
	mut menu: PopupMenu,
	view: &WeakEntity<LibraryPanel>,
	groups: &Rc<Vec<(String, String)>>,
) -> PopupMenu {
	let options = std::iter::once((None, t!("lib.no_group").into_owned())).chain(
		groups
			.iter()
			.map(|(id, name)| (Some(id.clone()), name.clone())),
	);
	for (group, name) in options {
		let view = view.clone();
		menu = menu.item(PopupMenuItem::new(name).on_click(move |_, _, cx| {
			let group = group.clone();
			let _ = view.update(cx, |this, cx| this.picked_to_group(group, cx));
		}));
	}
	menu
}

/// The right-click menu of a row while several mods are picked.
pub(super) fn bulk_menu(
	menu: PopupMenu,
	view: &WeakEntity<LibraryPanel>,
	groups: &Rc<Vec<(String, String)>>,
	window: &mut Window,
	cx: &mut Context<PopupMenu>,
) -> PopupMenu {
	let (on, off, remove, mover) = (view.clone(), view.clone(), view.clone(), view.clone());
	let groups = groups.clone();
	menu.item(
		PopupMenuItem::new(t!("lib.bulk_enable"))
			.icon(Icon::new(IconName::Eye))
			.on_click(move |_, _, cx| {
				let _ = on.update(cx, |this, cx| this.set_picked_enabled(Some(true), cx));
			}),
	)
	.item(
		PopupMenuItem::new(t!("lib.bulk_disable"))
			.icon(Icon::new(IconName::EyeOff))
			.on_click(move |_, _, cx| {
				let _ = off.update(cx, |this, cx| this.set_picked_enabled(Some(false), cx));
			}),
	)
	.submenu(t!("lib.move_to_group"), window, cx, move |sub, _, _| {
		group_items(sub, &mover, &groups)
	})
	.separator()
	.item(
		PopupMenuItem::new(t!("lib.bulk_remove"))
			.icon(Icon::new(IconName::Trash))
			.on_click(move |_, window, cx| {
				let _ = remove.update(cx, |this, cx| this.confirm_remove_picked(window, cx));
			}),
	)
}

/// What the mod menu acts on.
pub(super) struct MenuTarget<'a> {
	pub view: &'a WeakEntity<LibraryPanel>,
	pub info: &'a ModInfo,
	pub folder: &'a std::path::Path,
	/// Separators as `(id, name)`, for "Move to group".
	pub groups: &'a Rc<Vec<(String, String)>>,
	pub ix: usize,
}

/// The same menu for the row's button and a right click on the row.
pub(super) fn mod_menu(
	menu: PopupMenu,
	target: &MenuTarget,
	window: &mut Window,
	cx: &mut Context<PopupMenu>,
) -> PopupMenu {
	let (view, info, folder, ix) = (target.view, target.info, target.folder, target.ix);
	let groups = target.groups.clone();
	let (mover, adder) = (view.clone(), view.clone());
	let move_id = info.id.clone();
	let menu = menu
		.submenu(t!("lib.move_to_group"), window, cx, move |mut sub, _, _| {
			let options = std::iter::once((None, t!("lib.no_group").into_owned())).chain(
				groups
					.iter()
					.map(|(id, name)| (Some(id.clone()), name.clone())),
			);
			for (group, name) in options {
				let (mover, id) = (mover.clone(), move_id.clone());
				sub = sub.item(PopupMenuItem::new(name).on_click(move |_, _, cx| {
					let (id, group) = (id.clone(), group.clone());
					let _ = mover.update(cx, |this, cx| {
						this.act(Action::MoveToGroup { id, group }, cx)
					});
				}));
			}
			sub
		})
		.item(
			PopupMenuItem::new(t!("lib.separator_above")).on_click(move |_, window, cx| {
				let _ = adder.update(cx, |this, cx| this.add_separator(Some(ix), window, cx));
			}),
		)
		.separator();
	let (rename, find, link, remove) = (view.clone(), view.clone(), view.clone(), view.clone());
	let (a, b, c) = (info.clone(), info.clone(), info.clone());
	let id = info.id.clone();
	let folder = folder.to_path_buf();
	let menu = match &info.source {
		Some(Source::Link { url, pick }) => {
			let (update, other, open) = (view.clone(), view.clone(), url.clone());
			let (url, again, pick) = (url.clone(), url.clone(), pick.clone());
			let menu = menu.item(
				PopupMenuItem::new(t!("lib.menu_update_link"))
					.icon(Icon::new(IconName::Download))
					.on_click(move |_, _, cx| {
						let (url, pick) = (url.clone(), pick.clone());
						let _ = update.update(cx, |this, cx| {
							this.model.update(cx, |m, _| m.install_link(url, pick));
						});
					}),
			);
			// Only pages with several files remember a pick.
			let menu = if info_has_pick(info) {
				menu.item(PopupMenuItem::new(t!("lib.menu_other_file")).on_click(
					move |_, _, cx| {
						let url = again.clone();
						let _ = other.update(cx, |this, cx| {
							this.model.update(cx, |m, _| m.install_link(url, None));
						});
					},
				))
			} else {
				menu
			};
			menu.item(
				PopupMenuItem::new(t!("lib.menu_open_link")).on_click(move |_, _, cx| {
					cx.open_url(&open);
				}),
			)
			.separator()
		}
		_ => menu,
	};
	menu.item(
		PopupMenuItem::new(t!("lib.menu_open"))
			.icon(Icon::new(IconName::FolderOpen))
			.on_click(move |_, _, _| {
				widgets::open_with_desktop(&folder);
			}),
	)
	.item(
		PopupMenuItem::new(t!("lib.menu_rename")).on_click(move |_, window, cx| {
			let _ = rename.update(cx, |this, cx| this.rename(&a, window, cx));
		}),
	)
	.item(
		PopupMenuItem::new(t!("lib.menu_identify")).on_click(move |_, _, cx| {
			let id = id.clone();
			let _ = find.update(cx, |this, cx| this.identify(Some(vec![id]), cx));
		}),
	)
	.item(
		PopupMenuItem::new(t!("lib.menu_link")).on_click(move |_, window, cx| {
			let _ = link.update(cx, |this, cx| this.link(&b, window, cx));
		}),
	)
	.separator()
	.item(
		PopupMenuItem::new(t!("lib.menu_remove"))
			.icon(Icon::new(IconName::Trash))
			.on_click(move |_, window, cx| {
				let _ = remove.update(cx, |this, cx| this.confirm_remove(&c, window, cx));
			}),
	)
}

fn info_has_pick(info: &ModInfo) -> bool {
	matches!(&info.source, Some(Source::Link { pick: Some(_), .. }))
}
