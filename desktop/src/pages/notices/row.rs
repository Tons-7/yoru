use std::cell::Cell;
use std::rc::Rc;

use gpui::prelude::*;
use gpui::{
    AnyElement, App, Bounds, ClickEvent, FontWeight, Keystroke, MouseButton, Pixels, Role, SharedString, Window,
    canvas, div,
};
use gpui_kit::TestSupportExt as _;

use super::send;
use crate::actions::{self, Action, Thing};
use crate::images::picture;
use crate::look::{self, Look, Words, u};
use crate::nav;
use crate::parts::layers::{self, At};
use crate::parts::menu::Item;
use crate::parts::{TARGET, icon, ring_inside, tip};
use crate::rules::alerts::Row;
use crate::rules::keys::as_labelled_here;
use crate::rules::schedule::Clock;
use crate::server::schedule::{Notice, Which};
use crate::state::fetching::AlertShows;
use crate::state::places::{Place, Watch};
use crate::state::store;
use crate::state::tabs::How;

pub const HEIGHT: f32 = 64.;
const WIDE: f32 = 80.;
const TALL: f32 = 45.;

#[derive(Clone, Debug, PartialEq)]
pub struct Shown {
    pub id: i64,
    pub ids: Vec<i64>,
    pub unread: Vec<i64>,
    pub title: SharedString,
    pub words: SharedString,
    pub when: SharedString,
    pub whole: SharedString,
    pub cover: Option<SharedString>,
    pub sign: &'static str,
    pub show: Option<i64>,
    pub show_name: String,
    pub plays: Option<(i64, i64)>,
    pub opens: Option<Place>,
    pub removed: String,
    pub not_removed: String,
}

fn split(row: &Row, clock: &Clock) -> (String, String) {
    let (title, news) = row.parts();
    let body = row.body(clock);
    let show = &row.lead.show;
    let after = title.strip_prefix(show.as_str()).and_then(|rest| rest.strip_prefix(" · "));
    match after.filter(|_| news.is_empty() && !show.is_empty()) {
        Some(after) if body.is_empty() => (show.clone(), after.into()),
        Some(after) => (show.clone(), format!("{after} · {body}")),
        None => (title, if news.is_empty() { body } else { news }),
    }
}

impl Shown {
    pub fn of(row: &Row, clock: &Clock) -> Self {
        let note = row.lead;
        let (title, news) = split(row, clock);
        Self {
            id: note.id,
            ids: row.ids.clone(),
            unread: row.unread.clone(),
            title: title.into(),
            words: news.into(),
            when: clock.when_past(note.created_at).into(),
            whole: row.title().into(),
            cover: note.cover.clone().filter(|cover| !cover.is_empty()).map(SharedString::from),
            sign: match note.kind {
                Notice::Update => "arrow-down-to-line",
                Notice::Restore => "rotate-ccw",
                _ => "bell",
            },
            show: note.anime_id.filter(|id| *id != 0),
            show_name: note.show.clone(),
            plays: row.plays(),
            opens: row.opens().and_then(|link| Place::read(&link.address())),
            removed: row.removed_words(),
            not_removed: row.not_removed_words(),
        }
    }

    pub fn new(&self) -> bool {
        !self.unread.is_empty()
    }

    pub fn read(&self, cx: &mut App) {
        send::read(Which::These(self.unread.clone()), cx);
    }

    pub fn open(&self, how: How, window: &mut Window, cx: &mut App) {
        self.read(cx);
        match (self.plays, &self.opens) {
            (Some((show, episode)), _) if how == How::Here => {
                layers::close_all(window, cx);
                nav::play(Watch::new(show, episode), window, cx);
            }
            (Some((show, _)), _) => {
                nav::open_as(Place::Show(show), how, window, cx);
            }
            (None, Some(place)) => {
                if how == How::Here {
                    layers::close_all(window, cx);
                }
                nav::open_as(place.clone(), how, window, cx);
            }
            _ => {}
        }
    }

