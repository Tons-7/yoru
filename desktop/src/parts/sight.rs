use std::cell::Cell;

use gpui::prelude::*;
use gpui::{
    Bounds, EntityId, Pixels, PlatformInput, ScrollDelta, ScrollEvent, Size, TouchPhase, Window, canvas, point, px,
};

use super::BAR;

const ABOVE: f32 = 32.;
const BELOW: f32 = 56.;

type Seen = (EntityId, usize, Size<Pixels>);

thread_local! {
    static SEEN: Cell<Option<Seen>> = const { Cell::new(None) };
}

fn shift(own: (f32, f32), room: (f32, f32)) -> f32 {
    let (top, bottom) = (own.0 - ABOVE, own.1 + BELOW);
    if top < room.0 {
        return room.0 - top;
    }
    (room.1 - bottom).clamp(room.0 - top, 0.)
}

fn scroll_to(own: Bounds<Pixels>, window: &Window) {
    let one = f32::from(window.rem_size()) / 16.;
    let room = window.content_mask().bounds;
    let least = px(BAR * one);
    let from = if room.top() < least && room.bottom() > least * 2. { least } else { room.top() };
    let of = |from: Pixels, until: Pixels| (f32::from(from) / one, f32::from(until) / one);
    let by = shift(of(own.top(), own.bottom()), of(from, room.bottom())) * one;
    if by.abs() < 1. || room.is_empty() {
        return;
    }
    let position = point(own.center().x, from + (room.bottom() - from) / 2.);
    window.on_next_frame(move |window, cx| {
        for (by, touch_phase) in [(by, TouchPhase::Started), (0., TouchPhase::Ended)] {
            let delta = ScrollDelta::Pixels(point(px(0.), px(by)));
            let event = ScrollEvent { position, delta, touch_phase, ..ScrollEvent::default() };
            window.dispatch_event(PlatformInput::Scroll(event), cx);
        }
    });
}

pub fn in_sight(typed: EntityId, letters: usize) -> impl IntoElement {
    canvas(
        move |own, window, _| {
            let now = (typed, letters, window.viewport_size());
            if SEEN.replace(Some(now)) != Some(now) {
                scroll_to(own, window);
            }
        },
        |_, _, _, _| {},
    )
    .absolute()
    .inset_0()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_box_under_the_keyboard_comes_up_and_a_seen_one_stays() {
        assert_eq!(shift((600., 640.), (48., 480.)), 480. - 696.);
        assert_eq!(shift((200., 240.), (48., 480.)), 0.);
        assert_eq!(shift((20., 60.), (48., 480.)), 60.);
        assert_eq!(shift((300., 340.), (48., 130.)), 48. - 268.);
    }
}
