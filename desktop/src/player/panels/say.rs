use gpui::prelude::*;
use gpui::{App, Context, Entity, EventEmitter, FocusHandle, Role, Window, div, px};
use gpui_kit::TestSupportExt as _;

use super::compose::{Composer, Told};
use crate::look::{self, u};
use crate::parts::button::icon_button;

pub struct Finished;

pub struct Say {
    composer: Entity<Composer>,
    before: Option<FocusHandle>,
}

impl EventEmitter<Finished> for Say {}

impl Say {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let before = window.focused(cx);
        let composer = cx.new(|cx| Composer::new("Say something…", window, cx));
        cx.subscribe(&composer, |_, _, told: &Told, cx| {
            if !matches!(told, Told::Reacted { more: true }) {
                cx.emit(Finished);
            }
        })
        .detach();
        composer.update(cx, |composer, cx| composer.focus(window, cx));
        Self { composer, before }
    }

    pub fn leave(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(before) = self.before.take() {
            before.focus(window, cx);
        }
    }

    pub fn typing(&self, window: &Window, cx: &App) -> bool {
        self.composer.read(cx).typing(window, cx)
    }
}

impl Render for Say {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = look::of(cx);
        div()
            .id("say")
            .role(Role::Dialog)
            .aria_label("Say something to the room")
            .occlude()
            .on_any_mouse_down(|_, _, cx| cx.stop_propagation())
            .on_click(|_, _, cx| cx.stop_propagation())
            .w_full()
            .max_w(u(736.))
            .p(u(12.))
            .flex()
            .items_end()
            .gap(u(4.))
            .rounded(u(12.))
            .bg(look.float)
            .border(px(1.))
            .border_color(look.line)
            .shadow(look.floating())
            .text_color(look.text)
            .child(div().flex_1().min_w_0().child(self.composer.clone()))
            .child(
                icon_button("say-close", "x", "Close").plain().on_click(cx.listener(|_, _, _, cx| cx.emit(Finished))),
            )
            .test_support()
    }
}
