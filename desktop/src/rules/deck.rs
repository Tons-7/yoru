use std::collections::HashSet;

use crate::server::browse::{Card, Wanted};
use crate::server::library::Shelved;
use crate::server::shows::ListStatus;

pub const SWIPE: f32 = 110.;
pub const FLICK: f32 = 0.6;
const PEEK: f32 = 80.;
pub const WIDE: f32 = 1040.;
pub const TALL: f32 = 600.;
const NARROW: f32 = 440.;
const NARROW_TALL: f32 = 700.;
const SIDE: f32 = 16.;
const GUTTER: f32 = 88.;
const EDGE: f32 = 12.;
pub const HEAD: f32 = 72.;
const FOOT: f32 = 96.;
const FAN_FOOT: f32 = 48.;
const FAN_ROOM: f32 = 110.;
pub const PILE: usize = 4;
const SIZES: [f32; PILE + 1] = [1., 0.92, 0.86, 0.81, 0.77];
const SPREAD: [f32; PILE + 1] = [0., 0.36, 0.64, 0.85, 1.];
const SPREAD_MOST: f32 = 200.;
const PASS: f32 = 4.;
const ARC_LEAST: f32 = 30.;
const FOLDED: f32 = 0.4;
const LEAN_MOST: f32 = 0.7;
const SHORT: i64 = 10;
const LOW: f32 = 560.;
const TWO_SIDES: f32 = 700.;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Source {
    #[default]
    Any,
    ForYou,
    Plan,
}

impl Source {
    pub const ALL: [Self; 3] = [Self::Any, Self::ForYou, Self::Plan];

    pub fn name(self, filtered: bool) -> &'static str {
        match self {
            Self::Any if filtered => "Your filters",
            Self::Any => "Any anime",
            Self::ForYou => "For you",
            Self::Plan => "Plan to watch",
        }
    }

    pub fn icon(self, filtered: bool) -> &'static str {
        match self {
            Self::Any if filtered => "funnel",
            Self::Any => "shuffle",
            Self::ForYou => "sparkles",
            Self::Plan => "bookmark",
        }
    }

    pub fn nothing(self) -> (&'static str, &'static str) {
        match self {
            Self::Any => ("Nothing new matches these filters", "Change a filter, or pick from another pile."),
            Self::ForYou => ("No picks yet", "Watch or score a few shows and Yoru learns what you like."),
            Self::Plan => ("Nothing on your Plan to watch is out", "Add shows to it, or pick from another pile."),
        }
    }
}

pub fn shuffle<T>(items: &mut [T], mut seed: u64) {
    for at in (1..items.len()).rev() {
        seed = (seed ^ (seed >> 12)).wrapping_mul(0x9e37_79b9_7f4a_7c15).wrapping_add(1);
        items.swap(at, ((seed >> 33) as usize) % (at + 1));
    }
}

const FIRST_PAGES: i64 = 20;

#[derive(Clone, Debug, Default)]
pub struct Pages {
    dealt: HashSet<i64>,
    last: Option<i64>,
    pub others: Vec<Card>,
}

impl Pages {
    pub fn pick(&self, seed: u64) -> Option<i64> {
        let last = self.last.unwrap_or(FIRST_PAGES.max(self.dealt.len() as i64 + 1));
        let left: Vec<i64> = (1..=last).filter(|page| !self.dealt.contains(page)).collect();
        left.get((seed % left.len().max(1) as u64) as usize).copied()
    }

    pub fn note(&mut self, page: i64, empty: bool, more: bool) {
        self.dealt.insert(page);
        if empty || !more {
            let ends = if empty { page - 1 } else { page };
            self.last = Some(self.last.map_or(ends, |last| last.min(ends)));
        }
    }
}

fn new_to_you(card: &Card) -> bool {
    matches!(card.list_status, None | Some(ListStatus::Planning))
}

fn is_out(status: Option<&str>) -> bool {
    !matches!(status, Some("NOT_YET_RELEASED" | "CANCELLED"))
}

pub fn dealt(cards: Vec<Card>, seen: &HashSet<i64>, wanted: &Wanted, seed: u64) -> (Vec<Card>, Vec<Card>) {
    let drawn = |card: &Card| card.cover.is_some() || card.cover_large.is_some();
    let out = |card: &Card| !wanted.statuses.is_empty() || is_out(card.status.as_deref());
    let show = |card: &Card| !wanted.formats.is_empty() || card.format.as_deref() != Some("MUSIC");
    let fits = |card: &Card| !seen.contains(&card.id) && drawn(card) && out(card) && show(card);
    let long = |card: &Card| card.duration.is_none_or(|minutes| minutes <= 0 || minutes >= SHORT);
    let first = |card: &Card| new_to_you(card) && (!wanted.formats.is_empty() || long(card));
    let (mut now, mut others): (Vec<Card>, Vec<Card>) = cards.into_iter().filter(fits).partition(first);
    shuffle(&mut now, seed);
    shuffle(&mut others, seed);
    others.sort_by_key(|card| !new_to_you(card));
    (now, others)
}

