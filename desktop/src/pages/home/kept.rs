use gpui::{App, Global};

use crate::pages::settings::own;
use crate::rules::home::Layout;
use crate::server::live::Stale;
use crate::server::settings::Prefs;
use crate::state::fetching::PrefsOf;
use crate::state::store::{Change, known};
use crate::state::undo;

const ORDER: &str = "home.order";
const FOLDED: &str = "home.folded";
const HIDDEN: &str = "home.hidden";
const LINE: &str = "home-layout";
const OWN_ORDER: &str = "yoru.home.order";
const OWN_FOLDED: &str = "yoru.home.folded";
const LAST_HIDDEN: &str = "yoru.home.hidden";
const STILL: &str = "yoru.home.still";

#[derive(Default)]
struct Kept {
    prepared: Option<(i64, i64)>,
}

impl Global for Kept {}

pub fn layout(prefs: Option<&Prefs>, cx: &App) -> Layout {
    let saved = |key: &str| prefs.map(|prefs| prefs.word(key).to_string());
    let here = |key: &str| Some(own::get(key, cx)).filter(|value| !value.is_empty());
    let order = here(OWN_ORDER).or_else(|| saved(ORDER));
    let folded = here(OWN_FOLDED).or_else(|| saved(FOLDED));
    let hidden = hidden_rows(saved(HIDDEN), here(LAST_HIDDEN));
    Layout::read(order.as_deref(), folded.as_deref(), hidden.as_deref())
}

fn hidden_rows(saved: Option<String>, last: Option<String>) -> Option<String> {
    saved.or(last)
}

pub fn remember(prefs: &Prefs, cx: &mut App) {
    if let Err(words) = own::set(LAST_HIDDEN, prefs.word(HIDDEN), cx) {
        eprintln!("hidden rows: {words}");
    }
}

pub fn change(act: impl FnOnce(&mut Layout), cx: &mut App) -> bool {
    let Some(prefs) = known(&PrefsOf(0), cx) else { return false };
    let before = layout(Some(&prefs), cx);
    let mut after = before.clone();
    act(&mut after);
    if after.order != before.order {
        save_here(ORDER, OWN_ORDER, after.saved_order().unwrap_or_else(|| "[]".into()), cx);
    }
    if after.saved_folds() != before.saved_folds() {
        save_here(FOLDED, OWN_FOLDED, after.saved_folds(), cx);
    }
    if after.saved_hidden() != before.saved_hidden() {
        save_hidden(after.saved_hidden(), cx);
    }
    after != before
}

fn write(key: &'static str, value: String) -> Change<()> {
    let shown = value.clone();
    Change::new(move |yoru| yoru.set_pref(0, key, &value))
        .show::<PrefsOf>(move |ask, prefs| {
            if ask.0 == 0 {
                prefs.effective.insert(key.into(), shown.clone());
            }
        })
        .in_line(LINE)
        .makes_old(Stale::after_pref(key, 0))
}

fn keep(key: &str, value: &str, cx: &mut App) {
    if let Err(words) = own::set(key, value, cx) {
        undo::warn(words, None, cx);
    }
}

fn save_here(key: &'static str, own_key: &'static str, value: String, cx: &mut App) {
    keep(own_key, &value, cx);
    write(key, value.clone())
        .then(move |_, cx| {
            if own::get(own_key, cx) == value {
                keep(own_key, "", cx);
            }
        })
        .otherwise(|_, _| {})
        .send(cx);
}

pub fn share(cx: &mut App) {
    for (key, own_key) in [(ORDER, OWN_ORDER), (FOLDED, OWN_FOLDED)] {
        let value = own::get(own_key, cx);
        if !value.is_empty() {
            save_here(key, own_key, value, cx);
        }
    }
}

fn save_hidden(hidden: String, cx: &mut App) {
    let again = hidden.clone();
    write(HIDDEN, hidden)
        .otherwise(move |fault, cx| {
            let again = again.clone();
            undo::withdraw(super::MOVED, cx);
            let words = format!("Couldn't save which rows are on. {}", fault.words);
            undo::warn(words, Some(Box::new(move |cx: &mut App| save_hidden(again, cx))), cx);
        })
        .send(cx);
}

pub fn still(cx: &mut App) -> bool {
    own::install(cx);
    own::get(STILL, cx) == "1"
}

pub fn keep_still(still: bool, cx: &mut App) {
    keep(STILL, if still { "1" } else { "" }, cx);
}

pub fn prepares(show: i64, episode: i64, cx: &mut App) -> bool {
    cx.default_global::<Kept>().prepared.replace((show, episode)) != Some((show, episode))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_hidden_last_time_count_only_until_the_settings_are_read() {
        let last = || Some(r#"["trending"]"#.to_string());
        assert_eq!(hidden_rows(None, last()), last());
        assert_eq!(hidden_rows(Some(String::new()), last()), Some(String::new()));
        assert_eq!(hidden_rows(None, None), None);
    }
}
