use gpui::App;

use crate::pages::settings::own;
use crate::rules::search::{forget, link_in, long_enough, read_recent, remember};

const KEY: &str = "yoru.search.recent";

pub fn list(cx: &App) -> Vec<String> {
    read_recent(Some(own::get(KEY, cx).as_str()).filter(|text| !text.is_empty()))
}

fn save(recent: &[String], cx: &mut App) {
    let text = if recent.is_empty() { String::new() } else { serde_json::json!(recent).to_string() };
    if let Err(words) = own::set(KEY, &text, cx) {
        eprintln!("recent searches: {words}");
    }
}

pub fn keep(text: &str, cx: &mut App) {
    if long_enough(text) && link_in(text).is_none() {
        let list = remember(&list(cx), text);
        save(&list, cx);
    }
}

pub fn drop_one(text: &str, cx: &mut App) {
    let list = forget(&list(cx), text);
    save(&list, cx);
}

pub fn drop_all(cx: &mut App) {
    save(&[], cx);
}
