//! What needs the user's attention, over the mod list.

use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::{Disableable, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use jonny_rust_ui::badge::Tone;
use rust_i18n::t;
use s4mm_core::maintenance::Action as GameAction;
use s4mm_core::mods::ResourceCfg;

use crate::model::{Model, Mods};
use crate::widgets::notice_row;

pub fn banners(model: &Entity<Model>, cx: &App) -> Option<Div> {
	let list: Vec<Div> = mods_off(model, cx)
		.into_iter()
		.chain(resource_cfg(model, cx))
		.collect();
	(!list.is_empty()).then(|| {
		v_flex()
			.flex_shrink_0()
			.gap_2()
			.px_5()
			.pt_4()
			.children(list)
	})
}

/// The game's own switch for custom content, which it turns off after updates.
fn mods_off(model: &Entity<Model>, cx: &App) -> Option<Div> {
	let state = model.read(cx).game_state.clone()?;
	let options = &state.options;
	let text = if options.mods_enabled == Some(false) {
		t!("mods.game_mods_off")
	} else if options.scripts_enabled == Some(false) {
		t!("mods.game_scripts_off")
	} else {
		return None;
	};
	let model = model.clone();
	let button = Button::new("game-mods-on")
		.label(t!("mods.game_mods_on"))
		.primary()
		.disabled(state.running)
		.on_click(move |_, _, cx| {
			model.update(cx, |m, _| m.game_action(GameAction::SetMods(true)));
		});
	Some(notice_row(Tone::Danger, text.into_owned(), button, cx))
}

fn resource_cfg(model: &Entity<Model>, cx: &App) -> Option<Div> {
	let Mods::Ready(list) = &model.read(cx).mods else {
		return None;
	};
	let text = match list.resource_cfg {
		ResourceCfg::Default => return None,
		ResourceCfg::Missing => t!("mods.cfg_missing"),
		ResourceCfg::Changed => t!("mods.cfg_changed"),
	};
	let model = model.clone();
	let button = Button::new("restore-cfg")
		.label(t!("mods.cfg_restore"))
		.outline()
		.on_click(move |_, _, cx| model.update(cx, |m, _| m.restore_resource_cfg()));
	Some(notice_row(Tone::Warning, text.into_owned(), button, cx))
}
