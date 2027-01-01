use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use gpui::prelude::*;
use gpui::{AnyElement, div};

use crate::look::u;

const TIME: Duration = Duration::from_millis(240);
const FAR: f32 = 320.;
const LEAST: f32 = 0.5;

pub type Places = Vec<(String, f32)>;

#[derive(Default)]
pub struct Moves {
    from: HashMap<String, f32>,
    fresh: HashSet<String>,
    since: Option<Instant>,
}

fn eased(part: f32) -> f32 {
    1. - (1. - part.clamp(0., 1.)).powi(3)
}

impl Moves {
    fn done(&self) -> f32 {
        self.since.map_or(1., |since| eased(since.elapsed().as_secs_f32() / TIME.as_secs_f32()))
    }

    pub fn running(&self) -> bool {
        self.since.is_some_and(|since| since.elapsed() < TIME)
    }

    pub fn stop(&mut self) {
        *self = Self::default();
    }

    pub fn start(&mut self, old: &Places, new: &Places, scrolled: f32) {
        if old.is_empty() {
            return self.stop();
        }
        if scrolled == 0. && old == new {
            return;
        }
        let left = 1. - self.done();
        let was = |(key, top): &(String, f32)| (key.clone(), top + self.from.get(key).map_or(0., |far| far * left));
        let was: HashMap<String, f32> = old.iter().map(was).collect();
        let (mut from, mut fresh) = (HashMap::new(), HashSet::new());
        for (key, top) in new {
            match was.get(key).map(|was| was - top + scrolled) {
                Some(far) if far.abs() > LEAST => {
                    from.insert(key.clone(), far.clamp(-FAR, FAR));
                }
                Some(_) => {}
                None => {
                    fresh.insert(key.clone());
                }
            }
        }
        let since = (!from.is_empty() || !fresh.is_empty()).then(Instant::now);
        *self = Self { from, fresh, since };
    }

    fn of(&self, key: &str) -> Option<(f32, f32)> {
        let done = self.done();
        let far = self.from.get(key).copied();
        let fresh = self.fresh.contains(key);
        (done < 1. && (far.is_some() || fresh))
            .then(|| (far.unwrap_or_default() * (1. - done), if fresh { done } else { 1. }))
    }

    pub fn at(&self, key: &str) -> (f32, f32) {
        self.of(key).unwrap_or((0., 1.))
    }

    pub fn put(&self, key: &str, row: AnyElement) -> AnyElement {
        match self.of(key) {
            Some((top, shown)) => {
                div().child(div().relative().top(u(top)).opacity(shown).child(row)).into_any_element()
            }
            None => row,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn places(of: &[(&str, f32)]) -> Places {
        of.iter().map(|(key, top)| (key.to_string(), *top)).collect()
    }

    #[test]
    fn rows_start_where_they_were_seen() {
        let mut moves = Moves::default();
        let old = places(&[("a", 0.), ("b", 100.), ("c", 200.)]);
        moves.start(&old, &places(&[("a", 0.), ("new", 100.), ("b", 160.), ("c", 260.)]), 0.);
        assert_eq!((moves.from.get("a"), moves.from.get("b"), moves.from.get("c")), (None, Some(&-60.), Some(&-60.)));
        assert!(moves.fresh.contains("new") && moves.running());
        moves.start(&old, &places(&[("a", 0.), ("b", 160.), ("c", 260.)]), 60.);
        assert!(!moves.from.contains_key("nothing"));
    }

    #[test]
    fn a_list_that_keeps_its_place_in_view_does_not_move() {
        let mut moves = Moves::default();
        moves.start(&places(&[("b", 100.), ("c", 200.)]), &places(&[("b", 160.), ("c", 260.)]), 60.);
        assert!(moves.from.is_empty() && !moves.running());
    }

    #[test]
    fn the_first_rows_are_simply_there() {
        let mut moves = Moves::default();
        moves.start(&Places::new(), &places(&[("a", 0.)]), 0.);
        assert!(!moves.running());
    }

    #[test]
    fn a_far_row_comes_only_from_nearby() {
        let mut moves = Moves::default();
        moves.start(&places(&[("a", 4000.)]), &places(&[("a", 0.)]), 0.);
        assert_eq!(moves.from.get("a"), Some(&FAR));
    }
}
