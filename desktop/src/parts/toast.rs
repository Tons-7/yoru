use std::cell::Cell;
use std::rc::Rc;

use gpui::prelude::*;
use gpui::{App, Context, Entity, Global, Role, SharedString, Subscription, Window, canvas, deferred, div, px, size};
use gpui_kit::TestSupportExt as _;
use gpui_kit::component::live_region::LiveRegion;

use super::button::{button, icon_button};
use super::{DOCK_ROOM, DOCK_WIDE, NARROW, docked, icon, layers, motion, on_phone, rail};
use crate::look::{self, Words, u};
use crate::state::undo::{self, Notice, Notices};

const ABOVE_LAYERS: usize = 200;
const TOAST: f32 = 420.;
const NARROW_TOAST: f32 = 280.;
const BETWEEN: f32 = 8.;
const LEAST: f32 = 56.;
const SIDE: f32 = 16.;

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

    fn one(&self, notice: &Notice, shown: f32, tall: Rc<Cell<f32>>, cx: &Context<Self>) -> impl IntoElement + use<> {
        let look = look::of(cx);
        let id = notice.id;
        let (sign, ink) = if notice.bad { ("circle-alert", look.bad) } else { ("circle-check", look.good) };
        div()
            .id(("toast", id as usize))
            .role(if notice.bad { Role::Alert } else { Role::Status })
            .aria_label(notice.words.clone())
            .occlude()
            .w_full()
            .min_h(u(LEAST))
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
            .map(|all| match tall.get() {
                0. if shown < 1. => all.absolute().left_0().bottom_0(),
                known => all.relative().mb(u(-(known.max(LEAST) + BETWEEN) * (1. - shown))),
            })
            .opacity(shown)
            .child(
                canvas(
                    move |bounds, window, _| {
                        tall.set((f32::from(bounds.size.height) + 2.) * 16. / f32::from(window.rem_size()));
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .inset_0(),
            )
            .when(!on_phone(), |all| {
                all.on_hover(move |over, _, cx| if *over { undo::hold(id, cx) } else { undo::let_go(id, cx) })
            })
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
            .map(|(id, leaving)| {
                let tall = window.use_keyed_state(("toast-tall", id as usize), cx, |_, _| Rc::new(Cell::new(0.)));
                let tall = tall.read(cx).clone();
                (motion::here(("toast-here", id as usize), !leaving, motion::QUICK, window, cx), tall)
            })
            .collect();
        let list = self.notices.read(cx).list().iter().zip(shown);
        let list: Vec<_> = list.map(|(notice, (shown, tall))| self.one(notice, shown, tall, cx)).collect();
        let view = window.viewport_size();
        let wide = f32::from(view.width) / (f32::from(window.rem_size()) / 16.);
        let slim = TOAST.min(wide - 2. * SIDE);
        let place = div().absolute().w(u(slim)).flex().flex_col().gap(u(BETWEEN));
        let upright = on_phone() && view.height > view.width;
        let place = if self.over_video && upright {
            place.left(u((wide - slim) / 2.)).bottom(u(SIDE)).children(list)
        } else if self.over_video {
            div()
                .absolute()
                .top(u(80.))
                .left_0()
                .right_0()
                .flex()
                .justify_center()
                .child(place.relative().children(list))
        } else {
            let above = match (raised(cx), docked()) {
                (room, _) if room > 0. => room - 16.,
                (_, true) => above_the_dock(wide),
                (_, false) => 0.,
            };
            let left = if wide < NARROW { SIDE } else { rail() + 24. };
            let across = width_beside(wide, layers::sheet_width(window, cx)).min(wide - left - SIDE);
            let to = size(px(across), px(24. + above));
            let now = if list.is_empty() { to } else { motion::sized(&"toasts-place".into(), to, window, cx) };
            let (across, above) = (f32::from(now.width), f32::from(now.height));
            place.w(u(across)).left(u(left)).bottom(u(above)).children(list)
        };
        let newest = self.notices.read(cx).list().iter().rev().find(|notice| !notice.leaving);
        let bad = newest.is_some_and(|notice| notice.bad);
        let words = newest.map(|notice| match notice.button {
            Some(button) => SharedString::from(format!("{}. {button}", notice.words)),
            None => notice.words.clone(),
        });
        let said = LiveRegion::new("toast-said", words.unwrap_or_default());
        let said = if bad { said.assertive() } else { said };
        let place = place.child(said.absolute().size_0().overflow_hidden());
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
