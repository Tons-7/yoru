use gpui::prelude::*;
use gpui::{AnyElement, App, ClickEvent, Keystroke, SharedString, Window, div};

use crate::actions::{self, Action, Episode, Show, Thing, about};
use crate::look::{self, Words, u};
use crate::nav;
use crate::parts::button::button;
use crate::parts::card::{Tone, cover_card, cover_height, wide_card, wide_height};
use crate::parts::on_phone;
use crate::rules::home::{Period, QueueCard, Released, airing_line, continue_line, watched_percent};
use crate::rules::library::{is_film, play_label};
use crate::rules::schedule::{self, Clock, ReleaseState, left_of, release_state};
use crate::rules::show::Poster;
use crate::server::browse::Card;
use crate::server::library::Shelved;
use crate::server::schedule::Aired;
use crate::state::places::{Place, Watch};

const STATE: f32 = 20.;
const MOST_RANK: f32 = 0.62;

#[derive(Clone)]
pub struct Face {
    pub thing: Thing,
    pub title: SharedString,
    pub line: SharedString,
    pub score: Option<SharedString>,
    pub air: bool,
    pub state: Option<(SharedString, Tone)>,
    pub image: Option<SharedString>,
    pub large: Option<SharedString>,
    pub colour: Option<SharedString>,
    pub badge: Option<(SharedString, Tone)>,
    pub play: Option<(i64, SharedString)>,
    pub place: Option<f32>,
    pub seen: bool,
    pub cover: bool,
    pub rank: usize,
}

impl std::fmt::Debug for Face {
    fn fmt(&self, words: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(words, "{}: {}", self.title, self.line)
    }
}

fn same_thing(one: &Thing, other: &Thing) -> bool {
    match (one, other) {
        (Thing::Show(one), Thing::Show(other)) => one == other,
        (Thing::Episode(one), Thing::Episode(other)) => {
            let key = |it: &Episode| (it.number, it.place, it.out, it.watched, it.started, it.here);
            key(one) == key(other) && one.show == other.show && one.released == other.released
        }
        _ => false,
    }
}

impl PartialEq for Face {
    fn eq(&self, other: &Self) -> bool {
        let words =
            |it: &Self| (it.title.clone(), it.line.clone(), it.state.clone(), it.badge.clone(), it.play.clone());
        let art = |it: &Self| (it.image.clone(), it.large.clone(), it.colour.clone());
        let rest = |it: &Self| (it.score.clone(), it.air, it.place, it.seen, it.cover, it.rank);
        same_thing(&self.thing, &other.thing)
            && words(self) == words(other)
            && art(self) == art(other)
            && rest(self) == rest(other)
    }
}

fn shared(text: Option<&String>) -> Option<SharedString> {
    text.filter(|text| !text.is_empty()).map(|text| text.clone().into())
}

fn part(percent: f64) -> Option<f32> {
    (percent > 0.).then_some((percent / 100.) as f32)
}

fn state_of(state: Option<ReleaseState>) -> Option<(SharedString, Tone)> {
    let state = state?;
    let tone = match state.tone {
        schedule::Tone::Done => Tone::Good,
        schedule::Tone::Ready | schedule::Tone::Next => Tone::Air,
        _ => Tone::Plain,
    };
    let words = if on_phone() { state.word.to_string() } else { state.text().to_string() };
    Some((words.into(), tone))
}

impl Face {
    fn of(thing: Thing, title: &str, line: String) -> Self {
        Self {
            thing,
            title: SharedString::from(title.to_string()),
            line: line.into(),
            score: None,
            air: false,
            state: None,
            image: None,
            large: None,
            colour: None,
            badge: None,
            play: None,
            place: None,
            seen: false,
            cover: false,
            rank: 0,
        }
    }

