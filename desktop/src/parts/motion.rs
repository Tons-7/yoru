use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use gpui::prelude::*;
use gpui::{App, Bounds, ElementId, Hsla, Pixels, Point, Size, Window, canvas, div, fill, point, px, size};
use gpui_kit::base::motion::{Presence, Spring, Transition, spring};

pub const QUICK: Duration = Duration::from_millis(140);
const PIXEL: f32 = 0.2;

const GLIDE: Spring = Spring::new(Duration::from_millis(260)).with_epsilon(PIXEL);
const OPEN: Spring = Spring::new(Duration::from_millis(280)).with_damping(0.82);
const CLOSES: Duration = Duration::from_millis(200);

fn settling(time: Duration) -> Transition {
    Transition::new(time).ease(|part| 1. - (1. - part).powi(3))
}

pub fn here(id: impl Into<ElementId>, here: bool, time: Duration, window: &mut Window, cx: &mut App) -> f32 {
    Presence::new(id.into(), here).transition(settling(time)).sample(window, cx).progress
}

pub fn come(id: impl Into<ElementId>, time: Duration, window: &mut Window, cx: &mut App) -> f32 {
    let id = id.into();
    let born = window.use_keyed_state(part_of(&id, "born"), cx, |_, _| false);
    if !*born.read(cx) {
        born.update(cx, |born, _| *born = true);
        if !cx.reduce_motion() {
            window.request_animation_frame();
            return here(id, false, time, window, cx);
        }
    }
    here(id, true, time, window, cx)
}

pub fn part_of(id: &ElementId, name: &'static str) -> ElementId {
    ElementId::NamedChild(id.clone().into(), name.into())
}

pub fn grown(id: impl Into<ElementId>, here: bool, window: &mut Window, cx: &mut App) -> f32 {
    grown_for(id, here, CLOSES, window, cx)
}

pub fn grown_for(id: impl Into<ElementId>, here: bool, closes: Duration, window: &mut Window, cx: &mut App) -> f32 {
    let id = id.into();
    let born = window.use_keyed_state(part_of(&id, "born"), cx, |_, _| false);
    if !*born.read(cx) {
        born.update(cx, |born, _| *born = true);
        if here && !cx.reduce_motion() {
            window.request_animation_frame();
            return spring(id, 0_f32, OPEN, window, cx);
        }
    }
    let (to, how) = if here { (1_f32, OPEN) } else { (0., Spring::new(closes)) };
    spring(id, to, how, window, cx)
}

pub fn slid(id: impl Into<ElementId>, here: bool, time: Duration, window: &mut Window, cx: &mut App) -> f32 {
    let part = spring(id.into(), if here { 1_f32 } else { 0. }, Spring::new(time), window, cx);
    part.clamp(0., 1.)
}

fn glided(id: &ElementId, to: Bounds<Pixels>, window: &mut Window, cx: &mut App) -> Bounds<Pixels> {
    let mut one = |name, to: Pixels| spring(part_of(id, name), to, GLIDE, window, cx);
    let at = point(one("x", to.origin.x), one("y", to.origin.y));
    Bounds::new(at, size(one("wide", to.size.width), one("tall", to.size.height)))
}

pub fn sized(id: &ElementId, to: Size<Pixels>, window: &mut Window, cx: &mut App) -> Size<Pixels> {
    glided(id, Bounds::new(Point::default(), to), window, cx).size
}

#[derive(Clone, Default)]
pub struct Spot(Rc<Cell<Option<Bounds<Pixels>>>>);

impl Spot {
    pub fn here(&self) -> impl IntoElement + use<> {
        let spot = self.0.clone();
        canvas(move |bounds, _, _| spot.set(Some(bounds)), |_, _, _, _| {}).absolute().inset_0()
    }

    pub fn mark(&self, colour: Hsla, round: f32) -> impl IntoElement + use<> {
        let (spot, id) = (self.0.clone(), ElementId::from("mark"));
        spot.set(None);
        let paint = move |bounds: Bounds<Pixels>, _: (), window: &mut Window, cx: &mut App| {
            let Some(to) = spot.get() else { return };
            let round = window.rem_size() * (round / 16.);
            let to = Bounds::new(to.origin - bounds.origin, to.size);
            let at = glided(&id, to, window, cx);
            window.paint_quad(fill(Bounds::new(at.origin + bounds.origin, at.size), colour).corner_radii(round));
        };
        div().absolute().inset_0().child(canvas(|_, _, _| {}, paint).size_full())
    }
}

pub fn between(from: Bounds<Pixels>, to: Bounds<Pixels>, part: f32) -> Bounds<Pixels> {
    let one = |from: Pixels, to: Pixels| from + (to - from) * part;
    let side = |from: Pixels, to: Pixels| one(from, to).max(px(0.));
    Bounds::new(
        point(one(from.origin.x, to.origin.x), one(from.origin.y, to.origin.y)),
        size(side(from.size.width, to.size.width), side(from.size.height, to.size.height)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(x: f32, y: f32, wide: f32, tall: f32) -> Bounds<Pixels> {
        Bounds::new(point(px(x), px(y)), size(px(wide), px(tall)))
    }

    #[test]
    fn a_box_grows_from_the_button_to_its_place() {
        let (button, menu) = (at(100., 40., 44., 44.), at(100., 90., 260., 300.));
        assert_eq!(between(button, menu, 0.), button);
        assert_eq!(between(button, menu, 1.), menu);
        assert_eq!(between(button, menu, 0.5), at(100., 65., 152., 172.));
        assert_eq!(between(menu, at(0., 0., 0., 0.), 1.1).size.width, px(0.));
    }
}
