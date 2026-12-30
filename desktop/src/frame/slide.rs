use std::cell::Cell;
use std::time::{Duration, Instant};

use gpui::prelude::*;
use gpui::{App, Div, Window, div};

use crate::look::{self, Words, u};
use crate::parts::{BAR, Space};
use crate::state::places::Section;

const ONE_STEP: f32 = 0.36;
const EACH_MORE: f32 = 0.06;

pub type Pages = [Option<u64>; Section::ALL.len()];

pub struct Slide {
    from: f32,
    to: usize,
    lasts: Duration,
    since: Cell<Option<Instant>>,
    pub pages: Pages,
}

fn eased(part: f32) -> f32 {
    1. - (1. - part.clamp(0., 1.)).powi(3)
}

fn seen(at: f32) -> Vec<(usize, f32)> {
    let last = Section::ALL.len() - 1;
    let first = (at.floor().max(0.) as usize).min(last);
    let next = (at.ceil().max(0.) as usize).min(last);
    let mut all = vec![(first, first as f32 - at)];
    if next != first {
        all.push((next, next as f32 - at));
    }
    all
}

impl Slide {
    pub fn new(from: f32, to: usize, pages: Pages) -> Self {
        let steps = (to as f32 - from).abs().max(1.);
        let lasts = Duration::from_secs_f32(ONE_STEP + EACH_MORE * (steps - 1.));
        Self { from, to, lasts, since: Cell::new(None), pages }
    }

    fn part(&self) -> f32 {
        self.since.get().map_or(0., |since| since.elapsed().as_secs_f32() / self.lasts.as_secs_f32())
    }

    pub fn start(&self) {
        if self.since.get().is_none() {
            self.since.set(Some(Instant::now()));
        }
    }

    pub fn goal(&self) -> Option<u64> {
        self.pages[self.to]
    }

    pub fn done(&self) -> bool {
        self.part() >= 1.
    }

    pub fn at(&self) -> f32 {
        self.from + (self.to as f32 - self.from) * eased(self.part())
    }

    pub fn seen(&self) -> Vec<(usize, f32)> {
        seen(self.at())
    }
}

pub fn passing(section: usize, window: &Window, cx: &App) -> Div {
    let space = Space::of(window);
    let title = Section::ALL.get(section).map(|section| section.place().title()).unwrap_or_default();
    let count = space.columns(280., 16.);
    let wide = space.column(count, 16.);
    let card = look::of(cx).card;
    let row = |_: usize| {
        let bones = (0..count).map(|_| div().w(u(wide)).h(u(wide * 9. / 16.)).rounded(u(12.)).bg(card));
        div().flex().gap(u(16.)).children(bones)
    };
    div()
        .size_full()
        .pt(u(BAR + 16.))
        .pl(u(space.left()))
        .flex()
        .flex_col()
        .gap(u(24.))
        .child(div().title_words().text_color(look::of(cx).text).child(title))
        .children((0..4).map(row))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pages_between_pass_by() {
        assert_eq!(seen(0.), [(0, 0.)]);
        assert_eq!(seen(1.25), [(1, -0.25), (2, 0.75)]);
        assert_eq!(seen(3.), [(3, 0.)]);
        assert_eq!(seen(5.), [(5, 0.)]);
    }

    #[test]
    fn a_slide_waits_for_its_first_picture_and_takes_longer_over_more_pages() {
        let far = Slide::new(0., 3, Pages::default());
        assert_eq!((far.at(), far.done()), (0., false));
        assert!(far.lasts > Slide::new(2., 3, Pages::default()).lasts);
        assert_eq!((eased(0.), eased(1.), eased(4.)), (0., 1., 1.));
    }
}