    pub fn queued(card: &QueueCard, title_shown: bool) -> Self {
        let it = card.first;
        Self {
            image: shared(it.cover.as_ref()),
            play: Some((it.episode, play_label(it.episode, it.position > 0., it.film).into())),
            place: part(watched_percent(it.position, Some(it.duration))),
            ..Self::of(Episode::queued(it).into(), &it.title, card.line(title_shown))
        }
    }

    pub fn going_on(item: &Shelved) -> Self {
        let film = is_film(item.format.as_deref(), item.episodes);
        let (position, length) = item.resume.as_ref().map_or((0., None), |half| (half.position, half.duration));
        let episode = Episode::resuming(item);
        let line = if film || position > 0. { continue_line(item) } else { format!("Ep {}", episode.number) };
        Self {
            image: shared(item.cover.as_ref()),
            colour: shared(item.color.as_ref()),
            play: Some((episode.number, play_label(episode.number, episode.started, film).into())),
            place: part(watched_percent(position, length)),
            ..Self::of(episode.into(), &item.title, line)
        }
    }

    fn pictured(self, item: &Aired) -> Self {
        let banner = item.show.as_ref().and_then(|show| shared(show.banner.as_ref()));
        let large = if banner.is_none() { shared(item.cover_large.as_ref()) } else { None };
        Self {
            image: banner.or_else(|| shared(item.cover.as_ref())),
            large,
            colour: shared(item.colour.as_ref()),
            ..self
        }
    }

    pub fn out(told: &Released) -> Self {
        let it = told.play;
        let face = Self {
            badge: told.badge.clone().map(|badge| (badge.into(), Tone::Plain)),
            play: Some((it.episode, play_label(it.episode, told.started, told.film).into())),
            place: part(told.percent),
            seen: told.watched(),
            state: state_of(told.state.clone()),
            ..Self::of(Episode::released(told).into(), &it.title, told.line.clone())
        };
        face.pictured(it)
    }

    pub fn today(item: &Aired, next: bool, clock: &Clock) -> Self {
        let aired = item.airing_at <= clock.now();
        let film = is_film(item.format.as_deref(), item.show.as_ref().and_then(|show| show.episodes));
        let started = left_of(item).is_some();
        let face = Self {
            badge: next.then(|| ("Next".into(), Tone::Air)),
            play: aired.then(|| (item.episode, play_label(item.episode, started, film).into())),
            state: state_of(release_state(item, clock)),
            ..Self::of(Episode::airing(item).into(), &item.title, airing_line(item, clock))
        };
        face.pictured(item)
    }

    pub fn show(card: &Card, spot: &'static str, suggested: bool, clock: &Clock) -> Self {
        let poster = Poster::of(card, clock);
        let show = Show { suggested, ..Show::from(card).spot(spot) };
        Self {
            air: card.status.as_deref() == Some("NOT_YET_RELEASED") && clock.starts(&card.start_date).is_some(),
            image: shared(card.cover.as_ref()),
            large: shared(card.cover_large.as_ref()),
            colour: shared(card.color.as_ref()),
            badge: poster.badge.map(|badge| (badge.into(), Tone::Air)),
            play: poster.next.filter(|_| poster.plays).map(|next| (next, format!("Ep {next}").into())),
            cover: true,
            score: poster.score.map(Into::into),
            ..Self::of(show.into(), &card.title, poster.line)
        }
    }

    pub fn ranked(self, rank: usize) -> Self {
        Self { rank, ..self }
    }

    pub fn id(&self) -> i64 {
        match &self.thing {
            Thing::Show(show) => show.id,
            Thing::Episode(it) => it.show.id,
            _ => 0,
        }
    }

    pub fn key(&self, press: &Keystroke, window: &mut Window, cx: &mut App) -> bool {
        let plain = !press.modifiers.modified();
        match (press.key.as_str(), &self.play) {
            ("enter" | "p", Some((episode, _))) if plain && (press.key == "p" || !self.cover) => {
                nav::play(Watch::new(self.id(), *episode), window, cx);
                true
            }
            ("enter", None) if plain => {
                nav::open(Place::Show(self.id()), window, cx);
                true
            }
            _ => actions::key(&self.thing, press, window, cx),
        }
    }

