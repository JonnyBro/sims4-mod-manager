use gpui_kit::component::v_flex;
use gpui_kit::prelude::*;
use gpui_kit::*;
use rust_i18n::t;

use crate::model::Model;
use crate::widgets::{empty_state, page_header};

pub struct ModsView {
	_subscription: Subscription,
}

impl ModsView {
	pub fn new(model: Entity<Model>, cx: &mut Context<Self>) -> Self {
		Self {
			_subscription: cx.observe(&model, |_, _, cx| cx.notify()),
		}
	}
}

impl Render for ModsView {
	fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
		v_flex()
			.size_full()
			.p_5()
			.gap_4()
			.child(page_header(
				t!("page.mods").into_owned(),
				Some(t!("mods.subtitle").into_owned()),
				cx,
			))
			.child(
				div()
					.flex_1()
					.min_h_0()
					.child(empty_state(t!("mods.empty"), cx)),
			)
	}
}