    pub fn menu(&self, cx: &App) -> Vec<Item> {
        let (open, read, gone) = (self.clone(), self.clone(), self.clone());
        let words = match self.plays {
            Some((_, episode)) => format!("Play episode {episode}"),
            None => "Open".into(),
        };
        let mut items = Vec::new();
        if self.plays.is_some() || self.opens.is_some() {
            let sign = if self.plays.is_some() { "play" } else { "arrow-right" };
            items.push(Item::run(words, move |window, cx| open.open(How::Here, window, cx)).icon(sign).keys("Enter"));
        }
        if let Some(show) = self.show {
            let go = move |window: &mut Window, cx: &mut App| {
                layers::close_all(window, cx);
                nav::open(Place::Show(show), window, cx);
            };
            items.push(Item::run("Go to show", go).icon("film"));
        }
        if self.new() {
            items.push(Item::run("Mark read", move |_, cx| read.read(cx)).icon("check"));
        }
        let alerts = store::known(&AlertShows, cx);
        let alert = self.show.and_then(|id| alerts?.shows.iter().find(|show| show.anime_id == id).cloned());
        if let Some(alert) = alert {
            let thing = Thing::Show(actions::Show::from(&alert));
            let run = move |window: &mut Window, cx: &mut App| actions::run(Action::Alert, &thing, window, cx);
            items.push(Item::run("Turn off alerts for this show", run).icon("bell-off"));
        }
        items.push(Item::line());
        items.push(Item::run("Remove", move |_, cx| send::remove(&gone, cx)).icon("x").keys("Del").red());
        items
    }

    fn spoken(&self) -> String {
        let act = match self.plays {
            Some((_, episode)) => format!("Play episode {episode}: "),
            None => String::new(),
        };
        let (first, second) = if self.plays.is_some() { (&self.whole, "") } else { (&self.title, self.words.as_ref()) };
        let parts = [first.as_ref(), second, self.when.as_ref()];
        let said: Vec<&str> = parts.into_iter().filter(|part| !part.is_empty()).collect();
        format!("{act}{}{}", said.join(", "), if self.new() { ", unread" } else { "" })
    }
}

fn art(row: &Shown, look: &Look) -> AnyElement {
    let played = row.plays.is_some();
    let sign = row.sign;
    let ink = look.muted;
    div()
        .relative()
        .flex_none()
        .w(u(WIDE))
        .h(u(TALL))
        .rounded(u(8.))
        .overflow_hidden()
        .bg(look.control)
        .child(
            picture(row.cover.clone())
                .at(0.5, 0.25)
                .missing(move |_, _| {
                    div()
                        .size_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .when(!played, |all| all.child(icon(sign).size(u(20.)).text_color(ink)))
                })
                .absolute()
                .inset_0()
                .rounded(u(8.)),
        )
        .when(played, |art| {
            art.child(
                div().absolute().inset_0().flex().items_center().justify_center().child(
                    div()
                        .size(u(28.))
                        .rounded_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .bg(gpui::black().opacity(0.6))
                        .child(icon("play").size(u(14.)).text_color(gpui::white())),
                ),
            )
        })
        .into_any_element()
}

pub fn tool(
    id: impl Into<gpui::ElementId>,
    sign: &'static str,
    name: impl Into<SharedString>,
    look: &Look,
    run: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let name = name.into();
    let over = look.control_hover;
    div()
        .id(id)
        .role(Role::Button)
        .aria_label(name.clone())
        .flex_none()
        .size(u(TARGET))
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .cursor_pointer()
        .hover(move |tool| tool.bg(over))
        .tooltip(tip(name))
        .on_click(move |event, window, cx| {
            cx.stop_propagation();
            run(event, window, cx);
        })
        .child(icon(sign).size(u(18.)).text_color(look.muted))
        .test_support()
}

