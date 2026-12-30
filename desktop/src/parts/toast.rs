use gpui::prelude::*;
use gpui::{App, Context, Entity, Global, Role, Subscription, Window, deferred, div};
use gpui_kit::TestSupportExt as _;

use super::button::{button, icon_button};
use super::{DOCK_ROOM, DOCK_WIDE, docked, icon, layers, motion, rail};
use crate::look::{self, Words, u};
use crate::state::undo::{self, Notice, Notices};

const ABOVE_LAYERS: usize = 200;
const TOAST: f32 = 420.;
const NARROW_TOAST: f32 = 280.;

struct Raised(f32);

impl Global for Raised {}

pub fn raise(room: f32, cx: &mut App) {
    if raised(cx) != room {
        cx.set_global(Raised(room));
    }
}

pub fn raised(cx: &App) -> f32 {
    cx.try_global::<Raised>().map_or(0., |raised| raised.0)
}

fn width_beside(wide: f32, sheet: f32) -> f32 {
    if sheet > 0. { (wide - sheet - rail() - 40.).clamp(NARROW_TOAST, TOAST) } else { TOAST }
}

fn above_the_dock(wide: f32) -> f32 {
    if (wide - DOCK_WIDE) / 2. > TOAST + 32. { 0. } else { DOCK_ROOM - 16. }
}

pub struct Toasts {
    notices: Entity<Notices>,
    over_video: bool,
    _seen: Subscription,
}

impl Toasts {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let notices = undo::notices(cx);
        let seen = cx.observe(&notices, |_, _, cx| cx.notify());
        Self { notices, over_video: false, _seen: seen }
    }

    pub fn over_video(&mut self, over_video: bool, cx: &mut Context<Self>) {
        if self.over_video != over_video {
            self.over_video = over_video;
            cx.notify();
        }
    }

    fn one(&self, notice: &Notice, shown: f32, cx: &Context<Self>) -> impl IntoElement + use<> {
        let look = look::of(cx);
        let id = notice.id;
        let (sign, ink) = if notice.bad { ("circle-alert", look.bad) } else { ("circle-check", look.good) };
        div()
            .id(("toast", id as usize))
            .role(if notice.bad { Role::Alert } else { Role::Status })
            .aria_label(notice.words.clone())
            .occlude()
            .w_full()
            .min_h(u(56.))
            .pl(u(16.))
            .pr(u(6.))
            .py(u(6.))
            .flex()
            .items_center()
            .gap(u(12.))
            .rounded(u(12.))
            .bg(look.float)
            .border_1()
            .border_color(look.line)
            .shadow(look.floating())
            .text_color(look.text)
            .relative()
            .top(u(8. * (1. - shown)))
            .opacity(shown)
            .on_hover(move |over, _, cx| if *over { undo::hold(id, cx) } else { undo::let_go(id, cx) })
            .child(icon(sign).size(u(20.)).text_color(ink))
            .child(div().flex_1().min_w_0().line_clamp(3).text_ellipsis().label_words().child(notice.words.clone()))
            .children(
                notice.button.map(|words| button("press", words).plain().on_click(move |_, _, cx| undo::press(id, cx))),
            )
            .child(icon_button("close", "x", "Close").on_click(move |_, _, cx| undo::dismiss(id, cx)))
            .test_support()
    }
}

impl Render for Toasts {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let ids: Vec<_> = self.notices.read(cx).list().iter().map(|notice| (notice.id, notice.leaving)).collect();
        let shown: Vec<_> = ids
            .into_iter()
            .map(|(id, leaving)| motion::here(("toast-here", id as usize), !leaving, motion::QUICK, window, cx))
            .collect();
        let list = self.notices.read(cx).list().iter().zip(shown);
        let list: Vec<_> = list.map(|(notice, shown)| self.one(notice, shown, cx)).collect();
        let place = div().absolute().w(u(TOAST)).flex().flex_col().gap(u(8.));
        let place = if self.over_video {
            div()
                .absolute()
                .top(u(80.))
                .left_0()
                .right_0()
                .flex()
                .justify_center()
                .child(place.relative().children(list))
        } else {
            let wide = f32::from(window.viewport_size().width) / (f32::from(window.rem_size()) / 16.);
            let above = match (raised(cx), docked()) {
                (room, _) if room > 0. => room - 16.,
                (_, true) => above_the_dock(wide),
                (_, false) => 0.,
            };
            let across = width_beside(wide, layers::sheet_width(window, cx));
            place.w(u(across)).left(u(rail() + 24.)).bottom(u(24. + above)).children(list)
        };
        deferred(place).with_priority(ABOVE_LAYERS)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_stay_beside_an_open_side_panel() {
        assert_eq!(width_beside(1360., 0.), TOAST);
        assert_eq!(width_beside(1360., 420.), TOAST);
        assert_eq!(width_beside(860. + rail(), 420.), 400.);
        assert_eq!(width_beside(700., 480.), NARROW_TOAST);
    }
}