pub fn planned(shows: &[Shelved], seed: u64) -> Vec<i64> {
    let waits = |show: &&Shelved| show.status == Some(ListStatus::Planning) && is_out(show.airing.as_deref());
    let mut ids: Vec<i64> = shows.iter().filter(waits).map(|show| show.id).collect();
    shuffle(&mut ids, seed);
    ids
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Table {
    pub left: f32,
    pub top: f32,
    pub wide: f32,
    pub tall: f32,
    pub beside: bool,
    pub low: bool,
    pub fans: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Slot {
    pub left: f32,
    pub top: f32,
    pub wide: f32,
    pub tall: f32,
    pub near: f32,
    pub deep: f32,
    pub open: f32,
    pub flip: f32,
    pub seen: f32,
}

impl Table {
    pub fn poster(self) -> f32 {
        (self.tall * 2. / 3.).min(self.wide * 0.4)
    }

    fn seat(self, deep: usize) -> (f32, f32, f32) {
        let deep = deep.min(PILE);
        let wide = self.poster() * SIZES[deep];
        if deep == 0 {
            return (0., wide, self.tall);
        }
        let spread = (self.left - 24.).clamp(0., SPREAD_MOST) * SPREAD[deep];
        (self.wide / 2. + spread - wide / 2., wide, self.tall * SIZES[deep])
    }

    fn arc(self) -> f32 {
        let (first, wide, _) = self.seat(1);
        ((self.poster() + wide) / 4. + PASS - first / 2.).max(ARC_LEAST)
    }

    fn across(self, deep: f32) -> f32 {
        let (from, to) = (self.seat(deep as usize).0, self.seat(deep as usize + 1).0);
        let arc = if deep < 1. { self.arc() * (std::f32::consts::PI * deep).sin() } else { 0. };
        from + (to - from) * deep.fract() + arc
    }

    pub fn lean(self, held: f32) -> f32 {
        let (mut low, mut high) = (0., LEAN_MOST);
        for _ in 0..20 {
            let middle = (low + high) / 2.;
            if self.across(middle) < held.abs() { low = middle } else { high = middle }
        }
        if held == 0. { 0. } else { high * held.signum() }
    }

    pub fn slot(self, from_middle: f32) -> Slot {
        let deep = from_middle.abs();
        let (from, to) = (self.seat(deep as usize), self.seat(deep as usize + 1));
        let open = 1. - (deep / FOLDED).min(1.).powi(2);
        let wide = from.1 + (to.1 - from.1) * deep.fract() + (self.wide - self.poster()) * open;
        let tall = from.2 + (to.2 - from.2) * deep.fract();
        let across = self.across(deep) * from_middle.signum();
        Slot {
            left: self.left + self.wide / 2. + across - wide / 2.,
            top: self.top + (self.tall - tall) / 2.,
            wide,
            tall,
            near: (1. - deep).max(0.),
            deep,
            open,
            flip: ((1. - deep) / (1. - FOLDED)).clamp(0., 1.),
            seen: (PILE as f32 + 1. - deep).clamp(0., 1.),
        }
    }
}

pub fn told(synopsis: &str) -> String {
    let mut text = synopsis.to_string();
    while let Some(from) = text.find("(Source") {
        let Some(long) = text[from..].find(')') else { break };
        text.replace_range(from..=from + long, "");
    }
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub fn table(wide: f32, tall: f32) -> Table {
    let low = tall < LOW && wide >= TWO_SIDES;
    let beside = wide >= TWO_SIDES;
    let (most_wide, most_tall) = if beside { (WIDE, TALL) } else { (NARROW, NARROW_TALL) };
    let side = if low { GUTTER } else { SIDE };
    let own_wide = (wide - 2. * side).min(most_wide);
    if low {
        let own_tall = (tall - 2. * SIDE - 12.).min(most_tall);
        let left = (wide - own_wide) / 2.;
        return Table { left, top: SIDE, wide: own_wide, tall: own_tall, beside, low, fans: false };
    }
    let fans = beside && (wide - own_wide) / 2. >= FAN_ROOM;
    let foot = if fans { FAN_FOOT } else { FOOT };
    let own_tall = (tall - EDGE - HEAD - foot).min(most_tall);
    let below = if fans { 0. } else { foot };
    let top = HEAD + ((tall - HEAD - own_tall - below) / 2.).max(EDGE);
    Table { left: (wide - own_wide) / 2., top, wide: own_wide, tall: own_tall, beside, low, fans }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Thrown {
    Next(bool),
    Back,
    Stays,
}

pub fn thrown(across: f32, speed: f32, has_back: bool) -> Thrown {
    let gone = across.abs() > SWIPE || speed.abs() > FLICK && across.abs() > 12. && speed.signum() == across.signum();
    match (gone, across > 0.) {
        (false, _) => Thrown::Stays,
        (true, true) if has_back => Thrown::Back,
        (true, right) => Thrown::Next(right),
    }
}

pub fn peek(across: f32) -> f32 {
    (across.abs() / PEEK).min(1.)
}

pub fn turned(part: f32) -> (f32, bool) {
    let around = (std::f32::consts::PI * part.clamp(0., 1.)).cos();
    (around.abs().max(0.02), part < 0.5)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn card(id: i64, status: &str, mine: Option<ListStatus>) -> Card {
        Card { id, cover: Some("c".into()), status: Some(status.into()), list_status: mine, ..Card::default() }
    }

    fn ids(cards: &[Card]) -> Vec<i64> {
        let mut ids: Vec<i64> = cards.iter().map(|card| card.id).collect();
        ids.sort_unstable();
        ids
    }

    #[test]
    fn a_deal_leaves_out_what_was_seen_or_watched() {
        let cards = || {
            vec![
                card(1, "FINISHED", None),
                card(2, "FINISHED", Some(ListStatus::Completed)),
                card(3, "NOT_YET_RELEASED", None),
                card(4, "RELEASING", Some(ListStatus::Planning)),
                card(5, "FINISHED", None),
                Card { id: 6, ..Card::default() },
            ]
        };
        let seen = HashSet::from([5]);
        let any = Wanted::default();
        let coming = Wanted { statuses: vec!["NOT_YET_RELEASED".into()], ..Wanted::default() };
        let (now, others) = dealt(cards(), &seen, &any, 7);
        assert_eq!((ids(&now), ids(&others)), (vec![1, 4], vec![2]));
        assert_eq!(ids(&dealt(cards(), &seen, &coming, 7).0), [1, 3, 4]);
        let all_watched = vec![card(2, "FINISHED", Some(ListStatus::Completed))];
        let (now, others) = dealt(all_watched, &seen, &any, 7);
        assert_eq!((ids(&now), ids(&others)), (vec![], vec![2]));
        let (now, others) = dealt(vec![card(3, "NOT_YET_RELEASED", None)], &seen, &any, 7);
        assert!(now.is_empty() && others.is_empty());
    }

    #[test]
    fn music_videos_come_only_when_asked_for() {
        let clip = || vec![Card { format: Some("MUSIC".into()), ..card(1, "FINISHED", None) }];
        let music = Wanted { formats: vec!["MUSIC".into()], ..Wanted::default() };
        let (now, others) = dealt(clip(), &HashSet::new(), &Wanted::default(), 7);
        assert!(now.is_empty() && others.is_empty());
        assert_eq!(dealt(clip(), &HashSet::new(), &music, 7).0.len(), 1);
    }

    #[test]
    fn a_card_leaves_the_pile_before_it_comes_over_the_last_one() {
        for (wide, tall) in [(1360., 860.), (1707., 1067.), (2560., 1600.)] {
            let table = table(wide, tall);
            assert!(table.fans);
            let (gone, comes) = (table.slot(-0.5), table.slot(0.5));
            assert!(comes.left - gone.left - gone.wide >= 0., "{wide}");
            let middle = table.slot(0.);
            assert_eq!((middle.left, middle.top, middle.wide, middle.near), (table.left, table.top, table.wide, 1.));
        }
    }

    #[test]
    fn a_card_is_turned_over_before_it_unfolds() {
        let table = table(1707., 1067.);
        for step in 0..=20 {
            let slot = table.slot(step as f32 / 20.);
            assert!(slot.open == 0. || slot.flip == 1., "{step}");
        }
        assert_eq!((table.slot(0.).open, table.slot(1.).flip), (1., 0.));
    }

    #[test]
    fn a_minute_long_advert_is_no_surprise() {
        let long = |id, minutes| Card { duration: Some(minutes), ..card(id, "FINISHED", None) };
        let any = Wanted::default();
        let (now, others) = dealt(vec![long(1, 1), long(2, 24), long(3, 0)], &HashSet::new(), &any, 7);
        assert_eq!((ids(&now), ids(&others)), (vec![2, 3], vec![1]));
    }

    #[test]
    fn every_card_of_the_pile_looks_out_from_under_the_one_before() {
        for (wide, tall) in [(1360., 860.), (1707., 1067.), (2560., 1600.)] {
            let table = table(wide, tall);
            let right = |deep: usize| table.slot(deep as f32).left + table.slot(deep as f32).wide;
            for deep in 1..=PILE {
                let card = table.slot(deep as f32);
                assert!(right(deep) - right(deep - 1) > 15., "{wide} {deep}");
                assert!(card.left < right(0) && right(deep) < wide, "{wide} {deep}");
            }
            assert_eq!((table.slot(PILE as f32).seen, table.slot(PILE as f32 + 1.).seen), (1., 0.));
        }
    }

    #[test]
    fn a_held_card_stays_under_the_pointer() {
        let table = table(1707., 1067.);
        for held in [-300., -110., -12., 0., 40., 250.] {
            let slot = table.slot(table.lean(held));
            let middle = slot.left + slot.wide / 2. - table.left - table.wide / 2.;
            assert!((middle - held).abs() < 1., "{held} {middle}");
        }
        assert!(table.lean(-5000.) >= -1.);
    }

    #[test]
    fn the_choices_stand_right_above_the_card() {
        for (wide, tall) in [(1360., 860.), (1707., 1067.), (2560., 1600.)] {
            let table = table(wide, tall);
            let (above, below) = (table.top - HEAD, tall - table.top - table.tall);
            assert!((above - below).abs() < 1., "{wide}");
        }
    }

    #[test]
    fn a_description_leaves_out_where_it_came_from() {
        assert_eq!(told("One. (Source: Crunchyroll) Note: two."), "One. Note: two.");
        assert_eq!(told("One (Source: x"), "One (Source: x");
    }

    #[test]
    fn a_shuffle_keeps_every_card_and_moves_them() {
        let mut cards: Vec<i64> = (0..40).collect();
        shuffle(&mut cards, 99);
        assert_ne!(cards, (0..40).collect::<Vec<_>>());
        cards.sort_unstable();
        assert_eq!(cards, (0..40).collect::<Vec<_>>());
        shuffle::<i64>(&mut [], 1);
    }

    #[test]
    fn every_page_is_dealt_once_before_the_deck_ends() {
        let mut pages = Pages::default();
        assert_eq!((pages.pick(0), pages.pick(19)), (Some(1), Some(20)));
        pages.note(20, true, false);
        pages.note(4, true, false);
        let mut dealt = Vec::new();
        while let Some(page) = pages.pick(7) {
            pages.note(page, page > 2, page < 2);
            dealt.push(page);
        }
        assert!(dealt.contains(&1) && dealt.contains(&2) && dealt.len() <= 3, "{dealt:?}");
    }

    #[test]
    fn only_what_is_out_comes_from_the_plan() {
        let show = |id, status, airing: &str| Shelved {
            id,
            status: Some(status),
            airing: Some(airing.into()),
            ..Shelved::default()
        };
        let shows = [
            show(1, ListStatus::Planning, "FINISHED"),
            show(2, ListStatus::Planning, "NOT_YET_RELEASED"),
            show(3, ListStatus::Current, "FINISHED"),
        ];
        assert_eq!(planned(&shows, 3), [1]);
    }

    #[test]
    fn a_throw_needs_distance_or_speed() {
        assert_eq!(thrown(-40., 0.1, true), Thrown::Stays);
        assert_eq!(thrown(-130., 0., true), Thrown::Next(false));
        assert_eq!(thrown(-40., -0.9, true), Thrown::Next(false));
        assert_eq!(thrown(-40., 0.9, true), Thrown::Stays);
        assert_eq!(thrown(130., 0., true), Thrown::Back);
        assert_eq!(thrown(130., 0., false), Thrown::Next(true));
    }

    #[test]
    fn the_table_fits_every_window() {
        for (wide, tall) in [(1707., 1067.), (900., 700.), (2560., 1600.), (393., 805.), (873., 393.), (640., 800.)] {
            let table = table(wide, tall);
            assert!(table.left >= SIDE && table.left + table.wide <= wide - SIDE, "{wide}x{tall}");
            assert!(table.top > 0. && table.top + table.tall < tall, "{wide}x{tall}");
            assert!(table.tall >= 340., "{wide}x{tall}");
        }
        assert!(!table(393., 805.).beside && table(873., 393.).low);
        assert!(table(1360., 860.).fans && !table(900., 700.).fans && !table(873., 393.).fans);
    }

    #[test]
    fn a_card_shows_its_back_first() {
        assert_eq!(turned(0.), (1., true));
        assert!(turned(0.49).1 && !turned(0.51).1 && turned(0.5).0 < 0.03);
        assert_eq!(turned(1.), (1., false));
        assert_eq!((peek(0.), peek(40.), peek(-40.)), (0., 0.5, 0.5));
        assert_eq!((peek(SWIPE), turned(peek(-SWIPE)).1), (1., false));
    }
}
