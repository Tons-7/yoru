use gpui::prelude::*;
use gpui::{Div, Role, SharedString, Stateful, div};

use crate::look::{Look, Words, u};
use crate::pages::browse::plan::{Block, HEAD, Plan};
use crate::parts::Space;

const SIDE: f32 = 176.;
const ROOM: f32 = 1000.;
const TALL: f32 = 56.;
const ABOVE: f32 = 14.;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Span {
    pub day: usize,
    top: f32,
    bottom: f32,
    aside: bool,
}

pub fn side(space: Space) -> f32 {
    if space.content >= ROOM { SIDE } else { 0. }
}

pub fn beside(space: Space) -> Space {
    Space { content: space.content - side(space), ..space }
}

pub fn blocks(days: &[Block], aside: bool) -> Vec<Block> {
    let bare = |day: &Block| Block { title: SharedString::default(), ..day.clone() };
    days.iter().map(|day| if aside { bare(day) } else { day.clone() }).collect()
}

pub fn spans(days: &[Block], plan: &Plan, aside: bool) -> Vec<Span> {
    let mut first = 0;
    let mut all = Vec::new();
    for (day, block) in days.iter().enumerate().filter(|(_, block)| block.count > 0) {
        let last = first + block.count - 1;
        if let (Some((_, top, _)), Some((_, end, tall))) = (plan.place(first), plan.place(last)) {
            let head = plan.heads.iter().find(|(at, _)| *at == day).map_or(top, |(_, head)| *head);
            all.push(Span { day, top: head, bottom: end + tall, aside });
        }
        first += block.count;
    }
    all
}

fn parts(title: &str) -> (&str, Option<&str>) {
    title.split_once(", ").map_or((title, None), |(name, date)| (name, Some(date)))
}

impl Span {
    fn stands(self, from: f32) -> f32 {
        if self.aside { from.min(self.bottom - TALL).max(self.top) } else { self.top }
    }

    pub fn seen(self, from: f32, to: f32) -> bool {
        self.bottom >= from && self.top <= to
    }

    pub fn line(self, look: &Look) -> Option<Div> {
        let shown = self.aside && self.day > 0;
        let line = || div().absolute().left_0().right_0().top(u(self.top - ABOVE)).h(gpui::px(1.)).bg(look.line);
        shown.then(line)
    }

    pub fn head(self, day: &Block, from: f32, look: &Look) -> Stateful<Div> {
        let (name, date) = if self.aside { parts(&day.title) } else { (day.title.as_ref(), None) };
        let note = date.map_or(day.note.to_string(), |date| format!("{date} · {}", day.note));
        let name = div().truncate().section_words().text_color(look.text).child(name.to_string());
        let note = div().truncate().small_words().text_color(look.muted).child(note);
        let head = div()
            .id(("out-day", self.day))
            .role(Role::Heading)
            .aria_level(2)
            .aria_label(format!("{}, {}", day.title, day.note))
            .absolute()
            .left_0()
            .top(u(self.stands(from)))
            .flex()
            .child(name)
            .child(note);
        if self.aside {
            return head.w(u(SIDE - 16.)).h(u(TALL)).flex_col();
        }
        head.right_0().h(u(HEAD)).items_center().gap(u(12.))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn days(counts: &[usize]) -> Vec<Block> {
        counts.iter().map(|&count| Block { title: "Monday, Dec 28".into(), count, ..Block::default() }).collect()
    }

    fn told(counts: &[usize], aside: bool) -> (Plan, Vec<Span>) {
        let days = days(counts);
        let plan = Plan::with(&blocks(&days, aside), 5, 100., 80.);
        let spans = spans(&days, &plan, aside);
        (plan, spans)
    }

    #[test]
    fn every_day_starts_a_row_of_its_own() {
        for aside in [true, false] {
            let (plan, spans) = told(&[3, 7, 1], aside);
            assert_eq!(spans.iter().map(|span| span.day).collect::<Vec<_>>(), [0, 1, 2]);
            for first in [0, 3, 10] {
                assert_eq!(plan.place(first).unwrap().0, 0.);
            }
            assert!(spans.windows(2).all(|two| two[0].bottom < two[1].top));
        }
    }

    #[test]
    fn a_day_beside_its_shows_starts_level_with_them() {
        let (plan, spans) = told(&[3, 7], true);
        assert_eq!(spans[1].top, plan.place(3).unwrap().1);
        let (plan, spans) = told(&[3, 7], false);
        assert!(spans[1].top < plan.place(3).unwrap().1);
    }

    #[test]
    fn a_day_stays_in_sight_while_its_shows_go_by() {
        let (_, spans) = told(&[3, 12], true);
        let day = spans[1];
        assert_eq!(day.stands(0.), day.top);
        assert_eq!(day.stands(day.top + 40.), day.top + 40.);
        assert_eq!(day.stands(day.bottom + 500.), day.bottom - TALL);
    }

    #[test]
    fn a_heading_is_told_in_two_parts() {
        assert_eq!(parts("Monday, Dec 28"), ("Monday", Some("Dec 28")));
        assert_eq!(parts("Today"), ("Today", None));
    }
}
