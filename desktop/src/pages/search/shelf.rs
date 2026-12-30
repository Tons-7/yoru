use std::sync::Arc;

use gpui::prelude::*;
use gpui::{App, Context, Entity, Global, Subscription};

use crate::rules::finding::Finder;
use crate::server::library::Shelved;
use crate::state::fetching::WholeLibrary;
use crate::state::store::{self, Watch};

pub struct Shelf {
    list: Watch<WholeLibrary>,
    shows: Arc<Vec<Shelved>>,
    finder: Finder,
    _own: Subscription,
}

struct Held(Entity<Shelf>);

impl Global for Held {}

pub fn shelf(cx: &mut App) -> Entity<Shelf> {
    if let Some(held) = cx.try_global::<Held>() {
        return held.0.clone();
    }
    let shelf = cx.new(|cx| {
        let own = cx.observe_self(|shelf: &mut Shelf, cx| shelf.learn(cx));
        let mut shelf =
            Shelf { list: store::watch(WholeLibrary, cx), shows: Arc::default(), finder: Finder::default(), _own: own };
        shelf.learn(cx);
        shelf
    });
    cx.set_global(Held(shelf.clone()));
    shelf
}

impl Shelf {
    fn learn(&mut self, cx: &mut Context<Self>) {
        let Some(shows) = self.list.data(cx) else {
            return;
        };
        if !Arc::ptr_eq(&shows, &self.shows) {
            self.finder = Finder::of(&shows);
            self.shows = shows;
        }
    }

    pub fn rest(&self, rests: bool, cx: &mut App) {
        self.list.hold(rests, cx);
    }

    pub fn ready(&self, cx: &App) -> bool {
        self.list.data(cx).is_some()
    }

    pub fn find(&self, typed: &str, most: usize) -> Vec<Shelved> {
        self.finder.find(typed, most).into_iter().filter_map(|(at, _)| self.shows.get(at).cloned()).collect()
    }

    pub fn show(&self, id: i64) -> Option<&Shelved> {
        self.shows.iter().find(|show| show.id == id)
    }
}
