use gpui::prelude::*;
use gpui::{
    AnyElement, App, Context, DispatchPhase, Entity, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels,
    Point, Window, div,
};

use super::sift::Line;
use super::{ACROSS, DOWN, Library, RIM, ROW};
use crate::actions::Picked;
use crate::look::{self, u};
use crate::parts::layers;

const SLACK: f32 = 6.;
const EDGE: f32 = 56.;
const FASTEST: f32 = 18.;
const HEAD_WIDE: f32 = 280.;
const SIDE: f32 = 20.;

#[derive(Clone)]
pub struct Pull {
    from: (f32, f32),
    pointer: Point<Pixels>,
    pub moving: bool,
    base: Picked<i64>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shape {
    pub lane: f32,
    pub tall: f32,
}

fn creep(pointer: f32, top: f32, bottom: f32) -> f32 {
    let into = |depth: f32| (depth / EDGE).clamp(0., 1.) * FASTEST;
    if pointer < top + EDGE { -into(top + EDGE - pointer) } else { into(pointer - (bottom - EDGE)) }
}

pub fn boxed(lines: &[(f32, Line)], one: (f32, f32), other: (f32, f32), shape: Shape) -> Vec<usize> {
    let (left, right) = (one.0.min(other.0), one.0.max(other.0));
    let (top, bottom) = (one.1.min(other.1), one.1.max(other.1));
    let mut inside = Vec::new();
    for (y, line) in lines {
        if *y > bottom || y + shape.tall < top {
            continue;
        }
        match line {
            Line::Covers { from, to } => {
                let there = |lane: usize| {
                    let x = lane as f32 * (shape.lane + ACROSS);
                    x <= right && x + shape.lane >= left
                };
                inside.extend((0..to - from).filter(|lane| there(*lane)).map(|lane| from + lane));
            }
            Line::Row(at) => inside.push(*at),
            Line::Head { .. } | Line::End => {}
        }
    }
    inside
}

impl Library {
    fn inner(&self, at: Point<Pixels>) -> (f32, f32) {
        let unit = self.unit();
        let x = (f32::from(at.x) - self.roll.left()) / unit - RIM;
        let y = (f32::from(at.y) - self.roll.over()) / unit + self.roll.scrolled();
        (x, y)
    }

    fn unit(&self) -> f32 {
        self.space.map_or(1., |(_, rem)| rem / 16.)
    }

    fn shape(&self) -> Shape {
        if self.grid {
            Shape { lane: self.wide, tall: crate::parts::card::cover_height(self.wide) }
        } else {
            Shape { lane: self.room(), tall: ROW - 2. }
        }
    }

    fn touched(&self, one: (f32, f32), other: (f32, f32)) -> Vec<usize> {
        let (top, bottom) = (one.1.min(other.1) - self.wide * 2. - DOWN, one.1.max(other.1));
        let (Some(first), Some(last)) = (self.roll.at(top.max(0.)), self.roll.at(bottom.max(0.))) else {
            return Vec::new();
        };
        let lines: Vec<_> = (first..=last).map(|at| (self.roll.top(at) + self.lead(at), self.roll.lines[at])).collect();
        boxed(&lines, one, other, self.shape())
    }

    pub(super) fn pressed(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let at = self.inner(event.position);
        let room = self.room();
        let own = f32::from(event.position.y) - self.roll.over();
        let edge = room + self.space.map_or(SIDE, |(space, _)| space.class.side());
        let inside = own >= 0. && own <= self.roll.room() * self.unit() && !(edge - SIDE..edge).contains(&at.0);
        if !inside || self.roll.lines.is_empty() || layers::any(window, cx) {
            return;
        }
        let head = self.roll.at(at.1).is_some_and(|line| matches!(self.roll.lines[line], Line::Head { .. }));
        let stuck = self.sectioned() && own < super::HEADING * self.unit() && at.0 < HEAD_WIDE;
        if (head && at.0 < HEAD_WIDE && at.0 > 0.) || stuck || !self.touched(at, at).is_empty() {
            return;
        }
        self.pull = Some(Pull { from: at, pointer: event.position, moving: false, base: self.picked.clone() });
    }

