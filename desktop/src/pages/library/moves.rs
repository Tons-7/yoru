use super::sift::Line;
use crate::server::shows::ListStatus;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Beside(isize),
    Lines(isize),
    Page(isize),
    First,
    Last,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stop {
    Show(i64),
    Head(ListStatus),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Place {
    pub line: usize,
    pub lane: usize,
}

pub fn step_of(key: &str) -> Option<Step> {
    Some(match key {
        "left" => Step::Beside(-1),
        "right" => Step::Beside(1),
        "up" => Step::Lines(-1),
        "down" => Step::Lines(1),
        "pageup" => Step::Page(-1),
        "pagedown" => Step::Page(1),
        "home" => Step::First,
        "end" => Step::Last,
        _ => return None,
    })
}

pub fn wide(line: &Line) -> usize {
    match line {
        Line::Head { .. } | Line::Row(_) => 1,
        Line::Covers { from, to } => to - from,
        Line::End => 0,
    }
}

pub fn stop_at(lines: &[Line], ids: &[i64], place: Place) -> Option<Stop> {
    Some(match lines.get(place.line)? {
        Line::Head { status, .. } => Stop::Head(*status),
        Line::Covers { from, to } => Stop::Show(*ids.get((from + place.lane).min(to - 1))?),
        Line::Row(at) => Stop::Show(*ids.get(*at)?),
        Line::End => return None,
    })
}

pub fn place_of(lines: &[Line], ids: &[i64], stop: Stop) -> Option<Place> {
    match stop {
        Stop::Head(wanted) => {
            let line = lines.iter().position(|line| matches!(line, Line::Head { status, .. } if *status == wanted))?;
            Some(Place { line, lane: 0 })
        }
        Stop::Show(id) => {
            let at = ids.iter().position(|own| *own == id)?;
            lines.iter().enumerate().find_map(|(line, own)| match own {
                Line::Covers { from, to } if (*from..*to).contains(&at) => Some(Place { line, lane: at - from }),
                Line::Row(own) if *own == at => Some(Place { line, lane: 0 }),
                _ => None,
            })
        }
    }
}

pub fn first(lines: &[Line]) -> Option<Place> {
    let line = lines.iter().position(|line| wide(line) > 0 && !matches!(line, Line::Head { .. }));
    line.or_else(|| lines.iter().position(|line| wide(line) > 0)).map(|line| Place { line, lane: 0 })
}

fn last(lines: &[Line]) -> Option<usize> {
    lines.iter().rposition(|line| wide(line) > 0)
}

pub fn moved(lines: &[Line], at: Place, lane: usize, step: Step, page: usize) -> Place {
    let Some(end) = last(lines) else { return at };
    let on = |line: usize| Place { line, lane: lane.min(wide(&lines[line]).saturating_sub(1)) };
    let by = |by: isize| on((at.line as isize + by).clamp(0, end as isize) as usize);
    match step {
        Step::Beside(1..) if at.lane + 1 < wide(&lines[at.line.min(end)]) => Place { lane: at.lane + 1, ..at },
        Step::Beside(1..) if at.line < end => Place { line: at.line + 1, lane: 0 },
        Step::Beside(..=-1) if at.lane > 0 => Place { lane: at.lane - 1, ..at },
        Step::Beside(..=-1) if at.line > 0 => {
            let line = at.line - 1;
            Place { line, lane: wide(&lines[line]).saturating_sub(1) }
        }
        Step::Beside(_) => at,
        Step::Lines(lines) => by(lines),
        Step::Page(pages) => by(pages * page.max(1) as isize),
        Step::First => Place::default(),
        Step::Last => Place { line: end, lane: wide(&lines[end]).saturating_sub(1) },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ListStatus::{Completed, Current};

    fn grid() -> (Vec<Line>, Vec<i64>) {
        let lines = vec![
            Line::Head { status: Current, count: 5, folded: false },
            Line::Covers { from: 0, to: 3 },
            Line::Covers { from: 3, to: 5 },
            Line::Head { status: Completed, count: 2, folded: false },
            Line::Covers { from: 5, to: 7 },
            Line::End,
        ];
        (lines, (11..18).collect())
    }

    #[test]
    fn a_stop_and_its_place_agree() {
        let (lines, ids) = grid();
        for id in &ids {
            let place = place_of(&lines, &ids, Stop::Show(*id)).unwrap();
            assert_eq!(stop_at(&lines, &ids, place), Some(Stop::Show(*id)));
        }
        let head = place_of(&lines, &ids, Stop::Head(Completed)).unwrap();
        assert_eq!((head.line, stop_at(&lines, &ids, head)), (3, Some(Stop::Head(Completed))));
        assert_eq!((place_of(&lines, &ids, Stop::Show(99)), first(&lines)), (None, Some(Place { line: 1, lane: 0 })));
    }

    #[test]
    fn down_and_up_keep_the_column_past_a_short_line_and_a_heading() {
        let (lines, _) = grid();
        let down = |line| moved(&lines, Place { line, lane: 0 }, 2, Step::Lines(1), 1);
        assert_eq!(moved(&lines, Place { line: 1, lane: 2 }, 2, Step::Lines(1), 1), Place { line: 2, lane: 1 });
        assert_eq!((down(2), down(3)), (Place { line: 3, lane: 0 }, Place { line: 4, lane: 1 }));
        assert_eq!(moved(&lines, Place { line: 4, lane: 1 }, 1, Step::Lines(1), 1), Place { line: 4, lane: 1 });
    }

    #[test]
    fn left_and_right_go_on_to_the_next_line() {
        let (lines, _) = grid();
        let beside = |line, lane, by| moved(&lines, Place { line, lane }, lane, Step::Beside(by), 1);
        assert_eq!((beside(1, 2, 1), beside(2, 0, -1)), (Place { line: 2, lane: 0 }, Place { line: 1, lane: 2 }));
        assert_eq!((beside(4, 1, 1), beside(0, 0, -1)), (Place { line: 4, lane: 1 }, Place::default()));
    }

    #[test]
    fn home_end_and_pages_stay_inside() {
        let (lines, _) = grid();
        let from = Place { line: 2, lane: 0 };
        assert_eq!(moved(&lines, from, 0, Step::Last, 1), Place { line: 4, lane: 1 });
        assert_eq!(moved(&lines, from, 0, Step::First, 1), Place::default());
        assert_eq!(moved(&lines, from, 0, Step::Page(1), 9).line, 4);
        assert_eq!(moved(&[], Place::default(), 0, Step::Last, 1), Place::default());
    }
}
