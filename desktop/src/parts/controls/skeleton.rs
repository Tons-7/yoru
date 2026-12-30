use std::time::{Duration, Instant};

use gpui::prelude::*;
use gpui::{App, Context, Div, ElementId, Hsla, Role, Task, Window, div, relative};
use gpui_kit::TestSupportExt as _;

use super::super::card::{CORNER, cover_height, wide_height};
use super::kept;
use crate::look::{self, Look, u};

const HIDDEN: Duration = Duration::from_millis(300);
const STILL: Duration = Duration::from_millis(600);
const ROUND: f32 = 1.8;
const SHIFT: f32 = 0.09;
const ROUNDING: f32 = 0.5;
const NAMES: [f32; 5] = [260., 200., 300., 230., 280.];
const FACTS: [f32; 5] = [160., 190., 130., 170., 150.];

#[derive(Clone, Copy, Debug, PartialEq)]
enum Shape {
    Covers { width: f32 },
    Wide { width: f32 },
    Rows { height: f32, picture: (f32, f32) },
    Block { width: Option<f32>, height: f32 },
}

impl Shape {
    fn snug(self) -> Self {
        match self {
            Shape::Covers { width } => Shape::Covers { width: width - ROUNDING },
            Shape::Wide { width } => Shape::Wide { width: width - ROUNDING },
            other => other,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Set {
    shape: Shape,
    count: usize,
    one_line: bool,
    card: Option<f32>,
}

#[derive(IntoElement)]
pub struct Skeleton {
    id: ElementId,
    set: Set,
}

pub fn skeleton(id: impl Into<ElementId>) -> Skeleton {
    Skeleton {
        id: id.into(),
        set: Set { shape: Shape::Block { width: None, height: 120. }, count: 1, one_line: false, card: None },
    }
}

impl Skeleton {
    fn shape(self, shape: Shape, count: usize) -> Self {
        Self { set: Set { shape, count, ..self.set }, ..self }
    }

    pub fn covers(self, width: f32, count: usize) -> Self {
        self.shape(Shape::Covers { width }, count)
    }

    pub fn wide(self, width: f32, count: usize) -> Self {
        self.shape(Shape::Wide { width }, count)
    }

    pub fn rows(self, height: f32, picture: (f32, f32), count: usize) -> Self {
        self.shape(Shape::Rows { height, picture }, count)
    }

    pub fn block(self, width: impl Into<Option<f32>>, height: f32) -> Self {
        self.shape(Shape::Block { width: width.into(), height }, 1)
    }

    pub fn one_line(self) -> Self {
        Self { set: Set { one_line: true, ..self.set }, ..self }
    }

    pub fn cards(self, button: f32) -> Self {
        Self { set: Set { card: Some(button), ..self.set }, ..self }
    }
}

impl RenderOnce for Skeleton {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let set = self.set;
        let waiting = kept(self.id, window, cx, |_, cx| Waiting::new(set, cx));
        waiting.update(cx, |waiting, _| waiting.set = set);
        waiting
    }
}

struct Waiting {
    set: Set,
    since: Instant,
    _shows: Task<()>,
}

fn light(passed: f32, at: usize) -> f32 {
    let turn = (passed / ROUND - at as f32 * SHIFT).rem_euclid(1.);
    let near = (1. - (turn - 0.25).abs() / 0.25).max(0.);
    near * near * (3. - 2. * near)
}

impl Waiting {
    fn new(set: Set, cx: &mut Context<Self>) -> Self {
        let shows = cx.spawn(async move |waiting, cx| {
            for wait in [HIDDEN, STILL - HIDDEN] {
                cx.background_executor().timer(wait).await;
                waiting.update(cx, |_, cx| cx.notify()).ok();
            }
        });
        Self { set, since: Instant::now(), _shows: shows }
    }
}

fn plate(fill: Hsla) -> Div {
    div().flex_none().rounded(u(CORNER)).bg(fill)
}

fn words(fill: Hsla, width: f32) -> Div {
    div().flex_none().h(u(12.)).w(u(width)).max_w_full().rounded(u(6.)).bg(fill)
}

fn faded(at: usize, count: usize) -> f32 {
    1. - at as f32 / count.max(1) as f32 * 0.85
}

fn card(set: Set, at: usize, fill: Hsla, button: f32, look: &Look) -> Div {
    let Shape::Rows { height, picture: (wide, tall) } = set.shape else { return div() };
    let bar = |share: f32| div().h(u(12.)).w(relative(share)).rounded(u(6.)).bg(fill);
    let most = NAMES[at % NAMES.len()] / 300. * 0.72;
    let least = FACTS[at % FACTS.len()] / 190. * 0.38;
    div()
        .w_full()
        .flex_none()
        .h(u(height))
        .px(u(12.))
        .flex()
        .items_center()
        .gap(u(16.))
        .rounded(u(12.))
        .bg(look.card)
        .when(look.plain || look.outline > 0., |card| card.border_1().border_color(look.line))
        .opacity(faded(at, set.count))
        .when(wide > 0., |card| card.child(plate(fill).w(u(wide)).h(u(tall))))
        .child(div().flex_1().min_w_0().flex().flex_col().gap(u(10.)).child(bar(most)).child(bar(least)))
        .when(button > 0., |card| card.child(div().flex_none().w(u(button)).h(u(36.)).rounded(u(10.)).bg(fill)))
}

fn one(shape: Shape, at: usize, fill: Hsla) -> Div {
    match shape {
        Shape::Covers { width } => div()
            .flex_none()
            .w(u(width))
            .h(u(cover_height(width)))
            .child(plate(fill).w_full().h(u(width * 1.5)))
            .child(words(fill, width * 0.8).mt(u(12.)))
            .child(words(fill, width * 0.5).mt(u(12.))),
        Shape::Wide { width } => div()
            .flex_none()
            .w(u(width))
            .h(u(wide_height(width)))
            .child(plate(fill).w_full().h(u(width * 9. / 16.)))
            .child(words(fill, width * 0.7).mt(u(12.)))
            .child(words(fill, width * 0.45).mt(u(10.))),
        Shape::Rows { height, picture: (wide, tall) } => div()
            .w_full()
            .h(u(height))
            .flex()
            .items_center()
            .gap(u(12.))
            .when(wide > 0., |row| row.child(plate(fill).w(u(wide)).h(u(tall))))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(u(10.))
                    .child(words(fill, NAMES[at % NAMES.len()]))
                    .child(words(fill, FACTS[at % FACTS.len()])),
            ),
        Shape::Block { width, height } => div().h(u(height)).rounded(u(12.)).bg(fill).map(|block| match width {
            Some(width) => block.w(u(width)).max_w_full(),
            None => block.w_full(),
        }),
    }
}

impl Render for Waiting {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = look::of(cx).clone();
        let passed = self.since.elapsed();
        let shown = passed + Duration::from_millis(5) >= HIDDEN;
        let lit = passed >= STILL && !cx.reduce_motion() && !look.plain;
        if lit {
            window.request_animation_frame();
        }
        let after = passed.saturating_sub(STILL).as_secs_f32();
        let set = self.set;
        let fill = |at: usize| {
            if look.plain {
                return look.line.opacity(0.3);
            }
            let strength = if lit { light(after, at) } else { 0. };
            let strength = if set.card.is_some() { 0.55 + 0.45 * strength } else { strength };
            look.card.blend(look.control.opacity(strength))
        };
        let shape = if set.one_line { set.shape } else { set.shape.snug() };
        let rows = matches!(set.shape, Shape::Rows { .. });
        div()
            .id("waiting")
            .role(Role::Status)
            .aria_label("Loading")
            .w_full()
            .flex()
            .map(|all| match (rows, set.one_line) {
                (true, _) => all.flex_col().when(set.card.is_some(), |all| all.gap(u(8.))),
                (false, true) => all.gap(u(16.)).overflow_hidden(),
                (false, false) => all.flex_wrap().gap_x(u(16.)).gap_y(u(24.)),
            })
            .when(!shown, |all| all.opacity(0.))
            .children((0..set.count).map(|at| match set.card {
                Some(button) => card(set, at, fill(at), button, &look),
                None => one(shape, at, fill(at)),
            }))
            .test_support()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cards_fade_towards_the_end_and_never_vanish() {
        let all: Vec<f32> = (0..9).map(|at| faded(at, 9)).collect();
        assert_eq!(all[0], 1.);
        assert!(all.windows(2).all(|two| two[1] < two[0]) && all[8] > 0.15);
    }

    #[test]
    fn the_light_starts_dark_and_reaches_one_shape_after_the_other() {
        assert_eq!(light(0., 0), 0.);
        let peak = |at: usize| {
            (0..180).max_by(|a, b| {
                let light_at = |step: &i32| light(*step as f32 * 0.01, at);
                light_at(a).total_cmp(&light_at(b))
            })
        };
        assert!(peak(0) < peak(1) && peak(1) < peak(4));
        for step in 0..500 {
            let now = light(step as f32 * 0.02, step as usize % 40);
            assert!((0. ..=1.).contains(&now));
        }
    }
}
