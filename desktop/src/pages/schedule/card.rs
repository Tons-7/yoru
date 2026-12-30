use gpui::prelude::*;
use gpui::{AnyElement, App, ClickEvent, Hsla, Keystroke, SharedString, Window, div};

use crate::actions::{self, Episode, Show, Thing, about};
use crate::look::{Look, Words, u};
use crate::nav;
use crate::parts::Space;
use crate::parts::card::{self, wide_card, wide_height};
use crate::rules::home::released;
use crate::rules::library::play_label;
use crate::rules::schedule::{Clock, ShowRelease, Tone};
use crate::server::schedule::Aired;
use crate::state::places::{Place, Watch};

const STATE: f32 = 20.;
const LEAST: f32 = 224.;
const MOST: usize = 7;
const GAP: f32 = 16.;

#[derive(Clone)]
pub struct Card {
    pub id: i64,
    thing: Thing,
    title: SharedString,
    line: SharedString,
    badge: Option<SharedString>,
    play: i64,
    words: SharedString,
    place: Option<f32>,
    seen: bool,
    state: Option<(SharedString, Tone)>,
    image: Option<SharedString>,
    large: Option<SharedString>,
    colour: Option<SharedString>,
}

pub fn shared(text: Option<&String>) -> Option<SharedString> {
    text.filter(|text| !text.is_empty()).map(|text| text.clone().into())
}

pub fn ink(tone: Tone, look: &Look) -> Hsla {
    match tone {
        Tone::Plain => look.muted,
        Tone::Done => look.good,
        Tone::Ready => look.air,
        Tone::Wait => look.muted,
        Tone::Late => look.wait,
        Tone::Next => look.accent_text,
    }
}

pub fn wide(space: Space) -> (usize, f32, f32) {
    let columns = space.columns(LEAST, GAP).min(MOST);
    let width = space.column(columns, GAP);
    (columns, width, wide_height(width) + STATE)
}

pub fn art(item: &Aired) -> (Option<SharedString>, Option<SharedString>) {
    let banner = item.show.as_ref().and_then(|show| shared(show.banner.as_ref()));
    let large = if banner.is_none() { shared(item.cover_large.as_ref()) } else { None };
    (banner.or_else(|| shared(item.cover.as_ref())), large)
}

pub fn go(show: i64) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
    move |event, window, cx| {
        nav::open_as(Place::Show(show), nav::how(event, cx), window, cx);
    }
}

pub fn open_by_key(show: i64, press: &Keystroke, window: &mut Window, cx: &mut App) -> bool {
    let plain = !press.modifiers.modified();
    if press.key != "enter" || !(plain || press.modifiers.secondary(cx)) {
        return false;
    }
    let how = match (plain, press.modifiers.shift) {
        (true, _) => crate::state::tabs::How::Here,
        (_, true) => crate::state::tabs::How::Front,
        _ => crate::state::tabs::How::Behind,
    };
    nav::open_as(Place::Show(show), how, window, cx);
    true
}

impl Card {
    pub fn of(show: &ShowRelease, queued: &[i64], clock: &Clock) -> Self {
        let told = released(show.first, &show.episodes, queued, clock);
        let item = told.play;
        let (image, large) = art(item);
        Self {
            id: item.anime_id,
            title: item.title.clone().into(),
            line: told.line.clone().into(),
            badge: told.badge.clone().map(Into::into),
            play: item.episode,
            words: play_label(item.episode, told.started, told.film).into(),
            place: (told.percent > 0.).then_some((told.percent / 100.) as f32),
            seen: told.watched(),
            state: told.state.as_ref().map(|state| (state.text().into(), state.tone)),
            image,
            large,
            colour: shared(item.colour.as_ref()),
            thing: Episode::released(&told).into(),
        }
    }

    pub fn key(&self, press: &Keystroke, window: &mut Window, cx: &mut App) -> bool {
        let plain = !press.modifiers.modified();
        if plain && matches!(press.key.as_str(), "enter" | "p") {
            nav::play(Watch::new(self.id, self.play), window, cx);
            return true;
        }
        if press.key == "a" && plain {
            return alert_by_key(&self.thing, press, window, cx);
        }
        actions::key(&self.thing, press, window, cx)
    }

    pub fn draw(&self, name: SharedString, width: f32, current: bool, look: &Look) -> AnyElement {
        let (show, episode, thing) = (self.id, self.play, self.thing.clone());
        let mut card = wide_card(name, self.title.clone(), width)
            .line(self.line.clone())
            .image(self.image.clone())
            .large(self.large.clone())
            .colour(self.colour.clone())
            .place(self.place)
            .seen(self.seen)
            .current(current)
            .on_open(go(show))
            .on_aside(go(show))
            .play(self.words.clone(), move |_, window, cx| nav::play(Watch::new(show, episode), window, cx))
            .menu(move |window, cx| actions::menu_for(&thing, window, cx));
        if let Some(badge) = self.badge.clone() {
            card = card.badge(badge, card::Tone::Plain);
        }
        if let Some((words, tone)) = self.state.clone() {
            card = card.under(div().pt(u(2.)).small_words().text_color(ink(tone, look)).truncate().child(words));
        }
        about(self.thing.clone(), card).into_any_element()
    }
}

pub fn alert_by_key(thing: &Thing, press: &Keystroke, window: &mut Window, cx: &mut App) -> bool {
    let Thing::Episode(episode) = thing else { return false };
    let show: Show = episode.show.clone();
    actions::key(&show.into(), press, window, cx)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_cards_fill_the_width() {
        let columns = |width: f32| wide(Space::new(width, 860.)).0;
        assert_eq!([900., 1360., 1920., 2560.].map(columns), [3, 5, 7, 7]);
    }

    #[test]
    fn the_picture_plays_the_first_unseen_one() {
        let clock = Clock { now_millis: 1_798_545_600_000, zone: jiff::tz::TimeZone::UTC, hour24: true };
        let aired = |episode: i64, watched: bool| Aired {
            anime_id: 7,
            episode,
            airing_at: 1_798_540_000,
            watched,
            on_list: true,
            ..Aired::default()
        };
        let (a, b, c) = (aired(1, true), aired(2, false), aired(3, false));
        let show = ShowRelease { first: &b, newest: &c, episodes: vec![&a, &b, &c] };
        let card = Card::of(&show, &[], &clock);
        assert_eq!((card.play, card.line.as_ref(), card.seen), (2, "Ep 1 to 3 · 2 new", false));
        assert_eq!(card.badge, Some("2 new".into()));
    }
}
