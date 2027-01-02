use gpui::prelude::*;
use gpui::{AnyElement, App, KeyDownEvent, SharedString, Window, div};

use super::bits::go;
use super::rail::{Cut, GAP};
use super::whole::clock;
use crate::actions::{self, Action, Show, Thing, about};
use crate::look::{Words, u};
use crate::nav;
use crate::parts::Space;
use crate::parts::card::{Card as Face, Tone, cover_card};
use crate::parts::shelf::Cards;
use crate::rules::show::{Poster, Tile};
use crate::server::browse::Card;
use crate::server::shows::Season;
use crate::state::places::{Place, Watch};

pub fn cut(space: Space, count: usize) -> Cut {
    let whole = Cards::Covers.whole(space);
    let card = if count > whole { Cards::Covers.width(space) } else { space.column(whole, GAP) };
    Cut { card, whole }
}

fn shared(text: Option<&String>) -> Option<SharedString> {
    text.filter(|text| !text.is_empty()).map(|text| text.clone().into())
}

fn marked(face: Face, show: &Show, cx: &App) -> Face {
    let (menu, status) = (Thing::Show(show.clone()), Thing::Show(show.clone()));
    let id = show.id;
    face.on_open(go(Place::Show(id)))
        .on_aside(go(Place::Show(id)))
        .menu(move |window, cx| actions::menu_for(&menu, window, cx))
        .mark(show.now(cx).status.is_some(), move |_, window, cx| {
            actions::run(Action::Status, &status, window, cx);
        })
}

pub fn related(season: &Season) -> Show {
    Show::from(season).spot("related")
}

pub fn alike(card: &Card) -> Show {
    Show::from(card).spot("alike").suggested()
}

pub fn of_season(season: &Season, kind: Option<&'static str>, width: f32, current: bool, cx: &App) -> AnyElement {
    let told = Tile::of(season);
    let show = related(season);
    let tone = if told.done { Tone::Good } else { Tone::Accent };
    let face = cover_card(("related", season.id as u64), told.name, width)
        .line(told.line)
        .image(shared(season.cover.as_ref()))
        .done(told.done)
        .current(current);
    let face = match kind {
        Some(kind) => face.badge(kind, Tone::Plain),
        None => face,
    };
    let face = match told.state.is_empty() {
        true => face,
        false => face.under(div().pt(u(2.)).small_words().text_color(tone.colour(cx)).truncate().child(told.state)),
    };
    about(show.clone(), marked(face, &show, cx)).into_any_element()
}

pub fn of_card(card: &Card, width: f32, current: bool, cx: &App) -> AnyElement {
    let poster = Poster::of(card, &clock());
    let (show, id) = (alike(card), card.id);
    let starts = card.status.as_deref() == Some("NOT_YET_RELEASED") && clock().starts(&card.start_date).is_some();
    let mut face = cover_card(("alike", id as u64), card.title.clone(), width)
        .line(poster.line)
        .line_tone(if starts { Tone::Air } else { Tone::Plain })
        .image(shared(card.cover.as_ref()))
        .large(shared(card.cover_large.as_ref()))
        .colour(shared(card.color.as_ref()))
        .current(current);
    if let Some(score) = poster.score {
        face = face.score(score, false);
    }
    if let Some(badge) = poster.badge {
        face = face.badge(badge, Tone::Air);
    }
    if let Some(episode) = poster.next.filter(|_| poster.plays) {
        face = face.play(format!("Ep {episode}"), move |_, window, cx| nav::play(Watch::new(id, episode), window, cx));
    }
    about(show.clone(), marked(face, &show, cx)).into_any_element()
}

pub fn key(show: Show, event: &KeyDownEvent, window: &mut Window, cx: &mut App) {
    if actions::key(&Thing::Show(show), &event.keystroke, window, cx) {
        cx.stop_propagation();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_full_row_without_more_ends_at_the_edge() {
        for width in [760., 900., 1360., 1707., 2560.] {
            let space = Space::new(width, 1000.);
            let (full, more) = (cut(space, Cards::Covers.whole(space)), cut(space, 40));
            let ends = |cut: Cut| cut.card * cut.whole as f32 + GAP * (cut.whole - 1) as f32;
            assert!((ends(full) - space.content).abs() < 0.5, "{width}");
            assert!(ends(more) + GAP < space.content, "{width}");
        }
    }
}
