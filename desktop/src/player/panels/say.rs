use gpui::prelude::*;
use gpui::{App, Context, Entity, EventEmitter, FocusHandle, Role, Window, div, px};
use gpui_kit::TestSupportExt as _;

use super::compose::{Composer, Told};
use crate::look::{self, u};
use crate::parts::button::icon_button;

const WIDEST: f32 = 820.;
const AROUND: f32 = 32.;
const INSIDE: f32 = 74.;

fn say_room(window: f32, dock: f32) -> f32 {
    let room = if window >= super::BESIDE_FROM { window - dock } else { window };
    (room - AROUND).min(WIDEST) - INSIDE
}

fn wide_say(window: &Window) -> f32 {
    say_room(super::window_width(window), super::dock_width(window))
}

pub struct Finished;

pub struct Say {
    composer: Entity<Composer>,
    before: Option<FocusHandle>,
}

impl EventEmitter<Finished> for Say {}

impl Say {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let before = window.focused(cx);
        let composer = cx.new(|cx| Composer::new("Say something…", window, cx).in_a_row(wide_say));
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
            .max_w(u(WIDEST))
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
                icon_button("say-close", "x", "Close")
                    .tip("Close (Esc)")
                    .plain()
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(Finished))),
            )
            .test_support()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::player::panels::faces::{TRAY, across, tray_across};

    #[test]
    fn the_box_keeps_eight_reactions_in_one_row_beside_the_panel() {
        assert_eq!(say_room(1707., 400.), WIDEST - INSIDE);
        assert!(say_room(1100., 400.) >= TRAY);
        assert_eq!((across(say_room(1100., 400.), 12), across(say_room(1707., 400.), 12)), (12, 12));
        assert_eq!(tray_across(say_room(400., 400.)), 4);
    }
}
