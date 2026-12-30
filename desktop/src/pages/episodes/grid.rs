use std::ops::Range;

pub const GAP: f32 = 8.;
pub const BETWEEN: f32 = 16.;
pub const FOLD: f32 = 44.;
pub const LEAST: f32 = 480.;
pub const MOST: usize = 4;
pub const UNDER_CARD: f32 = 20.;
const CARD: f32 = 280.;
const LARGE_CARD: f32 = 320.;
const MOST_CARDS: usize = 8;
pub const FOLD_FROM: usize = 4;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Grid {
    pub count: usize,
    pub columns: usize,
    pub width: f32,
    pub row: f32,
    pub under: f32,
    pub top: f32,
    pub folded: usize,
    pub open: bool,
}

pub fn columns(width: f32) -> usize {
    (((width + BETWEEN) / (LEAST + BETWEEN)).floor() as usize).clamp(1, MOST)
}

pub fn cards(width: f32, large: bool) -> usize {
    let least = if large { LARGE_CARD } else { CARD };
    (((width + BETWEEN) / (least + BETWEEN)).floor() as usize).clamp(1, MOST_CARDS)
}

impl Grid {
    pub fn column(&self) -> f32 {
        let gaps = BETWEEN * (self.columns.max(1) - 1) as f32;
        ((self.width - gaps) / self.columns.max(1) as f32).max(1.)
    }

    pub fn step(&self) -> f32 {
        self.row + self.under
    }

    fn early_lines(&self) -> usize {
        if self.open { self.folded.div_ceil(self.columns.max(1)) } else { 0 }
    }

    fn start(&self) -> f32 {
        self.top + if self.folded > 0 { FOLD + GAP } else { 0. }
    }

    pub fn lines(&self) -> usize {
        self.early_lines() + self.count.saturating_sub(self.folded).div_ceil(self.columns.max(1))
    }

    pub fn height(&self) -> f32 {
        let lines = self.lines();
        self.start() + (lines as f32 * self.step() - if lines > 0 { self.under } else { 0. }).max(0.)
    }

    fn cell(&self, index: usize) -> Option<(usize, usize)> {
        let columns = self.columns.max(1);
        if index >= self.count || (index < self.folded && !self.open) {
            return None;
        }
        Some(match index.checked_sub(self.folded) {
            None => (index / columns, index % columns),
            Some(after) => (self.early_lines() + after / columns, after % columns),
        })
    }

    fn at(&self, line: usize, column: usize) -> Option<usize> {
        let columns = self.columns.max(1);
        if column >= columns {
            return None;
        }
        let early = self.early_lines();
        if line < early {
            return Some(line * columns + column).filter(|index| *index < self.folded);
        }
        Some(self.folded + (line - early) * columns + column).filter(|index| *index < self.count)
    }

    pub fn place(&self, index: usize) -> Option<(f32, f32)> {
        let (line, column) = self.cell(index)?;
        Some((column as f32 * (self.column() + BETWEEN), self.start() + line as f32 * self.step()))
    }

    pub fn seen(&self, from: f32, to: f32) -> Vec<usize> {
        let start = self.start();
        let first = ((from - start) / self.step()).floor().max(0.) as usize;
        let last = (((to - start) / self.step()).ceil().max(0.) as usize).min(self.lines());
        let lines = first.min(last)..last;
        lines.flat_map(|line| (0..self.columns.max(1)).filter_map(move |column| self.at(line, column))).collect()
    }

    pub fn slide(&self, part: f32, sight: f32) -> f32 {
        let early = self.folded.div_ceil(self.columns.max(1)) as f32 * self.step();
        let way = early.min(sight.max(0.));
        if self.open { way * part - early } else { way * (1. - part) }
    }

    fn moving(&self, late: f32) -> Self {
        Self { open: self.open || late > 0., ..*self }
    }

    pub fn sliding(&self, late: f32, from: f32, to: f32) -> Vec<usize> {
        let early = self.moving(late).seen(from, to).into_iter().filter(|index| *index < self.folded);
        let after = self.seen(from - late, to - late).into_iter().filter(|index| *index >= self.folded);
        early.chain(after).collect()
    }

