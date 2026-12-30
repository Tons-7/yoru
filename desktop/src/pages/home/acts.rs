use gpui::{App, Window};

use crate::actions::{self, Action, Episode, In, Thing};
use crate::server::library::Next;

pub fn remove_show(next: &Next, window: &mut Window, cx: &mut App) {
    actions::run(Action::Remove, &Episode::queued(next).into(), window, cx);
}

pub fn remove_episode(next: &Next, window: &mut Window, cx: &mut App) {
    let one = Episode { place: In::Airing, ..Episode::queued(next) };
    actions::run(Action::UpNext, &Thing::from(one), window, cx);
}
