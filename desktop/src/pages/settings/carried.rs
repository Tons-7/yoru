use std::collections::BTreeMap;

use gpui::{App, AppContext as _};
use serde_json::Value;

use super::own;
use crate::pages::home;
use crate::state::{store, undo};

const DONE: &str = "yoru.carried";
const ORDER: &str = "yoru.home.order";
const FOLDED: &str = "yoru.home.folded";
const OVERLAY: &str = "yoru.together.overlay";
const SHARPER: &str = "yoru.anime4k";
const PLAYER: &str = "yoru.player";
const SOUND: [(&str, &str); 4] = [
    ("volume", "yoru.player.volume"),
    ("muted", "yoru.player.muted"),
    ("rate", "yoru.player.rate"),
    ("subScale", "yoru.player.subScale"),
];
const PER_SHOW: [&str; 2] = ["yoru.episodes.newest", "yoru.episodes.nofiller"];
const MOST_SHOWS: usize = 800;

const IN_A_BROWSER: &str =
    "Shortcuts, volume and subtitle size you chose in a browser stay in that browser. Choose them again in Yoru.";
const UNREADABLE: &str =
    "What your old Yoru window kept couldn't be read, so shortcuts, volume and subtitle size start fresh.";

type Values = BTreeMap<String, String>;

fn translated(old: &Values) -> Values {
    let mut new = Values::new();
    for (key, value) in old.iter().filter(|(_, value)| !value.is_empty()) {
        let value = match (key.as_str(), value.as_str()) {
            (PLAYER, _) | (own::ALERTS, "1") => continue,
            (key, _) if PER_SHOW.iter().any(|whole| key.starts_with(whole)) => continue,
            (SHARPER, "on") => "full",
            (OVERLAY, "off") => "false",
            (OVERLAY, _) => "true",
            (_, value) => value,
        };
        new.insert(key.clone(), value.into());
    }
    let player: Value = old.get(PLAYER).and_then(|text| serde_json::from_str(text).ok()).unwrap_or_default();
    for (name, key) in SOUND {
        let word = match &player[name] {
            Value::Number(number) => number.as_f64().map(|number| number.to_string()),
            Value::Bool(on) => Some(on.to_string()),
            _ => None,
        };
        new.extend(word.map(|word| (key.to_string(), word)));
    }
    for whole in PER_SHOW {
        let shows = old.iter().filter_map(|(key, value)| {
            let show: i64 = key.strip_prefix(whole)?.strip_prefix('.')?.parse().ok()?;
            ["0", "1"].contains(&value.as_str()).then(|| (show, format!("{show}={value}")))
        });
        let shows: BTreeMap<i64, String> = shows.take(MOST_SHOWS).collect();
        if !shows.is_empty() {
            new.insert(whole.into(), shows.into_values().collect::<Vec<_>>().join(","));
        }
    }
    new
}

fn named(kept: &[String]) -> Option<String> {
    let has = |key: &str| kept.iter().any(|known| known == key);
    let parts: Vec<&str> = [
        (has(own::KEYS), "shortcuts"),
        (has(SOUND[0].1), "volume"),
        (has(SOUND[3].1), "subtitle size"),
        (has(ORDER), "Home order"),
    ]
    .into_iter()
    .filter_map(|(here, name)| here.then_some(name))
    .collect();
    let (last, others) = parts.split_last()?;
    let list = if others.is_empty() { last.to_string() } else { format!("{} and {last}", others.join(", ")) };
    Some(format!("Yoru took your {list} over from its old window."))
}

fn saved(list: &str) -> bool {
    !["", "[]"].contains(&list.trim())
}

fn take(old: &Values, home_saved: bool, cx: &mut App) -> Vec<String> {
    let mut kept = Vec::new();
    for (key, value) in translated(old) {
        let homes = [ORDER, FOLDED].contains(&key.as_str());
        if !own::get(&key, cx).is_empty() || homes && home_saved {
            continue;
        }
        if own::set(&key, &value, cx).is_ok() {
            kept.push(key);
        }
    }
    if kept.iter().any(|key| key == ORDER || key == FOLDED) {
        home::share_layout(cx);
    }
    kept
}