    pub fn slid(&self, index: usize, late: f32) -> Option<(f32, f32, f32)> {
        let early = index < self.folded;
        let (x, y) = if early { self.moving(late).place(index)? } else { self.place(index)? };
        if index >= self.folded || late == 0. {
            return Some((x, y + if index >= self.folded { late } else { 0. }, 1.));
        }
        let edge = self.start() + self.early_lines() as f32 * self.step() + late;
        Some((x, y, ((edge - y) / self.step()).clamp(0., 1.)))
    }

    pub fn first_below(&self, y: f32) -> Option<usize> {
        let line = ((y - self.start()) / self.step()).ceil().max(0.) as usize;
        self.at(line, 0)
    }

    pub fn hit(&self, x: f32, y: f32) -> Option<usize> {
        self.boxed((x, y), (x, y)).first().copied()
    }

    pub fn boxed(&self, one: (f32, f32), other: (f32, f32)) -> Vec<usize> {
        let (left, right) = (one.0.min(other.0), one.0.max(other.0));
        let (top, bottom) = (one.1.min(other.1), one.1.max(other.1));
        let (column, row) = (self.column(), self.row);
        let touches = |index: &usize| {
            self.place(*index).is_some_and(|(x, y)| x <= right && x + column >= left && y <= bottom && y + row >= top)
        };
        self.seen(top - row, bottom + row).into_iter().filter(touches).collect()
    }

    pub fn first(&self) -> usize {
        if self.open { 0 } else { self.folded }
    }

    pub fn beside(&self, index: usize, by: isize) -> usize {
        let last = self.count.saturating_sub(1) as isize;
        (index as isize + by).clamp(self.first() as isize, last.max(self.first() as isize)) as usize
    }

    pub fn lines_away(&self, index: usize, by: isize) -> usize {
        let Some((line, column)) = self.cell(index) else { return self.first() };
        let last = self.lines().saturating_sub(1) as isize;
        let line = (line as isize + by).clamp(0, last) as usize;
        (0..=column).rev().find_map(|column| self.at(line, column)).unwrap_or(index)
    }
}

pub fn folds(watched: impl Iterator<Item = bool>, count: usize) -> usize {
    let run = watched.take_while(|watched| *watched).count();
    if run >= FOLD_FROM && run < count { run } else { 0 }
}