    pub fn alert(&self, cx: &App) -> Option<impl IntoElement + use<>> {
        let Thing::Show(show) = &self.thing else { return None };
        if show.airing.as_deref() != Some("NOT_YET_RELEASED") {
            return None;
        }
        let on = show.now(cx).alert == Some(true);
        let thing = self.thing.clone();
        let words = if on { "Alert on" } else { "Alert" };
        let name = format!("{words} for {}", show.title);
        let click = move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
            actions::run(Action::Alert, &thing, window, cx);
        };
        let sign = if on { "bell-ring" } else { "bell" };
        let button = button("alert", words).icon(sign).name(name).on(on).on_click(click);
        Some(div().pt(u(4.)).ml(u(-12.)).flex().child(button.plain()))
    }
}

pub fn height(cover: bool, stated: bool, width: f32) -> f32 {
    if cover { cover_height(width) } else { wide_height(width) + if stated { STATE } else { 0. } }
}

fn go(show: i64) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
    move |event, window, cx| {
        nav::open_as(Place::Show(show), nav::how(event, cx), window, cx);
    }
}

pub fn draw(face: &Face, width: f32, lead: f32, current: bool, cx: &mut App) -> AnyElement {
    let muted = look::of(cx).muted;
    let show = face.id();
    let id = SharedString::from(face.thing.name());
    let (thing, listed) = (face.thing.clone(), face.thing.clone());
    let card = match face.cover {
        true => cover_card(id.clone(), face.title.clone(), width),
        false => wide_card(id.clone(), face.title.clone(), width),
    };
    let mut card = card
        .line(face.line.clone())
        .line_tone(if face.air { Tone::Air } else { Tone::Plain })
        .image(face.image.clone())
        .large(face.large.clone())
        .colour(face.colour.clone())
        .place(face.place)
        .seen(face.seen)
        .current(current)
        .on_aside(go(show))
        .menu(move |window, cx| actions::menu_for(&thing, window, cx));
    let whole_opens = !face.cover && face.play.is_none();
    if !whole_opens {
        card = card.on_open(go(show));
    }
    if let Thing::Show(own) = &face.thing {
        let on = own.now(cx).status.is_some();
        card = card.mark(on, move |_, window, cx| actions::run(Action::Status, &listed, window, cx));
    }
    if let Some(score) = face.score.clone() {
        card = card.score(score, false);
    }
    if let Some((words, tone)) = face.badge.clone() {
        card = card.badge(words, tone);
    }
    if let Some((episode, words)) = face.play.clone() {
        card = card.play(words, move |_, window, cx| nav::play(Watch::new(show, episode), window, cx));
    }
    if let Some((words, tone)) = face.state.clone() {
        let ink = if tone == Tone::Plain { muted } else { tone.colour(cx) };
        card = card.under(div().pt(u(2.)).small_words().text_color(ink).truncate().child(words));
    }
    let card = about(face.thing.clone(), card);
    if whole_opens {
        let id = SharedString::from(format!("whole-{id}"));
        return div().id(id).flex_none().cursor_pointer().on_click(go(show)).child(card).into_any_element();
    }
    if face.rank == 0 {
        return card.into_any_element();
    }
    div().flex().flex_none().child(rank(face.rank, width, lead, cx)).child(card).into_any_element()
}

