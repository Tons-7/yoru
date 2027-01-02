use std::time::Duration;

use gpui::prelude::*;
use gpui::{Animation, AnimationExt as _, AnyElement, Context, Role, SharedString, WeakEntity, Window, deferred, div};
use gpui_kit::TestSupportExt as _;

use super::Frame;
use crate::look::{self, Class, u};
use crate::parts::button::icon_button;
use crate::parts::glide::Glide;
use crate::parts::{DOCK, DOCK_ROOM, DOCK_UNDER, DOCK_WIDE, EDGE, Space, TARGET, below, docked, on_phone, toast};
use crate::player::device;

const CORNER: f32 = 16.;
const FAR: f32 = 4.;
const PAIR: f32 = 2. * TARGET + 3.;
const ONE_MORE: f32 = 74.;
const COMES: Duration = Duration::from_millis(180);

#[derive(Clone, Copy, Debug, PartialEq)]
struct Roll {
    seen: f32,
    room: f32,
    window: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Place {
    top: bool,
    bottom: bool,
}

fn place(rolls: &[Roll]) -> Option<Place> {
    let long = |roll: &&Roll| roll.window > 0. && roll.room > roll.window * 0.5;
    let down = |roll: &Roll| roll.seen > roll.window.min(roll.room / 2.);
    if !rolls.iter().filter(long).any(down) {
        return None;
    }
    Some(Place {
        top: rolls.iter().all(|roll| roll.seen < EDGE),
        bottom: rolls.iter().all(|roll| roll.seen > roll.room - EDGE),
    })
}

fn far(rolls: &[Roll]) -> bool {
    rolls.iter().any(|roll| roll.window > 0. && roll.seen > roll.window * FAR)
}

fn fits_beside(page: f32, room: bool) -> bool {
    let bar = if room { DOCK_WIDE } else { DOCK_WIDE - ONE_MORE };
    (page - bar) / 2. >= CORNER + PAIR + CORNER
}

fn measured(glide: &Glide) -> Roll {
    Roll { seen: glide.seen(), room: glide.room(), window: glide.window() }
}

pub struct Ends {
    frame: WeakEntity<Frame>,
}

impl Ends {
    pub fn new(frame: WeakEntity<Frame>) -> Self {
        Self { frame }
    }
}

impl Render for Ends {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let shown = toast::raised(cx) == 0.;
        let ends = shown.then(|| self.frame.update(cx, |frame, cx| frame.ends(window, cx)).ok().flatten());
        div().absolute().inset_0().children(ends.flatten())
    }
}

impl Frame {
    fn ends(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.slide.is_some() {
            return None;
        }
        let rolls: Vec<Roll> = self.page()?.rolls(cx).iter().map(measured).collect();
        let place = place(&rolls).filter(|_| !on_phone() || far(&rolls))?;
        let look = look::of(cx).clone();
        let space = Space::of(window);
        let small = space.class == Class::S;
        let bar = if docked() { DOCK_ROOM } else { 0. };
        let player = below(cx) > bar && !device::of(cx).corner().left();
        let flat = docked() && !on_phone() && !player && fits_beside(space.page, self.session.read(cx).inside());
        let above = if flat {
            DOCK_UNDER + (DOCK - TARGET) / 2. - 1.
        } else if player || small {
            below(cx) + 8.
        } else {
            CORNER
        };
        let button = |id, sign, name, bottom: bool, there: bool, cx: &mut Context<Self>| {
            icon_button(id, sign, name).off(there.then(SharedString::default)).on_click(cx.listener(
                move |frame, _, window, cx| {
                    if let Some(page) = frame.page() {
                        page.to_end(bottom, window, cx);
                    }
                },
            ))
        };
        let buttons = div()
            .id("ends")
            .role(Role::Group)
            .aria_label("Scroll")
            .absolute()
            .right(u(CORNER))
            .bottom(u(above))
            .on_any_mouse_down(|_, window, _| window.prevent_default())
            .block_mouse_except_scroll()
            .flex()
            .when(!flat, |all| all.flex_col())
            .items_center()
            .rounded_full()
            .bg(if look.plain { look.page } else { look.float.opacity(0.97) })
            .border_1()
            .border_color(look.line)
            .shadow(look.floating())
            .child(button("to-top", "chevron-up", "Scroll to top", false, place.top, cx))
            .when(!on_phone(), |all| {
                let line = match flat {
                    true => div().w(gpui::px(1.)).h(u(20.)),
                    false => div().w(u(20.)).h(gpui::px(1.)),
                };
                all.child(line.bg(look.line)).child(button(
                    "to-bottom",
                    "chevron-down",
                    "Scroll to bottom",
                    true,
                    place.bottom,
                    cx,
                ))
            })
            .test_support();
        let still = cx.reduce_motion();
        let buttons = if still {
            buttons.into_any_element()
        } else {
            let place = div().absolute().inset_0().child(buttons);
            place
                .with_animation("ends-come", Animation::new(COMES), |place, part| place.opacity(part))
                .into_any_element()
        };
        Some(deferred(div().absolute().inset_0().child(buttons)).into_any_element())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn roll(seen: f32, room: f32) -> Roll {
        Roll { seen, room, window: 1000. }
    }

    #[test]
    fn they_come_after_a_screen_on_long_pages_only() {
        assert_eq!(place(&[roll(300., 400.)]), None);
        assert_eq!(place(&[roll(900., 9000.)]), None);
        assert_eq!(place(&[roll(1100., 9000.)]), Some(Place { top: false, bottom: false }));
        assert_eq!(place(&[roll(8990., 9000.)]), Some(Place { top: false, bottom: true }));
        assert_eq!(place(&[roll(400., 600.)]), Some(Place { top: false, bottom: false }));
        assert_eq!(place(&[]), None);
        assert!(!far(&[roll(3900., 9000.)]) && far(&[roll(4100., 9000.)]));
    }

    #[test]
    fn they_lie_beside_the_bottom_bar_where_there_is_room() {
        assert!(fits_beside(900., false) && fits_beside(760., false) && fits_beside(900., true));
        assert!(!fits_beside(700., false) && !fits_beside(760., true));
    }

    #[test]
    fn two_columns_are_at_the_bottom_only_together() {
        let both = [roll(9000., 9000.), roll(0., 3000.)];
        assert_eq!(place(&both), Some(Place { top: false, bottom: false }));
        assert_eq!(place(&[roll(9000., 9000.), roll(0., 0.)]), Some(Place { top: false, bottom: true }));
    }
}