pub fn draw(row: &Shown, at: bool, more: bool, tight: bool, cx: &App) -> AnyElement {
    let look = look::of(cx);
    let new = row.new();
    let (over, ring) = (look.hover_row, ring_inside(look));
    let (open, aside, menu, dots, gone) = (row.clone(), row.clone(), row.clone(), row.clone(), row.clone());
    let place: Rc<Cell<Bounds<Pixels>>> = Rc::default();
    let measured = place.clone();
    let line = |words: SharedString| div().min_w_0().truncate().child(words);
    let under = div()
        .flex()
        .gap(u(4.))
        .min_w_0()
        .small_words()
        .text_color(look.muted)
        .when(!row.words.is_empty(), |under| {
            under.child(line(row.words.clone()).text_color(look.body)).child(div().flex_none().child("·"))
        })
        .child(div().flex_none().child(row.when.clone()));
    let tools = div()
        .flex()
        .flex_none()
        .when(more, |all| {
            let name = SharedString::from(format!("More for {}", row.whole));
            all.child(
                div()
                    .relative()
                    .flex_none()
                    .child(canvas(move |bounds, _, _| measured.set(bounds), |_, _, _, _| {}).absolute().inset_0())
                    .child(tool("more", "ellipsis", name, look, move |_, window, cx| {
                        let items = dots.menu(cx);
                        layers::menu(dots.whole.clone(), items, At::UnderRight(place.get()), window, cx);
                    })),
            )
        })
        .when(!(more && tight), |all| {
            all.child(tool("remove", "x", "Remove notification", look, move |_, _, cx| send::remove(&gone, cx)))
        });
    div()
        .id(("note", row.id.unsigned_abs() as usize))
        .role(Role::ListItem)
        .aria_label(SharedString::from(row.spoken()))
        .h(u(HEIGHT))
        .w_full()
        .pl(u(4.))
        .flex()
        .items_center()
        .gap(u(8.))
        .rounded(u(12.))
        .cursor_pointer()
        .when(new && !look.plain, |all| all.bg(look.air_mark.opacity(0.07)))
        .hover(move |all| all.bg(over))
        .when(at, |all| all.aria_active_descendant().shadow(ring))
        .on_click(move |event, window, cx| {
            let how = nav::how(event, cx);
            open.open(how, window, cx);
        })
        .on_aux_click(move |event, window, cx| {
            if event.is_middle_click() {
                aside.open(nav::how(event, cx), window, cx);
            }
        })
        .on_mouse_down(MouseButton::Right, move |event, window, cx| {
            cx.stop_propagation();
            let items = menu.menu(cx);
            layers::menu(menu.whole.clone(), items, At::Point(event.position), window, cx);
        })
        .child(div().flex_none().size(u(8.)).rounded_full().when(new, |dot| dot.bg(look.air_mark)))
        .child(art(row, look))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .pl(u(4.))
                .child(
                    line(row.title.clone())
                        .label_words()
                        .font_weight(if new { FontWeight::SEMIBOLD } else { FontWeight::MEDIUM })
                        .text_color(if new { look.text } else { look.body }),
                )
                .child(under),
        )
        .child(tools)
        .test_support()
        .into_any_element()
}

pub fn key(row: &Shown, press: &Keystroke, at: At, window: &mut Window, cx: &mut App) -> bool {
    if actions::opens_menu(press) {
        let items = row.menu(cx);
        layers::menu(row.whole.clone(), items, at, window, cx);
        return true;
    }
    let held = &press.modifiers;
    match as_labelled_here(&press.key) {
        "enter" if held.control || held.platform => row.open(How::Behind, window, cx),
        "enter" if !held.modified() => row.open(How::Here, window, cx),
        "delete" if !held.modified() => send::remove(row, cx),
        _ => return false,
    }
    true
}

#[cfg(test)]
mod tests {
    use jiff::tz::TimeZone;

    use super::*;
    use crate::rules::alerts::rows;
    use crate::server::schedule::Note;

    fn clock() -> Clock {
        Clock { now_millis: 1_000_000_000, zone: TimeZone::UTC, hour24: true }
    }

    #[test]
    fn a_release_plays_its_lowest_unseen_episode() {
        let out = |id, episode| Note {
            id,
            kind: Notice::Release,
            anime_id: Some(5),
            episode: Some(episode),
            show: "Frieren".into(),
            created_at: 999_000,
            ..Note::default()
        };
        let notes = [out(9, 8), out(8, 7)];
        let shown = Shown::of(&rows(&notes)[0], &clock());
        assert_eq!((shown.title.as_ref(), shown.words.as_ref()), ("Frieren", "Ep 7 and 8 are out"));
        assert_eq!((shown.plays, shown.unread.clone()), (Some((5, 7)), vec![9, 8]));
        assert!(shown.spoken().starts_with("Play episode 7: Frieren"));
        assert!(shown.spoken().ends_with(", unread"));
    }

    #[test]
    fn a_delay_tells_its_news_under_the_name() {
        let note = Note {
            kind: Notice::Delay,
            anime_id: Some(5),
            episode: Some(5),
            show: "Dr. STONE".into(),
            title: "Episode 5 is delayed".into(),
            ..Note::default()
        };
        let notes = [note];
        let shown = Shown::of(&rows(&notes)[0], &clock());
        assert_eq!(shown.title.as_ref(), "Dr. STONE");
        assert!(shown.words.starts_with("Episode 5 delayed"), "{}", shown.words);
        assert!(shown.spoken().starts_with("Dr. STONE, Episode 5 delayed"), "{}", shown.spoken());
    }

    #[test]
    fn an_update_opens_its_settings() {
        let note = Note { id: 3, kind: Notice::Update, title: "Yoru 2 is ready".into(), read: true, ..Note::default() };
        let notes = [note];
        let shown = Shown::of(&rows(&notes)[0], &clock());
        assert!(matches!(shown.opens, Some(Place::Settings(_))), "{:?}", shown.opens);
        assert!(shown.plays.is_none() && !shown.new());
    }
}
