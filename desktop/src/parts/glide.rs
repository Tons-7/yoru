use std::cell::RefCell;
use std::rc::Rc;
use std::time::Instant;

use gpui::prelude::*;
use gpui::{
    App, Axis, DispatchPhase, EntityId, HitboxBehavior, Pixels, ScrollDelta, ScrollEvent, ScrollHandle, Window, canvas,
    point, px,
};

const SPEED: f32 = 16.;
const LONGEST: f32 = 0.05;

struct Trip {
    from: f32,
    to: f32,
    at: Instant,
}

#[derive(Clone)]
pub struct Glide {
    handle: ScrollHandle,
    axis: Axis,
    trip: Rc<RefCell<Option<Trip>>>,
}

fn near(from: f32, to: f32, most: f32) -> f32 {
    if (from - to).abs() > most { to + most * (from - to).signum() } else { from }
}

impl Glide {
    pub fn new(handle: ScrollHandle, axis: Axis) -> Self {
        Self { handle, axis, trip: Rc::default() }
    }

    fn along(&self, x: Pixels, y: Pixels) -> f32 {
        f32::from(if self.axis == Axis::Vertical { y } else { x })
    }

    fn offset(&self) -> f32 {
        let offset = self.handle.offset();
        self.along(offset.x, offset.y)
    }

    fn furthest(&self) -> f32 {
        let most = self.handle.max_offset();
        -self.along(most.x, most.y)
    }

    fn place(&self, offset: f32) {
        let now = self.handle.offset();
        self.handle.set_offset(match self.axis {
            Axis::Vertical => point(now.x, px(offset)),
            Axis::Horizontal => point(px(offset), now.y),
        });
    }

    pub fn go(&self, to: f32, view: EntityId, window: &mut Window, cx: &mut App) {
        let to = to.clamp(self.furthest(), 0.);
        if cx.reduce_motion() {
            self.trip.borrow_mut().take();
            self.place(to);
            cx.notify(view);
            return;
        }
        let from = self.offset();
        let running = self.trip.borrow().is_some();
        if running {
            if let Some(trip) = self.trip.borrow_mut().as_mut() {
                trip.to = to;
            }
            return;
        }
        *self.trip.borrow_mut() = Some(Trip { from, to, at: Instant::now() });
        self.next(view, window);
    }

    pub fn seen(&self) -> f32 {
        -self.offset()
    }

    pub fn room(&self) -> f32 {
        -self.furthest()
    }

    pub fn window(&self) -> f32 {
        let size = self.handle.bounds().size;
        self.along(size.width, size.height)
    }

    pub fn far(&self, to: f32, view: EntityId, window: &mut Window, cx: &mut App) {
        let to = to.clamp(self.furthest(), 0.);
        let from = near(self.offset(), to, self.window() * 1.5);
        if from != self.offset() {
            self.trip.borrow_mut().take();
            self.place(from);
            cx.notify(view);
        }
        self.go(to, view, window, cx);
    }

    pub fn push(&self, by: f32, view: EntityId, window: &mut Window, cx: &mut App) {
        let start = self.trip.borrow().as_ref().map(|trip| trip.to).unwrap_or_else(|| self.offset());
        self.go(start + by, view, window, cx);
    }

    fn next(&self, view: EntityId, window: &Window) {
        let glide = self.clone();
        window.on_next_frame(move |window, cx| glide.step(view, window, cx));
    }

    fn step(&self, view: EntityId, window: &mut Window, cx: &mut App) {
        let mut held = self.trip.borrow_mut();
        let Some(trip) = held.as_mut() else { return };
        let taken_over = (self.offset() - trip.from).abs() > 0.51;
        if taken_over {
            *held = None;
            return;
        }
        let passed = trip.at.elapsed().as_secs_f32().min(LONGEST);
        trip.at = Instant::now();
        let left = trip.to - trip.from;
        let arrived = left.abs() < 0.5;
        trip.from = if arrived { trip.to } else { trip.from + left * (1. - (-SPEED * passed).exp()) };
        let place = trip.from;
        if arrived {
            *held = None;
        }
        drop(held);
        self.place(place);
        cx.notify(view);
        if !arrived {
            self.next(view, window);
        }
    }

    pub fn wheel(&self) -> impl IntoElement + use<> {
        let glide = self.clone();
        canvas(
            |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
            move |_, hitbox, window, _| {
                let view = window.current_view();
                window.on_mouse_event(move |event: &ScrollEvent, phase, window, cx| {
                    let ScrollDelta::Lines(lines) = event.delta else { return };
                    if phase != DispatchPhase::Bubble || !hitbox.should_handle_scroll(window) {
                        return;
                    }
                    let line = f32::from(window.line_height()).max(20.);
                    let by = glide.along(px(lines.x * line), px(lines.y * line));
                    if by == 0. {
                        return;
                    }
                    cx.stop_propagation();
                    glide.push(by, view, window, cx);
                });
            },
        )
        .absolute()
        .size_full()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_way_starts_close_to_its_end() {
        assert_eq!(near(0., -90_000., 1500.), -88_500.);
        assert_eq!(near(-90_000., 0., 1500.), -1500.);
        assert_eq!(near(-900., 0., 1500.), -900.);
    }
}
