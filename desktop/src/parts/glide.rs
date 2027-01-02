use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::prelude::*;
use gpui::{
    App, Axis, Bounds, CursorStyle, DispatchPhase, EntityId, Hitbox, HitboxBehavior, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, Pixels, Point, ScrollDelta, ScrollEvent, ScrollHandle, TouchPhase, Window, canvas,
    fill, point, px, relative, size,
};

use crate::look::{self, u};

const BAR: f32 = 20.;
const THIN: f32 = 3.;
const BUSY: f32 = 8.;
const SHORTEST: f32 = 48.;
const SPEED: f32 = 16.;
const LONGEST: f32 = 0.05;
const SIDEWAYS: f32 = 2.;
const GRIP: f32 = 6.;
const THROW: f32 = 0.25;
const FARTHEST: f32 = 1200.;
const RESTED: Duration = Duration::from_millis(80);
const PAUSE: Duration = Duration::from_millis(150);
const FADE: f32 = 0.9;
const SURE: f32 = 3.;
const TURN: f32 = 2.;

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
    grab: Rc<RefCell<Option<Grab>>>,
    swipe: Rc<RefCell<Swipe>>,
    bar: Rc<Cell<Bar>>,
}

#[derive(Clone, Copy, Default, PartialEq)]
struct Bar {
    grip: Option<f32>,
    over: bool,
}

#[derive(Default)]
struct Swipe {
    recent: (f32, f32),
    way: Option<Axis>,
    last: Option<Instant>,
}

impl Swipe {
    fn way(&mut self, by: Point<Pixels>, phase: TouchPhase, now: Instant) -> Option<Axis> {
        if matches!(phase, TouchPhase::Ended | TouchPhase::Cancelled) {
            *self = Self::default();
            return None;
        }
        if phase == TouchPhase::Started || self.last.is_none_or(|last| now.duration_since(last) > PAUSE) {
            *self = Self::default();
        }
        self.last = Some(now);
        self.recent.0 = self.recent.0 * FADE + f32::from(by.x);
        self.recent.1 = self.recent.1 * FADE + f32::from(by.y);
        let (x, y) = (self.recent.0.abs(), self.recent.1.abs());
        if x.max(y) >= SURE {
            self.way = match self.way {
                None if x > y => Some(Axis::Horizontal),
                None => Some(Axis::Vertical),
                Some(Axis::Vertical) if x > y * TURN => Some(Axis::Horizontal),
                Some(Axis::Horizontal) if y > x * TURN => Some(Axis::Vertical),
                same => same,
            };
        }
        self.way
    }
}

struct Grab {
    at: Point<Pixels>,
    from: f32,
    moving: bool,
    last: (f32, Instant),
    speed: f32,
}

impl Grab {
    fn new(at: Point<Pixels>, from: f32) -> Self {
        Self { at, from, moving: false, last: (0., Instant::now()), speed: 0. }
    }

    fn follow(&mut self, along: f32, now: Instant) {
        let (before, at) = self.last;
        let passed = now.duration_since(at).as_secs_f32();
        if passed > 0.004 {
            self.speed = self.speed * 0.4 + (along - before) / passed * 0.6;
            self.last = (along, now);
        }
    }

    fn throw(&self, now: Instant) -> f32 {
        let rested = now.duration_since(self.last.1) > RESTED;
        if rested { 0. } else { (self.speed * THROW).clamp(-FARTHEST, FARTHEST) }
    }
}

fn near(from: f32, to: f32, most: f32) -> f32 {
    if (from - to).abs() > most { to + most * (from - to).signum() } else { from }
}