    fn pulled(&mut self, pointer: Point<Pixels>, cx: &mut Context<Self>) {
        let to = self.inner(pointer);
        let Some(pull) = &mut self.pull else { return };
        pull.pointer = pointer;
        let far = (to.0 - pull.from.0).abs().max((to.1 - pull.from.1).abs());
        if !pull.moving && far < SLACK {
            return;
        }
        pull.moving = true;
        let (from, mut picked) = (pull.from, pull.base.clone());
        let ids: Vec<i64> = self.touched(from, to).into_iter().filter_map(|at| self.ids.get(at).copied()).collect();
        if !ids.is_empty() || picked.on {
            picked.all(&ids);
        }
        self.picked = picked;
        cx.notify();
    }

    pub(super) fn drift(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(pull) = self.pull.as_ref().filter(|pull| pull.moving) else { return };
        let pointer = pull.pointer;
        let unit = self.unit();
        let top = self.roll.over();
        let by = creep(f32::from(pointer.y) / unit, top / unit, top / unit + self.roll.room());
        let now = self.roll.scrolled();
        let to = (now + by).clamp(0., (self.roll.end() - self.roll.room()).max(0.));
        if (to - now).abs() < 0.1 {
            return;
        }
        self.roll.see(to);
        self.pulled(pointer, cx);
        window.request_animation_frame();
    }

    pub(super) fn end_pull(&mut self, cx: &mut Context<Self>) -> bool {
        let moved = self.pull.take().is_some_and(|pull| pull.moving);
        if moved {
            self.rebuild(cx);
        }
        moved
    }

    pub(super) fn drop_pull(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(pull) = self.pull.take() else { return false };
        self.picked = pull.base;
        self.rebuild(cx);
        true
    }

    pub(super) fn listen(page: &Entity<Self>, window: &mut Window) {
        let (moved, ended) = (page.downgrade(), page.downgrade());
        window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx: &mut App| {
            if phase != DispatchPhase::Capture {
                return;
            }
            let held = event.pressed_button == Some(MouseButton::Left);
            moved
                .update(cx, |page, cx| match page.pull.is_some() {
                    true if held => page.pulled(event.position, cx),
                    true => {
                        page.end_pull(cx);
                    }
                    false => {}
                })
                .ok();
        });
        window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx: &mut App| {
            if phase == DispatchPhase::Capture && event.button == MouseButton::Left {
                ended.update(cx, |page, cx| page.end_pull(cx)).ok();
            }
        });
    }

    pub(super) fn pull_box(&self, cx: &App) -> Option<AnyElement> {
        let pull = self.pull.as_ref().filter(|pull| pull.moving)?;
        let look = look::of(cx);
        let (from, to) = (pull.from, self.inner(pull.pointer));
        let (left, top) = (from.0.min(to.0), from.1.min(to.1) - self.roll.scrolled());
        let made = div()
            .absolute()
            .left(u(left + RIM))
            .top(u(top))
            .w(u((from.0 - to.0).abs()))
            .h(u((from.1 - to.1).abs()))
            .rounded(u(4.))
            .border_1()
            .border_color(look.accent)
            .bg(look.tint);
        Some(made.into_any_element())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::server::shows::ListStatus::Current;

    #[test]
    fn a_box_takes_the_covers_it_touches() {
        let lines = [
            (0., Line::Head { status: Current, count: 5, folded: false }),
            (52., Line::Covers { from: 0, to: 3 }),
            (376., Line::Covers { from: 3, to: 5 }),
        ];
        let shape = Shape { lane: 100., tall: 300. };
        let of = |one, other| boxed(&lines, one, other, shape);
        assert_eq!(of((105., 60.), (112., 100.)), Vec::<usize>::new());
        assert_eq!(of((110., 100.), (90., 60.)), [0]);
        assert_eq!(of((50., 340.), (130., 380.)), [0, 1, 3, 4]);
        assert_eq!(of((50., 354.), (130., 370.)), Vec::<usize>::new());
    }

    #[test]
    fn the_list_moves_on_when_the_pointer_is_near_its_edge() {
        assert_eq!(creep(400., 100., 900.), 0.);
        assert!(creep(110., 100., 900.) < 0. && creep(890., 100., 900.) > 0.);
        assert_eq!(creep(2000., 100., 900.), FASTEST);
    }
}