pub fn pages(count: usize, size: usize) -> Vec<Range<usize>> {
    (0..count).step_by(size.max(1)).map(|from| from..(from + size.max(1)).min(count)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grid(count: usize, folded: usize, open: bool) -> Grid {
        Grid { count, columns: 2, width: 1016., row: 88., under: GAP, top: 60., folded, open }
    }

    #[test]
    fn columns_follow_the_width() {
        for (width, wanted) in [(300., 1), (772., 1), (992., 2), (1216., 2), (1488., 3), (2384., 4), (4000., 4)] {
            assert_eq!(columns(width), wanted, "{width}");
        }
    }

    #[test]
    fn cards_follow_the_width() {
        for (width, large, wanted) in [(1052., false, 3), (1264., false, 4), (1611., false, 5), (2432., true, 7)] {
            assert_eq!(cards(width, large), wanted, "{width}");
        }
    }

    #[test]
    fn twelve_in_two_columns_take_six_lines() {
        let grid = grid(12, 0, false);
        assert_eq!((grid.column(), grid.lines(), grid.height()), (500., 6, 60. + 6. * 96. - 8.));
        assert_eq!((grid.place(0), grid.place(3)), (Some((0., 60.)), Some((516., 156.))));
        assert_eq!(grid.place(12), None);
    }

    #[test]
    fn a_line_of_cards_is_its_height_and_the_room_under_it() {
        let cards = Grid { row: 248., under: UNDER_CARD, ..grid(12, 0, false) };
        assert_eq!((cards.step(), grid(12, 0, false).step()), (268., 96.));
        assert_eq!(cards.place(2), Some((0., 60. + 268.)));
    }

    #[test]
    fn folded_ones_take_one_line_until_opened() {
        let closed = grid(28, 13, false);
        assert_eq!((closed.place(12), closed.place(13), closed.lines()), (None, Some((0., 112.)), 8));
        let open = grid(28, 13, true);
        assert_eq!((open.place(12), open.place(13)), (Some((0., 112. + 6. * 96.)), Some((0., 112. + 7. * 96.))));
        assert_eq!(open.lines(), 15);
        assert!(!open.seen(0., 5000.).is_empty());
        assert_eq!(open.seen(0., 5000.), (0..28).collect::<Vec<_>>());
    }

    #[test]
    fn unfolding_starts_where_the_rows_were_and_ends_in_place() {
        let (closed, open) = (grid(28, 13, false), grid(28, 13, true));
        let begins = open.slide(0., 5000.);
        assert_eq!(open.slid(13, begins).map(|(_, y, _)| y), closed.place(13).map(|(_, y)| y));
        assert_eq!(open.slid(0, begins).map(|(.., shown)| shown), Some(0.));
        assert_eq!((open.slide(1., 5000.), closed.slide(1., 5000.)), (0., 0.));
        assert_eq!(closed.slid(13, closed.slide(0., 5000.)).map(|(_, y, _)| y), open.place(13).map(|(_, y)| y));
        assert_eq!(open.slid(0, 0.), Some((0., 112., 1.)));
        assert_eq!(open.sliding(begins, 0., 5000.), (0..28).collect::<Vec<_>>());
    }

    #[test]
    fn folding_fades_the_rows_out_instead_of_dropping_them() {
        let closed = grid(28, 13, false);
        let shown = |part: f32| closed.slid(0, closed.slide(part, 5000.)).map(|(.., shown)| shown);
        assert_eq!((shown(0.), shown(1.)), (Some(1.), None));
        assert!(shown(0.95).is_some_and(|shown| shown < 1.));
        assert_eq!(closed.sliding(closed.slide(0., 5000.), 0., 5000.), (0..28).collect::<Vec<_>>());
        assert_eq!(closed.sliding(0., 0., 5000.), (13..28).collect::<Vec<_>>());
    }

    #[test]
    fn a_long_fold_moves_no_further_than_the_window() {
        let long = grid(1160, 1000, true);
        assert_eq!(long.slide(0.5, 900.) - long.slide(0., 900.), 450.);
        assert!(long.sliding(long.slide(0.5, 900.), 0., 900.).len() < 40);
    }

    #[test]
    fn only_rows_in_sight_are_drawn_in_a_long_list() {
        let grid = grid(1160, 0, false);
        let seen = grid.seen(20_000., 20_860.);
        assert!(seen.len() <= 22, "{}", seen.len());
        for index in &seen {
            let (_, y) = grid.place(*index).unwrap();
            assert!(y + 88. >= 20_000. - 96. && y <= 20_860.);
        }
        assert_eq!(grid.seen(-900., -100.), Vec::<usize>::new());
        assert_eq!(grid.seen(900_000., 900_100.), Vec::<usize>::new());
    }

    #[test]
    fn a_box_takes_what_it_touches() {
        let grid = grid(12, 0, false);
        assert_eq!(grid.boxed((505., 60.), (510., 400.)), Vec::<usize>::new());
        assert_eq!(grid.boxed((10., 250.), (400., 100.)), [0, 2]);
        assert_eq!(grid.boxed((490., 70.), (530., 80.)), [0, 1]);
        assert_eq!((grid.hit(20., 70.), grid.hit(20., 150.)), (Some(0), None));
    }

    #[test]
    fn keys_move_through_lines_and_stay_inside() {
        let list = grid(28, 13, false);
        assert_eq!((list.beside(13, -1), list.beside(27, 1), list.beside(13, 1)), (13, 27, 14));
        assert_eq!((list.lines_away(13, 1), list.lines_away(26, 9), list.lines_away(13, -1)), (15, 27, 13));
        let open = grid(28, 13, true);
        assert_eq!((open.lines_away(12, 1), open.lines_away(11, 1), open.lines_away(14, -1)), (13, 12, 12));
        assert_eq!((grid(0, 0, false).beside(0, 1), grid(0, 0, false).lines_away(0, 1)), (0, 0));
    }

    #[test]
    fn watched_ones_fold_from_four_and_not_when_all_are_seen() {
        let seen = |watched: usize, count: usize| folds((0..count).map(|at| at < watched), count);
        assert_eq!((seen(3, 12), seen(4, 12), seen(12, 12), seen(0, 0)), (0, 4, 0, 0));
        assert_eq!(folds([true, true, false, true, true, true].into_iter(), 6), 0);
    }

    #[test]
    fn long_lists_are_cut_in_hundreds() {
        assert_eq!(pages(250, 100), [0..100, 100..200, 200..250]);
        assert!(pages(0, 100).is_empty());
    }
}
