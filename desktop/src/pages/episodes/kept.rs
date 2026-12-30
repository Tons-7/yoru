use std::collections::BTreeSet;

use gpui::{App, Global};

use crate::pages::settings::own;

const NO_FILLER: &str = "yoru.episodes.nofiller";
const NEWEST: &str = "yoru.episodes.newest";
const MOST: usize = 800;

#[derive(Default)]
struct Revealed(BTreeSet<(i64, i64)>);

impl Global for Revealed {}

pub fn start(cx: &mut App) {
    own::install(cx);
}

fn find(kept: &str, show: i64) -> Option<bool> {
    kept.split(',').find_map(|part| {
        let (id, on) = part.split_once('=')?;
        (id.parse() == Ok(show)).then_some(on == "1")
    })
}

fn with(kept: &str, show: i64, on: Option<bool>) -> String {
    let own = format!("{show}=");
    let others: Vec<&str> = kept.split(',').filter(|part| !part.is_empty() && !part.starts_with(&own)).collect();
    let new = on.map(|on| format!("{show}={}", u8::from(on)));
    let first = others.len().saturating_sub(MOST - 1);
    others[first..].iter().map(|part| part.to_string()).chain(new).collect::<Vec<_>>().join(",")
}

fn keep(key: &str, show: i64, on: Option<bool>, cx: &mut App) {
    own::install(cx);
    let next = with(&own::get(key, cx), show, on);
    if let Err(words) = own::set(key, &next, cx) {
        crate::state::undo::warn(words, None, cx);
    }
}

pub fn no_filler(show: i64, cx: &App) -> Option<bool> {
    find(&own::get(NO_FILLER, cx), show)
}

pub fn keep_no_filler(show: i64, on: Option<bool>, cx: &mut App) {
    keep(NO_FILLER, show, on, cx);
}

pub fn newest(show: i64, cx: &App) -> bool {
    find(&own::get(NEWEST, cx), show).unwrap_or(false)
}

pub fn keep_newest(show: i64, on: bool, cx: &mut App) {
    keep(NEWEST, show, on.then_some(true), cx);
}

pub fn is_revealed(show: i64, episode: i64, cx: &App) -> bool {
    cx.try_global::<Revealed>().is_some_and(|revealed| revealed.0.contains(&(show, episode)))
}

pub fn revealed(show: i64, cx: &App) -> BTreeSet<i64> {
    let own = |revealed: &Revealed| {
        revealed.0.range((show, i64::MIN)..=(show, i64::MAX)).map(|(_, number)| *number).collect()
    };
    cx.try_global::<Revealed>().map(own).unwrap_or_default()
}

pub fn reveal(show: i64, episode: i64, on: bool, cx: &mut App) {
    let revealed = &mut cx.default_global::<Revealed>().0;
    if on {
        revealed.insert((show, episode));
    } else {
        revealed.remove(&(show, episode));
    }
    cx.refresh_windows();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_show_keeps_its_own_choice() {
        let kept = with(&with("", 21, Some(true)), 235, Some(false));
        assert_eq!((find(&kept, 21), find(&kept, 235), find(&kept, 1)), (Some(true), Some(false), None));
        let turned = with(&kept, 21, Some(false));
        assert_eq!((turned.as_str(), find(&turned, 21)), ("235=0,21=0", Some(false)));
        assert_eq!(with(&turned, 21, None), "235=0");
        assert_eq!(find("nonsense,=,21=1", 21), Some(true));
    }

    #[test]
    fn the_oldest_choices_make_room() {
        let kept = (0..2000).fold(String::new(), |kept, show| with(&kept, show, Some(true)));
        assert_eq!((kept.split(',').count(), find(&kept, 0), find(&kept, 1999)), (MOST, None, Some(true)));
        assert!(kept.len() < 1 << 14);
    }
}
