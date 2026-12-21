use gpui_kit::*;
use rust_i18n::t;
use s4mm_core::library::Action as LibraryAction;
use s4mm_core::profiles::Action;

use super::Shell;
use crate::widgets;

impl Shell {
	pub(super) fn new_profile(&mut self, window: &mut Window, cx: &mut Context<Self>) {
		let model = self.model.clone();
		widgets::ask_text(
			&self.profile_name,
			t!("profile.new_title").into_owned(),
			String::new(),
			t!("profile.create").into_owned(),
			move |name, cx| model.update(cx, |m, _| m.profile(Action::Create(name))),
			window,
			cx,
		);
	}

	pub(super) fn rename_profile(
		&mut self,
		from: String,
		window: &mut Window,
		cx: &mut Context<Self>,
	) {
		if from.is_empty() {
			return;
		}
		let model = self.model.clone();
		widgets::ask_text(
			&self.profile_name,
			t!("profile.rename_title").into_owned(),
			from.clone(),
			t!("profile.save").into_owned(),
			move |to, cx| {
				let from = from.clone();
				model.update(cx, |m, _| m.profile(Action::Rename { from, to }));
			},
			window,
			cx,
		);
	}

	pub(super) fn delete_profile(
		&mut self,
		name: String,
		window: &mut Window,
		cx: &mut Context<Self>,
	) {
		let model = self.model.clone();
		widgets::confirm(
			t!("profile.delete_title").into_owned(),
			t!("profile.delete_text", name = name).into_owned(),
			t!("profile.delete").into_owned(),
			true,
			move |cx| {
				let name = name.clone();
				model.update(cx, |m, _| m.profile(Action::Delete(name)));
			},
			window,
			cx,
		);
	}

	pub(super) fn ask_link(&mut self, window: &mut Window, cx: &mut Context<Self>) {
		let model = self.model.clone();
		widgets::ask_text(
			&self.link_input,
			t!("mods.link_title").into_owned(),
			String::new(),
			t!("mods.link_install").into_owned(),
			move |text, cx| {
				if !text.is_empty() {
					model.update(cx, |m, _| m.install_link(text, None));
				}
			},
			window,
			cx,
		);
	}

	pub(super) fn confirm_import(&mut self, window: &mut Window, cx: &mut Context<Self>) {
		let model = self.model.clone();
		let root = model
			.read(cx)
			.game
			.as_ref()
			.map(|g| {
				s4mm_core::library::default_root(&g.user_dir)
					.display()
					.to_string()
			})
			.unwrap_or_default();
		widgets::confirm(
			t!("lib.import_title").into_owned(),
			t!("lib.import_text", root = root).into_owned(),
			t!("lib.import").into_owned(),
			false,
			move |cx| model.update(cx, |m, _| m.library_action(LibraryAction::Import)),
			window,
			cx,
		);
	}
}