impl Glide {
    pub fn new(handle: ScrollHandle, axis: Axis) -> Self {
        Self { handle, axis, trip: Rc::default(), grab: Rc::default(), swipe: Rc::default(), bar: Rc::default() }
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

    fn swiped(&self, by: Point<Pixels>, phase: TouchPhase, view: EntityId, cx: &mut App) {
        let way = self.swipe.borrow_mut().way(by, phase, Instant::now());
        if way != Some(self.axis) {
            return;
        }
        let now = self.offset();
        let to = (now + self.along(by.x, by.y)).clamp(self.furthest().min(0.), 0.);
        let sideways = self.axis == Axis::Horizontal && self.room() > 0.;
        if to == now && !sideways {
            return;
        }
        self.trip.borrow_mut().take();
        self.place(to);
        cx.stop_propagation();
        cx.notify(view);
    }

    fn dragged(&self) -> bool {
        self.grab.borrow().as_ref().is_some_and(|grab| grab.moving)
    }

    fn drag(&self, event: &MouseMoveEvent, view: EntityId, cx: &mut App) {
        let mut held = self.grab.borrow_mut();
        let Some(grab) = held.as_mut() else { return };
        let by = event.position - grab.at;
        let (along, across) = (f32::from(by.x), f32::from(by.y));
        let still = !grab.moving && along.abs().max(across.abs()) < GRIP;
        if still && event.pressed_button == Some(MouseButton::Left) {
            return;
        }
        let ours = grab.moving || along.abs() > across.abs();
        if event.pressed_button != Some(MouseButton::Left) || !ours || cx.has_active_drag() {
            *held = None;
            return cx.notify(view);
        }
        grab.moving = true;
        grab.follow(along, Instant::now());
        let place = (grab.from + along).clamp(self.furthest(), 0.);
        drop(held);
        self.trip.borrow_mut().take();
        self.place(place);
        cx.stop_propagation();
        cx.notify(view);
    }

    fn let_go(&self, view: EntityId, window: &mut Window, cx: &mut App) {
        let Some(grab) = self.grab.borrow_mut().take().filter(|grab| grab.moving) else { return };
        cx.stop_propagation();
        window.refresh();
        self.go(self.offset() + grab.throw(Instant::now()), view, window, cx);
    }

    fn hands(&self, hitbox: &Hitbox, view: EntityId, window: &mut Window) {
        if self.dragged() {
            window.set_cursor_style(CursorStyle::ClosedHand, hitbox);
        }
        let (glide, own) = (self.clone(), hitbox.clone());
        window.on_mouse_event(move |event: &MouseDownEvent, phase, window, _| {
            if phase == DispatchPhase::Capture && event.button == MouseButton::Left {
                let held = own.is_hovered(window) && glide.room() > 0.;
                *glide.grab.borrow_mut() = held.then(|| Grab::new(event.position, glide.offset()));
            }
        });
        let glide = self.clone();
        window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
            if phase == DispatchPhase::Capture {
                glide.drag(event, view, cx);
            }
        });
        let glide = self.clone();
        window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
            if phase == DispatchPhase::Capture && event.button == MouseButton::Left {
                glide.let_go(view, window, cx);
            }
        });
    }

    pub fn wheel(&self) -> impl IntoElement + use<> {
        self.wheel_of(None)
    }

    pub fn wheel_of(&self, view: Option<EntityId>) -> impl IntoElement + use<> {
        let (glide, held) = (self.clone(), self.clone());
        canvas(
            move |bounds, window, _| {
                let kind = if held.dragged() { HitboxBehavior::BlockMouse } else { HitboxBehavior::Normal };
                window.insert_hitbox(bounds, kind)
            },
            move |_, hitbox, window, _| {
                let view = view.unwrap_or_else(|| window.current_view());
                if glide.axis == Axis::Horizontal {
                    glide.hands(&hitbox, view, window);
                }
                window.on_mouse_event(move |event: &ScrollEvent, phase, window, cx| {
                    if phase != DispatchPhase::Bubble || !hitbox.should_handle_scroll(window) {
                        return;
                    }
                    let lines = match event.delta {
                        ScrollDelta::Lines(lines) => lines,
                        ScrollDelta::Pixels(by) => return glide.swiped(by, event.touch_phase, view, cx),
                        ScrollDelta::Pages(_) => return,
                    };
                    let line = f32::from(window.line_height()).max(20.);
                    let by = glide.along(px(lines.x * line * SIDEWAYS), px(lines.y * line));
                    let from = glide.trip.borrow().as_ref().map(|trip| trip.to).unwrap_or_else(|| glide.offset());
                    let to = (from + by).clamp(glide.furthest().min(0.), 0.);
                    let ends = glide.axis == Axis::Vertical && (to - from).abs() < 0.5;
                    if by == 0. || ends {
                        return;
                    }
                    cx.stop_propagation();
                    glide.push(by, view, window, cx);
                });
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full()
    }

    fn thumb(&self, track: Bounds<Pixels>, scale: f32) -> Bounds<Pixels> {
        let (from, long) = thumb(f32::from(track.size.width), self.seen(), self.room(), self.window(), scale);
        Bounds::new(point(track.left() + px(from), track.top()), size(px(long), track.size.height))
    }

    fn pulled(&self, x: Pixels, grip: f32, track: Bounds<Pixels>, scale: f32) -> f32 {
        let free = f32::from(track.size.width - self.thumb(track, scale).size.width);
        let along = f32::from(x - track.left()) - grip;
        if free <= 0. { 0. } else { -(along / free).clamp(0., 1.) * self.room() }
    }

    fn holds(&self, hitbox: &Hitbox, scale: f32, view: EntityId, window: &mut Window) {
        let (glide, own) = (self.clone(), hitbox.clone());
        window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
            if phase != DispatchPhase::Bubble || event.button != MouseButton::Left || !own.is_hovered(window) {
                return;
            }
            cx.stop_propagation();
            let (thumb, x) = (glide.thumb(own.bounds, scale), event.position.x);
            let on = x >= thumb.left() && x <= thumb.right();
            let grip = f32::from(if on { x - thumb.left() } else { thumb.size.width / 2. });
            glide.bar.set(Bar { grip: Some(grip), over: true });
            if !on {
                glide.go(glide.pulled(x, grip, own.bounds, scale), view, window, cx);
            }
            cx.notify(view);
        });
        let (glide, own) = (self.clone(), hitbox.clone());
        window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
            if phase != DispatchPhase::Capture {
                return;
            }
            let before = glide.bar.get();
            let grip = before.grip.filter(|_| event.pressed_button == Some(MouseButton::Left));
            let now = Bar { grip, over: own.is_hovered(window) };
            if now != before {
                glide.bar.set(now);
                cx.notify(view);
            }
            if let Some(grip) = grip {
                cx.stop_propagation();
                glide.trip.borrow_mut().take();
                glide.place(glide.pulled(event.position.x, grip, own.bounds, scale));
                cx.notify(view);
            }
        });
        let glide = self.clone();
        window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
            let held = glide.bar.get();
            if phase == DispatchPhase::Capture && event.button == MouseButton::Left && held.grip.is_some() {
                glide.bar.set(Bar { grip: None, ..held });
                cx.stop_propagation();
                cx.notify(view);
            }
        });
    }

    pub fn bar(&self, left: f32, right: f32) -> impl IntoElement + use<> {
        let glide = self.clone();
        let place = canvas(
            |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
            move |bounds, hitbox, window, cx| {
                if glide.room() <= 1. {
                    glide.bar.take();
                    return;
                }
                let (scale, bar) = (f32::from(window.rem_size()) / 16., glide.bar.get());
                let look = look::of(cx);
                let busy = bar.over || bar.grip.is_some();
                let high = px(if busy { BUSY } else { THIN } * scale);
                let line = |across: Bounds<Pixels>| {
                    let top = across.top() + (across.size.height - high) / 2.;
                    Bounds::new(point(across.left(), top), size(across.size.width, high))
                };
                let mark = if busy { look.muted } else { look.edge };
                window.paint_quad(fill(line(bounds), look.line).corner_radii(high / 2.));
                window.paint_quad(fill(line(glide.thumb(bounds, scale)), mark).corner_radii(high / 2.));
                glide.holds(&hitbox, scale, window.current_view(), window);
            },
        );
        place.absolute().top(relative(1.)).left(u(left)).right(u(right)).h(u(BAR))
    }
}

