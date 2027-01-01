use gpui::SharedString;

use crate::parts::Space;
use crate::parts::card::cover_height;

pub const ACROSS: f32 = 16.;
pub const DOWN: f32 = 24.;
pub const HEAD: f32 = 44.;
pub const ALERT: f32 = 48.;
const UNDER_HEAD: f32 = 8.;
const BETWEEN: f32 = 28.;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Block {
    pub title: SharedString,
    pub note: SharedString,
    pub count: usize,
    pub alerts: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Line {
    first: usize,
    count: usize,
    top: f32,
    tall: f32,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Plan {
    pub columns: usize,
    pub width: f32,
    pub height: f32,
    pub heads: Vec<(usize, f32)>,
    card: f32,
    lines: Vec<Line>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Beside(isize),
    Lines(isize),
    First,
    Last,
}

pub fn covers(space: Space, size: &str) -> (usize, f32) {
    let columns = space.covers(size, ACROSS);
    (columns, space.column(columns, ACROSS))
}

impl Plan {
    pub fn of(blocks: &[Block], columns: usize, width: f32) -> Self {
        Self::with(blocks, columns, width, cover_height(width))
    }

    pub fn with(blocks: &[Block], columns: usize, width: f32, card: f32) -> Self {
        let columns = columns.max(1);
        let mut plan = Self { columns, width, card, ..Self::default() };
        let (mut top, mut first) = (0., 0);
        for (at, block) in blocks.iter().enumerate() {
            if at > 0 {
                top += BETWEEN;
            }
            if !block.title.is_empty() {
                plan.heads.push((at, top));
                top += HEAD + UNDER_HEAD;
            }
            let tall = card + if block.alerts { ALERT } else { 0. };
            for from in (0..block.count).step_by(columns) {
                if from > 0 {
                    top += DOWN;
                }
                plan.lines.push(Line { first: first + from, count: columns.min(block.count - from), top, tall });
                top += tall;
            }
            first += block.count;
        }
        plan.height = top;
        plan
    }

    pub fn count(&self) -> usize {
        self.lines.last().map_or(0, |line| line.first + line.count)
    }

    fn line_of(&self, index: usize) -> Option<usize> {
        let at = self.lines.partition_point(|line| line.first + line.count <= index);
        (at < self.lines.len()).then_some(at)
    }

    pub fn place(&self, index: usize) -> Option<(f32, f32, f32)> {
        let line = self.lines.get(self.line_of(index)?)?;
        Some(((index - line.first) as f32 * (self.width + ACROSS), line.top, line.tall))
    }

    pub fn seen(&self, from: f32, to: f32) -> std::ops::Range<usize> {
        let first = self.lines.partition_point(|line| line.top + line.tall < from);
        let last = self.lines.partition_point(|line| line.top <= to);
        match (self.lines.get(first), last.checked_sub(1).and_then(|last| self.lines.get(last))) {
            (Some(one), Some(end)) if first < last => one.first..end.first + end.count,
            _ => 0..0,
        }
    }

    pub fn first_below(&self, top: f32) -> Option<usize> {
        let at = self.lines.partition_point(|line| line.top + line.tall <= top);
        self.lines.get(at).map(|line| line.first)
    }

    pub fn row(&self) -> f32 {
        self.card + DOWN
    }

    pub fn step(&self, from: usize, step: Step) -> usize {
        let last = self.count().saturating_sub(1);
        match step {
            Step::Beside(by) => (from as isize + by).clamp(0, last as isize) as usize,
            Step::First => 0,
            Step::Last => last,
            Step::Lines(by) => {
                let Some(at) = self.line_of(from) else { return 0 };
                let to = (at as isize + by).clamp(0, self.lines.len() as isize - 1) as usize;
                let line = self.lines[to];
                line.first + (from - self.lines[at].first).min(line.count - 1)
            }
        }
    }
}

pub fn step(key: &str, page: isize) -> Option<Step> {
    Some(match key {
        "left" => Step::Beside(-1),
        "right" => Step::Beside(1),
        "up" => Step::Lines(-1),
        "down" => Step::Lines(1),
        "pageup" => Step::Lines(-page.max(1)),
        "pagedown" => Step::Lines(page.max(1)),
        "home" => Step::First,
        "end" => Step::Last,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::look::Class;

    fn block(title: &'static str, count: usize) -> Block {
        Block { title: title.into(), count, ..Block::default() }
    }

    fn whole() -> Plan {
        Plan::of(&[block("Mine", 3), block("All", 9)], 4, 100.)
    }

    #[test]
    fn the_width_decides_how_many_covers() {
        let columns = |width: f32, size: &str| covers(Space::new(width, 860.), size).0;
        assert_eq!([900., 1360., 2560.].map(|width| columns(width, "medium")), [4, 7, 12]);
        assert_eq!([900., 1360., 2560.].map(|width| columns(width, "small")), [5, 8, 14]);
        assert_eq!([900., 1360., 2560.].map(|width| columns(width, "large")), [3, 5, 9]);
        assert_eq!([columns(1360., ""), columns(1360., "nonsense")], [5, 5]);
        let phone = |content: f32| covers(Space { class: Class::S, page: content + 32., content, height: 800. }, "").0;
        assert_eq!([328., 361., 608., 200.].map(phone), [2, 2, 2, 1]);
        assert_eq!(columns(200., ""), 1);
    }

    #[test]
    fn rows_follow_each_other_and_groups_have_room() {
        let (plan, tall) = (whole(), cover_height(100.));
        assert_eq!(plan.heads, [(0, 0.), (1, 52. + tall + 28.)]);
        let second = 52. + tall + 28. + 52.;
        assert_eq!(plan.place(0), Some((0., 52., tall)));
        assert_eq!(plan.place(4), Some((116., second, tall)));
        assert_eq!(plan.place(7), Some((0., second + tall + 24., tall)));
        assert_eq!((plan.place(12), plan.count()), (None, 12));
        assert_eq!(plan.height, second + 3. * tall + 48.);
    }

    #[test]
    fn a_group_with_alerts_has_taller_rows() {
        let plan = Plan::of(&[Block { alerts: true, ..block("", 5) }], 4, 100.);
        assert_eq!(plan.place(4).map(|(_, top, _)| top), Some(cover_height(100.) + 48. + 24.));
        assert!(plan.heads.is_empty());
    }

    #[test]
    fn only_rows_in_sight_are_drawn() {
        let plan = Plan::of(&[block("", 400)], 4, 100.);
        assert_eq!(plan.seen(0., 500.), 0..12);
        assert_eq!(plan.seen(plan.row() * 10., plan.row() * 10. + 1.), 40..44);
        assert_eq!(plan.seen(plan.height + 50., plan.height + 90.), 0..0);
        assert_eq!(Plan::default().seen(0., 900.), 0..0);
        assert_eq!(plan.first_below(plan.row() + 1.), Some(4));
        assert_eq!(plan.first_below(plan.row() * 2. - 1.), Some(8));
    }

    #[test]
    fn keys_walk_over_the_groups_and_stop_at_the_ends() {
        let plan = whole();
        assert_eq!(plan.step(2, Step::Lines(1)), 5);
        assert_eq!(plan.step(6, Step::Lines(-1)), 2);
        assert_eq!(plan.step(10, Step::Lines(1)), 11);
        assert_eq!(plan.step(11, Step::Lines(1)), 11);
        assert_eq!((plan.step(0, Step::Beside(-1)), plan.step(2, Step::Beside(1))), (0, 3));
        assert_eq!((plan.step(5, Step::First), plan.step(5, Step::Last)), (0, 11));
        assert_eq!((step("pagedown", 0), step("x", 3)), (Some(Step::Lines(1)), None));
        assert_eq!(Plan::default().step(0, Step::Lines(1)), 0);
    }
}
