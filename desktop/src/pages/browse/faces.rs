use gpui::prelude::*;
use gpui::{AnyElement, App, ClickEvent, Keystroke, SharedString, Window, div};

use super::recent;
use crate::actions::{self, Action, Show, Thing, about};
use crate::look::u;
use crate::nav;
use crate::parts::button::button;
use crate::parts::card::{Tone, cover_card};
use crate::rules::library::score_text;
use crate::rules::schedule::Clock;
use crate::rules::search::{Hit, Show as Told};
use crate::rules::show::Poster;
use crate::server::browse::Card;
use crate::server::library::Shelved;
use crate::state::places::{Place, Watch};

const WAITING: &str = "NOT_YET_RELEASED";

#[derive(Clone, Debug, PartialEq)]
pub struct Face {
    pub show: Show,
    pub line: SharedString,
    pub air: bool,
    pub score: Option<(SharedString, bool)>,
    pub badge: Option<SharedString>,
    pub play: Option<i64>,
    pub page: usize,
}

fn shared(text: Option<&String>) -> Option<SharedString> {
    text.filter(|text| !text.is_empty()).map(|text| text.clone().into())
}

fn as_card(item: &Shelved) -> Card {
    Card {
        id: item.id,
        title: item.title.clone(),
        cover: item.cover.clone(),
        color: item.color.clone(),
        format: item.format.clone(),
        status: item.airing.clone(),
        episodes: item.episodes,
        season_year: item.season_year,
        progress: item.progress,
        list_status: item.status,
        next_episode: item.next_episode.unwrap_or(0),
        next_airing_at: item.next_airing_at.unwrap_or(0),
        ..Card::default()
    }
}

impl Face {
    pub fn of(card: &Card, page: usize, clock: &Clock) -> Self {
        let poster = Poster::of(card, clock);
        let score = poster.score.map(|score| (SharedString::from(score.trim_start_matches("★ ").to_string()), false));
        let waiting = card.status.as_deref() == Some(WAITING);
        Self {
            show: Show::from(card).spot("browse"),
            air: waiting && poster.line != "Date not set yet",
            line: poster.line.into(),
            score,
            badge: poster.badge.map(Into::into),
            play: poster.next.filter(|_| poster.plays),
            page,
        }
    }

    fn mine(item: &Shelved, clock: &Clock) -> Self {
        let face = Self::of(&as_card(item), 0, clock);
        let own = (item.score > 0).then(|| (SharedString::from(format!("{}/10", score_text(item.score))), true));
        Self { show: Show::from(item).spot("browse"), score: own, ..face }
    }

    pub fn hit(hit: &Hit, clock: &Clock) -> Self {
        let mut face = match hit.show {
            Told::Found(card) => Self::of(card, 0, clock),
            Told::Mine(item) => Self::mine(item, clock),
        };
        face.show.status = hit.status;
        face
    }

    pub fn waits(&self) -> bool {
        self.show.airing.as_deref() == Some(WAITING)
    }

    fn thing(&self) -> Thing {
        self.show.clone().into()
    }

    pub fn key(&self, searched: &str, press: &Keystroke, window: &mut Window, cx: &mut App) -> bool {
        let plain = !press.modifiers.modified();
        match (press.key.as_str(), self.play) {
            ("enter", _) if plain || press.modifiers.secondary(cx) => {
                recent::keep(searched, cx);
                let how = match (plain, press.modifiers.shift) {
                    (true, _) => crate::state::tabs::How::Here,
                    (_, true) => crate::state::tabs::How::Front,
                    _ => crate::state::tabs::How::Behind,
                };
                nav::open_as(Place::Show(self.show.id), how, window, cx);
                true
            }
            ("p", Some(episode)) if plain => {
                nav::play(Watch::new(self.show.id, episode), window, cx);
                true
            }
            _ => actions::key(&self.thing(), press, window, cx),
        }
    }

    fn alert(&self, cx: &App) -> impl IntoElement + use<> {
        let on = self.show.now(cx).alert == Some(true);
        let thing = self.thing();
        let words = if on { "Alert on" } else { "Alert" };
        let click = move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
            actions::run(Action::Alert, &thing, window, cx);
        };
        let button = button("alert", words)
            .icon(if on { "bell-ring" } else { "bell" })
            .name(format!("{words} for {}", self.show.title))
            .on(on)
            .on_click(click);
        div().pt(u(4.)).ml(u(-12.)).flex().child(button.plain())
    }

    fn go(&self, searched: &SharedString) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
        let (show, searched) = (self.show.id, searched.clone());
        move |event, window, cx| {
            recent::keep(&searched, cx);
            nav::open_as(Place::Show(show), nav::how(event, cx), window, cx);
        }
    }

    pub fn draw(&self, width: f32, current: bool, alerts: bool, searched: &SharedString, cx: &App) -> AnyElement {
        let show = self.show.id;
        let thing = self.thing();
        let (listed, asked) = (thing.clone(), thing.clone());
        let on = self.show.now(cx).status.is_some();
        let mut card = cover_card(SharedString::from(thing.name()), self.show.title.clone(), width)
            .line(self.line.clone())
            .line_tone(if self.air { Tone::Air } else { Tone::Plain })
            .image(shared(self.show.cover.as_ref()))
            .large(shared(self.show.large.as_ref()))
            .colour(shared(self.show.colour.as_ref()))
            .current(current)
            .mark(on, move |_, window, cx| actions::run(Action::Status, &listed, window, cx))
            .menu(move |window, cx| actions::menu_for(&asked, window, cx))
            .on_open(self.go(searched))
            .on_aside(self.go(searched));
        if let Some((score, own)) = self.score.clone() {
            card = card.score(score, own);
        }
        if let Some(badge) = self.badge.clone() {
            card = card.badge(badge, Tone::Air);
        }
        if let Some(episode) = self.play {
            let play = move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
                nav::play(Watch::new(show, episode), window, cx);
            };
            card = card.play(format!("Ep {episode}"), play);
        }
        if alerts && self.waits() {
            card = card.under(self.alert(cx));
        }
        about(thing, card).into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::server::shows::ListStatus::{Current, Planning};

    fn clock() -> Clock {
        Clock { now_millis: 1_798_545_600_000, zone: jiff::tz::TimeZone::UTC, hour24: true }
    }

    #[test]
    fn a_found_show_tells_its_score_and_its_date() {
        let card = Card {
            id: 7,
            status: Some(WAITING.into()),
            start_date: "2027-01-09".into(),
            score: Some(84),
            ..Card::default()
        };
        let face = Face::of(&card, 2, &clock());
        assert_eq!(face.score, Some(("8.4".into(), false)));
        assert!(face.air && face.waits() && face.page == 2 && face.play.is_none());
        let undated = Face::of(&Card { start_date: String::new(), ..card }, 0, &clock());
        assert!(!undated.air && undated.line == "Date not set yet");
    }

    #[test]
    fn a_show_of_the_library_has_your_own_score() {
        let item = Shelved {
            id: 3,
            score: 90,
            progress: 4,
            episodes: Some(12),
            status: Some(Current),
            airing: Some("FINISHED".into()),
            ..Shelved::default()
        };
        let hit = Hit { show: Told::Mine(&item), status: Some(Planning) };
        let face = Face::hit(&hit, &clock());
        assert_eq!((face.score.clone(), face.play), (Some(("9/10".into(), true)), Some(5)));
        assert_eq!(face.show.status, Some(Planning));
    }
}
