use gpui::prelude::*;
use gpui::{Context, Div, Window, deferred, div, linear_color_stop, linear_gradient};
use gpui_kit::TestSupportExt as _;

use super::Frame;
use super::rail::{lit, round};
use crate::look::{self, u};
use crate::parts::motion::Spot;
use crate::parts::touch::Stopper;
use crate::parts::{DOCK, DOCK_ROOM, DOCK_UNDER, Space, keyboard_open, on_phone, toast};
use crate::state::places::Section;

const FADE: f32 = 36.;
const BESIDE: f32 = 12.;
const PHONE_WIDE: f32 = 480.;
const SIDE: f32 = 6.;
const BETWEEN: f32 = 2.;

pub struct Dock {
    frame: gpui::WeakEntity<Frame>,
    stopper: Stopper,
}

impl Dock {
    pub fn new(frame: gpui::WeakEntity<Frame>) -> Self {
        Self { frame, stopper: Stopper::default() }
    }
}

impl Render for Dock {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if toast::raised(cx) > 0. || keyboard_open() {
            return div();
        }
        let page = Space::of(window).page;
        self.frame.update(cx, |frame, cx| frame.dock(page, &self.stopper, cx)).unwrap_or_else(|_| div())
    }
}

impl Frame {
    fn dock(&self, wide: f32, stopper: &Stopper, cx: &mut Context<Self>) -> Div {
        let phone = on_phone();
        let spot = Spot::default();
        let look = look::of(cx).clone();
        let (page, plain) = (look.page, look.plain);
        let fade = linear_gradient(0., linear_color_stop(page, 0.2), linear_color_stop(page.opacity(0.), 1.));
        let bar_wide = (wide - 2. * BESIDE).min(PHONE_WIDE);
        let items = Section::ALL.len() - 1 + usize::from(self.session.read(cx).inside());
        let tab = (bar_wide - 2. * (SIDE + 1.) - BETWEEN * (items - 1) as f32) / items as f32;
        self.tab_wide.set(if phone { tab } else { f32::INFINITY });
        let main: Vec<_> = Section::ALL
            .into_iter()
            .filter(|section| *section != Section::Settings)
            .map(|section| self.rail_item(section, false, &spot, cx))
            .collect();
        let bar = div()
            .id("dock")
            .track_focus(&self.rail_focus)
            .on_any_mouse_down(|_, window, _| window.prevent_default())
            .block_mouse_except_scroll()
            .map(|bar| stopper.taps_count(bar))
            .h(u(DOCK))
            .px(u(SIDE))
            .flex()
            .flex_none()
            .items_center()
            .gap(u(BETWEEN))
            .rounded(u(20.))
            .bg(if plain { page } else { look.float.opacity(0.97) })
            .border_1()
            .border_color(look.line)
            .shadow(look.floating())
            .relative()
            .child(spot.mark(lit(&look), round()))
            .children(main)
            .children(self.room_item(false, cx))
            .map(|bar| {
                if phone {
                    return bar.w(u(bar_wide));
                }
                bar.child(div().w(gpui::px(1.)).h(u(28.)).mx(u(4.)).bg(look.line)).child(self.rail_item(
                    Section::Settings,
                    false,
                    &spot,
                    cx,
                ))
            })
            .test_support();
        let row = div().absolute().left_0().right_0().bottom(u(DOCK_UNDER)).flex().justify_center().child(bar);
        div()
            .absolute()
            .left_0()
            .right_0()
            .bottom_0()
            .h(u(DOCK_ROOM + FADE))
            .when(!plain, |all| all.child(div().absolute().inset_0().bg(fade)))
            .child(deferred(row))
    }
}