fn rank(rank: usize, width: f32, lead: f32, cx: &App) -> impl IntoElement + use<> {
    let look = look::of(cx);
    let words = SharedString::from(rank.to_string());
    let tall = width * 1.5;
    let size = tall * if rank > 9 { MOST_RANK * 0.7 } else { MOST_RANK };
    let line = (tall / 80.).max(1.5);
    let (edge, fill) = if look.plain { (look.text, look.text) } else { (look.quiet, look.page) };
    let around = [(-1., 0.), (1., 0.), (0., -1.), (0., 1.), (-0.7, -0.7), (0.7, -0.7), (-0.7, 0.7), (0.7, 0.7)];
    let one = move |across: f32, down: f32, ink| {
        div()
            .absolute()
            .right(u(-size * 0.04 - across * line))
            .bottom(u(-size * 0.12 - down * line))
            .h(u(size))
            .title_words()
            .text_size(u(size))
            .line_height(u(size))
            .whitespace_nowrap()
            .text_color(ink)
            .child(words.clone())
    };
    let edges: Vec<_> = around.iter().map(|(across, down)| one(*across, *down, edge)).collect();
    div().relative().flex_none().w(u(lead)).h(u(tall)).children(edges).child(one(0., 0., fill))
}

pub fn no_list_words(period: Period) -> &'static str {
    if period == Period::Today { "Couldn't load this." } else { "This list didn't load." }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::server::library::Next;
    use crate::server::shows::ListStatus::{Current, Planning};
    use crate::server::shows::Resume;

    fn clock() -> Clock {
        Clock { now_millis: 1_800_000_000_000, zone: jiff::tz::TimeZone::UTC, hour24: true }
    }

    #[test]
    fn a_queued_episode_plays_and_says_what_is_left() {
        let next = Next {
            anime_id: 7,
            episode: 3,
            title: "Show".into(),
            minutes: 24,
            position: 600.,
            duration: 1440.,
            ..Next::default()
        };
        let face = Face::queued(&QueueCard { first: &next, more: 0 }, false);
        assert_eq!((face.id(), face.play.clone()), (7, Some((3, play_label(3, true, false).into()))));
        assert!(face.line.starts_with("Ep 3 · ") && face.line.contains("left"), "{}", face.line);
        assert!(face.place.is_some_and(|place| (place - 0.4167).abs() < 0.001));
        assert_eq!(face.badge, None);
    }

    #[test]
    fn a_show_being_watched_goes_on_where_it_stopped() {
        let half = Resume { episode: Some(5), position: 60., duration: Some(1200.), ..Resume::default() };
        let item = Shelved { id: 1, progress: 4, resume: Some(half), ..Shelved::default() };
        assert_eq!(Face::going_on(&item).play, Some((5, play_label(5, true, false).into())));
        assert!(Face::going_on(&item).line.contains("left"));
        let fresh = Shelved { id: 1, progress: 4, ..Shelved::default() };
        assert_eq!(Face::going_on(&fresh).play, Some((5, play_label(5, false, false).into())));
        assert_eq!((Face::going_on(&fresh).place, Face::going_on(&fresh).line), (None, "Ep 5".into()));
    }

    #[test]
    fn only_what_has_aired_plays_today() {
        let at = |airing_at| Aired { anime_id: 1, episode: 2, airing_at, ..Aired::default() };
        assert!(Face::today(&at(1_799_999_000), false, &clock()).play.is_some());
        assert!(Face::today(&at(1_800_001_000), true, &clock()).play.is_none());
    }

    #[test]
    fn a_show_offers_the_next_episode_only_while_it_is_watched() {
        let card = |progress, on| Card {
            id: 1,
            status: Some("FINISHED".into()),
            episodes: Some(12),
            progress,
            list_status: Some(on),
            score: Some(84),
            ..Card::default()
        };
        let face = |progress, on| Face::show(&card(progress, on), "season", false, &clock());
        assert_eq!(face(3, Current).play, Some((4, "Ep 4".into())));
        assert_eq!(face(0, Planning).play, None);
        assert_eq!(face(3, Current).score.as_deref(), Some("8.4"));
        assert!(!face(3, Current).line.contains("8.4"));
        assert!(face(3, Current) == face(3, Current) && face(3, Current) != face(4, Current));
    }

    #[test]
    fn cards_with_a_state_are_one_line_taller() {
        assert_eq!(height(false, true, 200.) - height(false, false, 200.), STATE);
        assert!(height(true, false, 160.) > 240.);
    }
}
