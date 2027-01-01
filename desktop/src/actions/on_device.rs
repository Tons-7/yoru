use gpui::{App, SharedString, Window};

use super::{Episode, Thing};
use crate::nav;
use crate::parts::menu::Item;
use crate::state::places::{Downloads, Place};
use crate::state::saved::{self, State};
use crate::state::undo;

pub fn open_list(window: &mut Window, cx: &mut App) {
    nav::open(Place::Downloads(Downloads { this_device: true, free_up: false }), window, cx);
}

pub fn items(thing: &Thing, cx: &App) -> Vec<Item> {
    let Thing::Episode(it) = thing else { return Vec::new() };
    let is_saved = || matches!(saved::state((it.show.id, it.number), cx), Some(State::Saved));
    if !saved::takes_more(cx) && !is_saved() {
        return Vec::new();
    }
    vec![item(it, cx)]
}

fn item(it: &Episode, cx: &App) -> Item {
    let key = (it.show.id, it.number);
    let (title, shown, film) = (it.show.title.clone(), it.shown, it.show.film());
    match saved::state(key, cx) {
        None => {
            let off = (!it.out).then(|| SharedString::from("Not out yet"));
            Item::run("Save to this device", move |_, cx| {
                saved::save(key.0, &title, &[key.1], cx);
                undo::say(saving_words(&title, shown, film), cx);
            })
            .icon("save")
            .off(off)
        }
        Some(State::Saved) => Item::run("On this device", open_list).icon("circle-check"),
        Some(State::Saving(words)) => Item::run("Saving to this device", open_list).icon("save").note(words),
        Some(State::Failed(words)) => {
            Item::run("Try saving again", move |_, cx| saved::again(key, cx)).icon("rotate-cw").note(words)
        }
    }
}

fn saving_words(title: &str, shown: i64, film: bool) -> String {
    if film { format!("Saving {title} to this device") } else { format!("Saving episode {shown} to this device") }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_film_is_named_and_an_episode_is_counted() {
        assert_eq!(saving_words("Your Name", 1, true), "Saving Your Name to this device");
        assert_eq!(saving_words("Show", 7, false), "Saving episode 7 to this device");
    }
}
