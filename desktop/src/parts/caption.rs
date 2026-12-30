use gpui::prelude::*;
use gpui::{App, Hsla, Role, Window, WindowControlArea, div};

use super::{BAR, icon};
use crate::look::{self, u};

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
    div()
        .flex()
        .flex_none()
        .child(
            one("minimise", "window-minimize", "Minimise", WindowControlArea::Min)
                .on_click(|_, window, _| window.minimize_window()),
        )
        .child(
            one("maximise", middle, if full { "Leave full screen" } else { "Maximise" }, WindowControlArea::Max)
                .on_click(move |_, window, cx| {
                    if full {
                        leave(window, cx);
                    } else if !crate::hidden() {
                        window.zoom_window();
                    }
                }),
        )
        .child(
            one("close", "window-close", "Close", WindowControlArea::Close)
                .on_click(|_, window, _| window.remove_window()),
        )
}
