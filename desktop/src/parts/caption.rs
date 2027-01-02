use std::cell::Cell;

use gpui::prelude::*;
use gpui::{
    App, Decorations, Hsla, MouseButton, MouseMoveEvent, Pixels, Point, Role, Window, WindowControlArea, div, point, px,
};

use super::{BAR, icon, on_phone};
use crate::look::{self, u};

const LIGHTS: f32 = 80.;
const LIGHTS_LEFT: f32 = 16.;
const LIGHT: f32 = 14.;

thread_local! {
    static HELD: Cell<bool> = const { Cell::new(false) };
}

pub fn lights_at(scale: f32) -> Point<Pixels> {
    point(px(LIGHTS_LEFT), px((BAR * scale - LIGHT) / 2.))
}

pub fn lights_room(window: &Window) -> Pixels {
    if cfg!(target_os = "macos") && !window.is_fullscreen() { px(LIGHTS) } else { px(0.) }
}

#[cfg(target_os = "macos")]
pub fn show_lights(there: bool, window: &Window) {
    window.set_native_titlebar_visibility(there);
}

#[cfg(target_os = "macos")]
pub fn move_lights(scale: f32, window: &Window) {
    window.set_traffic_light_position(lights_at(scale));
}

#[cfg(not(target_os = "macos"))]
pub fn show_lights(_: bool, _: &Window) {}

#[cfg(not(target_os = "macos"))]
pub fn move_lights(_: f32, _: &Window) {}

fn draws_buttons(window: &Window) -> bool {
    if cfg!(target_os = "macos") || on_phone() {
        return false;
    }
    cfg!(windows) || window.is_fullscreen() || matches!(window.window_decorations(), Decorations::Client { .. })
}

pub fn moves_window<E: InteractiveElement>(bar: E) -> E {
    let bar = bar.window_control_area(WindowControlArea::Drag);
    if cfg!(windows) {
        return bar;
    }
    bar.on_mouse_down(MouseButton::Left, |press, window, _| {
        HELD.set(press.click_count == 1);
        if press.click_count != 2 || crate::hidden() {
            return;
        }
        if cfg!(target_os = "macos") {
            window.titlebar_double_click();
        } else {
            window.zoom_window();
        }
    })
    .on_mouse_down_out(|_, _, _| HELD.set(false))
    .on_mouse_up(MouseButton::Left, |_, _, _| HELD.set(false))
    .on_mouse_move(|moved: &MouseMoveEvent, window, _| {
        if HELD.take() && moved.pressed_button == Some(MouseButton::Left) {
            window.start_window_move();
        }
    })
}

pub fn window_buttons<Leave: Fn(&mut Window, &mut App) + 'static>(
    ink: Hsla,
    over: Hsla,
    leave: Leave,
    window: &Window,
    cx: &App,
) -> impl IntoElement + use<Leave> {
    let red = look::of(cx).bad_fill;
    let full = window.is_fullscreen();
    let middle = if full || window.is_maximized() { "window-restore" } else { "window-maximize" };
    let one = move |id: &'static str, sign: &'static str, name: &'static str, area: WindowControlArea| {
        let close = matches!(area, WindowControlArea::Close);
        div()
            .id(id)
            .role(Role::Button)
            .aria_label(name)
            .occlude()
            .w(u(46.))
            .h(u(BAR))
            .flex()
            .items_center()
            .justify_center()
            .hover(move |it| it.bg(if close { red } else { over }))
            .when(!full, |it| it.window_control_area(area))
            .child(icon(sign).size(u(16.)).text_color(ink))
    };
    let all = div().flex().flex_none();
    if !draws_buttons(window) {
        return all;
    }
    all.child(
        one("minimise", "window-minimize", "Minimise", WindowControlArea::Min)
            .on_click(|_, window, _| window.minimize_window()),
    )
    .child(
        one("maximise", middle, if full { "Leave full screen" } else { "Maximise" }, WindowControlArea::Max).on_click(
            move |_, window, cx| {
                if full {
                    leave(window, cx);
                } else if !crate::hidden() {
                    window.zoom_window();
                }
            },
        ),
    )
    .child(
        one("close", "window-close", "Close", WindowControlArea::Close).on_click(|_, window, _| window.remove_window()),
    )
}