pub fn from_the_old_window(cx: &mut App) {
    own::install(cx);
    if !own::get(DONE, cx).is_empty() {
        return;
    }
    let yoru = store::here(cx).read(cx).yoru().clone();
    let asked = cx.background_spawn(async move {
        let old = yoru.old_window()?;
        let prefs = yoru.prefs(0)?;
        let home_saved = saved(prefs.word("home.order")) || saved(prefs.word("home.folded"));
        Ok::<_, crate::server::Fault>((old, home_saved, !yoru.updated_since()?.updated_from.is_empty()))
    });
    cx.spawn(async move |cx| {
        let Ok((old, home_saved, updated)) = asked.await else { return };
        cx.update(|cx| {
            if !own::get(DONE, cx).is_empty() || own::set(DONE, "1", cx).is_err() {
                return;
            }
            let kept = take(&old.values, home_saved, cx);
            if let Some(words) = named(&kept) {
                undo::say(words, cx);
            } else if old.problem {
                undo::warn(UNREADABLE, None, cx);
            } else if old.values.is_empty() && updated {
                undo::say(IN_A_BROWSER, cx);
            }
        });
    })
    .detach();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn values(list: &[(&str, &str)]) -> Values {
        list.iter().map(|(key, value)| (key.to_string(), value.to_string())).collect()
    }

    #[test]
    fn the_old_windows_choices_are_put_in_the_apps_words() {
        let old = values(&[
            ("yoru.player", r#"{"volume":0.2,"muted":false,"rate":1,"subScale":1.15,"other":"x"}"#),
            ("yoru.keys", r#"{"keys":{"play":"p"},"scope":"page"}"#),
            ("yoru.anime4k", "on"),
            ("yoru.together.overlay", "off"),
            ("yoru.notify.desktop", "1"),
            ("yoru.episodes.newest.21", "1"),
            ("yoru.episodes.nofiller.21", "0"),
            ("yoru.episodes.nofiller.5", "1"),
            ("yoru.episodes.nofiller.x", "1"),
            ("yoru.library.layout", ""),
        ]);
        let new = values(&[
            ("yoru.player.volume", "0.2"),
            ("yoru.player.muted", "false"),
            ("yoru.player.rate", "1"),
            ("yoru.player.subScale", "1.15"),
            ("yoru.keys", r#"{"keys":{"play":"p"},"scope":"page"}"#),
            ("yoru.anime4k", "full"),
            ("yoru.together.overlay", "false"),
            ("yoru.episodes.newest", "21=1"),
            ("yoru.episodes.nofiller", "5=1,21=0"),
        ]);
        assert_eq!(translated(&old), new);
        assert_eq!(translated(&values(&[("yoru.notify.desktop", "0")])), values(&[("yoru.notify.desktop", "0")]));
        assert!(translated(&values(&[("yoru.player", "broken")])).is_empty());
    }

    #[test]
    fn an_empty_list_from_the_server_is_not_a_saved_home() {
        assert!(!saved("") && !saved("[]"));
        assert!(saved(r#"["today"]"#));
    }

    #[test]
    fn what_came_along_is_named() {
        let kept = |keys: &[&str]| named(&keys.iter().map(|key| key.to_string()).collect::<Vec<_>>());
        assert_eq!(kept(&["yoru.mini.corner"]), None);
        assert_eq!(kept(&["yoru.keys"]).unwrap(), "Yoru took your shortcuts over from its old window.");
        assert_eq!(
            kept(&["yoru.home.order", "yoru.keys", "yoru.player.volume"]).unwrap(),
            "Yoru took your shortcuts, volume and Home order over from its old window."
        );
    }
}