fn thumb(track: f32, seen: f32, room: f32, window: f32, scale: f32) -> (f32, f32) {
    let long = (track * window / (window + room).max(1.)).max(SHORTEST * scale).min(track);
    let along = if room > 0. { (seen / room).clamp(0., 1.) } else { 0. };
    ((track - long) * along, long)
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

    #[test]
    fn the_bar_shows_how_much_is_seen_and_where() {
        assert_eq!(thumb(1000., 0., 1000., 1000., 1.), (0., 500.));
        assert_eq!(thumb(1000., 1000., 1000., 1000., 1.), (500., 500.));
        assert_eq!(thumb(1000., 500., 1000., 1000., 1.), (250., 500.));
        assert_eq!(thumb(1000., 99_000., 99_000., 1000., 1.), (1000. - SHORTEST, SHORTEST));
        assert_eq!(thumb(1000., 0., 0., 1000., 1.), (0., 1000.));
    }

    #[test]
    fn a_slow_swipe_goes_where_most_of_it_goes() {
        let start = Instant::now();
        let mut swipe = Swipe::default();
        let mut step = |x: f32, y: f32, phase, at: u32| {
            swipe.way(point(px(x), px(y)), phase, start + Duration::from_millis(4) * at)
        };
        assert_eq!(step(0.2, 0.6, TouchPhase::Started, 0), None);
        let mut way = None;
        for at in 1..12 {
            way = step(1.2, 0.3, TouchPhase::Moved, at);
        }
        assert_eq!(way, Some(Axis::Horizontal));
        assert_eq!(step(0.4, 1.5, TouchPhase::Moved, 12), Some(Axis::Horizontal));
        assert_eq!(step(0., 0., TouchPhase::Ended, 13), None);
        assert_eq!(step(1., 5., TouchPhase::Started, 14), Some(Axis::Vertical));
        for at in 15..60 {
            way = step(2., 0., TouchPhase::Moved, at);
        }
        assert_eq!(way, Some(Axis::Horizontal));
    }

    #[test]
    fn a_quick_flick_goes_on_and_a_held_row_stays() {
        let start = Instant::now();
        let mut grab = Grab::new(point(px(0.), px(0.)), 0.);
        grab.last.1 = start;
        for step in 1..=10_u32 {
            grab.follow(step as f32 * -16., start + Duration::from_millis(16) * step);
        }
        let end = start + Duration::from_millis(160);
        assert!((-260. ..-200.).contains(&grab.throw(end)), "{}", grab.throw(end));
        assert_eq!(grab.throw(end + RESTED * 2), 0.);
    }
}
