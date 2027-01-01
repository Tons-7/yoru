use gpui::prelude::*;
use gpui::{
    AnyElement, App, ClickEvent, Context, FocusHandle, Focusable, KeyDownEvent, Role, SharedString, Window, div,
    relative,
};
use gpui_kit::TestSupportExt as _;

use crate::look::{self, Class, Look, Words, u};
use crate::nav::{self, Spot, Top};
use crate::pages::Page;
use crate::pages::notices::strip::Track;
use crate::parts::button::button;
use crate::parts::card::Tone;
use crate::parts::controls::{notice, skeleton};
use crate::parts::empty::{BROKEN, empty};
use crate::parts::glide::Glide;
use crate::parts::settle::{slot, takes_over};
use crate::parts::{BAR, Space, TARGET, below, ring, ring_inside};
use crate::rules::schedule::{Bar, month_bars, months_line, ranked, season_name, stats_empty, stats_tiles};
use crate::server::browse::Wanted;
use crate::server::library::{Shelf, Stats, Taste};
use crate::state::fetching::Statistics as Ask;
use crate::state::places::{Browse, Library, Place};
use crate::state::store::{Change, Look as Got, Watch, Why, watch};
use crate::state::tabs::{How, Scroll};
use crate::state::undo;

const REFRESH_FAILED: &str = "Couldn't refresh. You see what was loaded before.";
const EMPTY: (&str, &str) = ("Nothing watched yet", "Your hours, genres and studios show up here as you watch.");
const MONTHS: &str = "The last 12 months";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Genres,
    Studios,
    Seasons,
}

pub struct Statistics {
    spot: Spot,
    stats: Watch<Ask>,
    picked: Option<usize>,
    track: Track,
    back_to: Option<f32>,
    focus: FocusHandle,
}

fn trace(seconds: f64) -> bool {
    seconds < 30.
}

fn season_place(name: &str) -> Option<Place> {
    let (season, year) = name.split_once(' ')?;
    let year = year.parse().ok()?;
    let shelf = Shelf { seasons: vec![season.into()], years: vec![year], ..Shelf::default() };
    Some(Place::Library(Library { shelf, ..Library::default() }))
}

fn genre_place(name: &str) -> Place {
    let shelf = Shelf { genres: vec![name.into()], ..Shelf::default() };
    Place::Library(Library { shelf, ..Library::default() })
}

fn open_studio(name: String, how: How, window: &mut Window, cx: &mut App) {
    let handle = window.window_handle();
    let wanted = name.clone();
    Change::new(move |yoru| yoru.studios(&name))
        .failing("Couldn't open the studio")
        .then(move |found, cx| {
            let Some(studio) = found.iter().find(|studio| studio.name.eq_ignore_ascii_case(&wanted)) else {
                undo::say(format!("{wanted} wasn't found in Search"), cx);
                return;
            };
            let asked = Wanted { studio: studio.id, ..Wanted::default() };
            let place = Place::Browse(Browse { wanted: asked, studio: studio.name.clone(), page: 0 });
            let _ = handle.update(cx, |_, window, cx| nav::open_as(place, how, window, cx));
        })
        .send(cx);
}

fn surface(look: &Look) -> gpui::Div {
    div()
        .w_full()
        .p(u(20.))
        .rounded(u(12.))
        .bg(look.card)
        .when(look.outline > 0., |all| all.border_1().border_color(look.line))
}

fn heading(id: &'static str, words: &'static str, look: &Look) -> impl IntoElement + use<> {
    let all = div().id(id).role(Role::Heading).aria_level(2).aria_label(words);
    all.strong_words().text_color(look.text).child(words)
}

fn waiting(space: Space) -> AnyElement {
    let two = matches!(space.class, Class::S | Class::M);
    let (across, lists) = if two { (2, 1) } else { (4, 3) };
    let chart = if space.class >= Class::L { 304. } else { 224. };
    let tile = |at: usize| skeleton(("stats-tile", at)).block(None, 112.);
    let list = |at: usize| skeleton(("stats-list", at)).block(None, 320.);
    div()
        .flex()
        .flex_col()
        .gap(u(16.))
        .child(div().grid().grid_cols(across).gap(u(16.)).children((0..4).map(tile)))
        .child(skeleton("stats-bars").block(None, chart))
        .child(div().grid().grid_cols(lists).gap(u(16.)).children((0..3).map(list)))
        .into_any_element()
}

fn tiles(stats: &Stats, space: Space, look: &Look) -> AnyElement {
    let two = matches!(space.class, Class::S | Class::M);
    let tile = |(name, value): (&'static str, String)| {
        surface(look)
            .id(name)
            .role(Role::Group)
            .aria_label(SharedString::from(format!("{name}: {value}")))
            .child(div().small_words().text_color(look.muted).child(name))
            .child(
                div()
                    .pt(u(4.))
                    .title_face()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_size(u(40.))
                    .line_height(u(48.))
                    .text_color(look.text)
                    .child(value),
            )
            .test_support()
    };
    let all = stats_tiles(stats).map(tile);
    let group = div().id("totals").role(Role::Group).aria_label("Totals");
    group.grid().grid_cols(if two { 2 } else { 4 }).gap(u(16.)).children(all).into_any_element()
}

struct Months {
    picked: Option<usize>,
    tall: f32,
    narrow: bool,
}

impl Statistics {
    pub fn new(_: &Place, spot: Spot, _: &mut Window, cx: &mut Context<Self>) -> Self {
        let back = spot.scroll(cx).offset;
        Self {
            spot,
            stats: watch(Ask, cx),
            picked: None,
            track: Track::new(cx.entity_id()),
            back_to: (back < 0.).then_some(back),
            focus: cx.focus_handle(),
        }
    }

    fn months(&self, stats: &Stats, space: Space, look: &Look, cx: &Context<Self>) -> AnyElement {
        let mut bars = month_bars(&stats.months);
        for (bar, month) in bars.iter_mut().zip(&stats.months) {
            bar.empty |= trace(month.seconds);
        }
        let shape = Months {
            picked: self.picked.filter(|at| *at < bars.len()),
            tall: if space.class >= Class::L { 200. } else { 120. },
            narrow: space.class == Class::S,
        };
        let line = shape.picked.map_or_else(|| months_line(&stats.months), |at| bars[at].text.clone());
        let drawn: Vec<_> =
            bars.into_iter().enumerate().map(|(at, bar)| self.month(at, bar, &shape, look, cx)).collect();
        let told = div()
            .id("months-line")
            .role(Role::Status)
            .aria_label(SharedString::from(line.clone()))
            .max_w_full()
            .small_words()
            .text_color(look.muted)
            .child(line)
            .test_support();
        surface(look)
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_baseline()
                    .justify_between()
                    .gap_x(u(16.))
                    .gap_y(u(4.))
                    .child(heading("stats-months", MONTHS, look))
                    .child(told),
            )
            .child(
                div()
                    .id("months")
                    .role(Role::List)
                    .aria_label("Time watched each month")
                    .pt(u(16.))
                    .flex()
                    .gap(u(if shape.narrow { 6. } else { 8. }))
                    .children(drawn),
            )
            .into_any_element()
    }

    fn month(&self, at: usize, bar: Bar, shape: &Months, look: &Look, cx: &Context<Self>) -> AnyElement {
        let on = shape.picked == Some(at);
        let (ring, over) = (ring_inside(look), look.hover_row);
        let dim = shape.picked.is_some() && !on;
        let label = if shape.narrow { bar.label.chars().take(1).collect() } else { bar.label.clone() };
        let fill = div().w_full().map(|fill| {
            if bar.empty {
                fill.h(u(4.)).rounded_full().bg(look.control)
            } else {
                fill.h(relative((bar.height / 100.) as f32)).rounded_t(u(4.)).bg(look.accent)
            }
        });
        div()
            .id(("month", at))
            .role(Role::Button)
            .aria_label(SharedString::from(bar.text.clone()))
            .aria_toggled(on.into())
            .tab_index(0)
            .flex_1()
            .min_w_0()
            .p(u(4.))
            .rounded(u(8.))
            .cursor_pointer()
            .hover(move |month| month.bg(over))
            .focus_visible(move |month| month.shadow(ring))
            .on_click(cx.listener(move |page, _, _, cx| {
                page.picked = if page.picked == Some(at) { None } else { Some(at) };
                cx.notify();
            }))
            .child(div().h(u(shape.tall)).flex().items_end().when(dim, |all| all.opacity(0.5)).child(fill))
            .child(
                div()
                    .pt(u(6.))
                    .flex()
                    .justify_center()
                    .tiny_words()
                    .text_color(if on { look.text } else { look.muted })
                    .child(label),
            )
            .test_support()
            .into_any_element()
    }

    fn body(
        &self,
        stats: &Stats,
        space: Space,
        look: &Look,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let months = self.months(stats, space, look, cx);
        let lists = [
            list(Kind::Genres, &stats.genres, &self.track, look, window, cx),
            list(Kind::Studios, &stats.studios, &self.track, look, window, cx),
            list(Kind::Seasons, &stats.seasons, &self.track, look, window, cx),
        ];
        let lists: Vec<_> = lists.into_iter().flatten().collect();
        let across = if matches!(space.class, Class::S | Class::M) { 1 } else { lists.len().max(1) as u16 };
        div()
            .flex()
            .flex_col()
            .gap(u(16.))
            .child(tiles(stats, space, look))
            .child(self.track.hold("months-held", months, window, cx))
            .child(div().grid().grid_cols(across).gap(u(16.)).children(lists))
            .into_any_element()
    }

    fn follow_scroll(&mut self, ready: bool, cx: &mut Context<Self>) {
        if let Some(back) = self.back_to
            && ready
            && self.track.reaches(back)
        {
            self.track.place(back);
            self.back_to = None;
        }
        let offset = self.track.offset();
        let (spot, waits) = (self.spot, self.back_to.is_some());
        cx.defer(move |cx| {
            spot.top(Top { stage: false, scrolled: offset < 0. }, cx);
            if !waits {
                spot.scrolled_to(Scroll { row: 0, offset }, cx);
            }
        });
    }
}

fn list(
    kind: Kind,
    items: &[Taste],
    track: &Track,
    look: &Look,
    window: &mut Window,
    cx: &mut App,
) -> Option<AnyElement> {
    let (id, title) = match kind {
        Kind::Genres => ("stats-genres", "Genres"),
        Kind::Studios => ("stats-studios", "Studios"),
        Kind::Seasons => ("stats-seasons", "Seasons"),
    };
    let rows = items.iter().zip(ranked(items)).enumerate().map(|(at, (taste, bar))| {
        let bar = Bar { empty: bar.empty || trace(taste.seconds), ..bar };
        let shown = if kind == Kind::Seasons { season_name(&taste.name) } else { taste.name.clone() };
        let row = taste_row(kind, at, &taste.name, shown, bar, look);
        track.hold((title, at), row, window, cx)
    });
    let rows: Vec<_> = rows.collect();
    (!rows.is_empty()).then(|| {
        surface(look)
            .child(heading(id, title, look))
            .child(div().id(title).role(Role::List).aria_label(title).pt(u(8.)).mx(u(-8.)).children(rows))
            .into_any_element()
    })
}

fn taste_row(kind: Kind, at: usize, name: &str, shown: String, bar: Bar, look: &Look) -> AnyElement {
    let (id, place) = match kind {
        Kind::Genres => ("genre", Some(genre_place(name))),
        Kind::Studios => ("studio", None),
        Kind::Seasons => ("season", season_place(name)),
    };
    let opens = place.is_some() || kind == Kind::Studios;
    let (over, ring) = (look.hover_row, ring(look));
    let named = name.to_string();
    let filled = if bar.empty { 0. } else { bar.height / 100. };
    let go = move |event: &ClickEvent, window: &mut Window, cx: &mut App| {
        let how = nav::how(event, cx);
        match &place {
            Some(place) => drop(nav::open_as(place.clone(), how, window, cx)),
            None => open_studio(named.clone(), how, window, cx),
        }
    };
    let aside = go.clone();
    div()
        .id((id, at))
        .role(if opens { Role::Link } else { Role::ListItem })
        .aria_label(SharedString::from(format!("{shown}, {}", bar.text)))
        .min_h(u(TARGET))
        .px(u(8.))
        .py(u(6.))
        .rounded(u(8.))
        .when(opens, |row| {
            row.tab_index(0)
                .cursor_pointer()
                .hover(move |row| row.bg(over))
                .focus_visible(move |row| row.shadow(ring))
                .on_click(go)
                .on_aux_click(move |event, window, cx| {
                    if event.is_middle_click() {
                        aside(event, window, cx);
                    }
                })
        })
        .child(
            div()
                .flex()
                .items_baseline()
                .justify_between()
                .gap(u(12.))
                .child(div().min_w_0().truncate().label_words().text_color(look.text).child(shown))
                .child(div().flex_none().small_words().text_color(look.muted).child(bar.text)),
        )
        .child(
            div()
                .mt(u(6.))
                .h(u(6.))
                .rounded_full()
                .bg(look.control)
                .child(div().h_full().rounded_full().bg(look.accent).w(relative(filled as f32))),
        )
        .test_support()
        .into_any_element()
}

impl Focusable for Statistics {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Page for Statistics {
    fn rolls(&self) -> Vec<Glide> {
        vec![self.track.glide()]
    }

    fn shown_again(&mut self, _: &Place, _: &mut Window, cx: &mut Context<Self>) {
        cx.notify();
    }

    fn refresh(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.stats.again(cx);
    }

    fn to_top(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.track.to_top(window, cx)
    }
}

impl Render for Statistics {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = look::of(cx).clone();
        let space = Space::of(window);
        let got = self.stats.look(cx);
        let stats = got.data().cloned();
        self.follow_scroll(stats.is_some(), cx);
        let view = cx.entity();
        let again = || {
            let view = view.clone();
            move |_: &ClickEvent, _: &mut Window, cx: &mut App| view.update(cx, |page, cx| page.stats.again(cx))
        };
        let failed = |line: SharedString| {
            empty(BROKEN, "Couldn't load your statistics")
                .line(line)
                .button(button("stats-again", "Try again").main().on_click(again()))
                .into_any_element()
        };
        let lit = takes_over("stats-here", stats.is_some(), window, cx);
        let body = match (&got, &stats) {
            (_, Some(stats)) if stats_empty(stats) => empty("chart-column", EMPTY.0).line(EMPTY.1).into_any_element(),
            (_, Some(stats)) => self.body(stats, space, &look, window, cx),
            (Got::Failed(fault), _) => failed(fault.words.clone().into()),
            (Got::Away, _) => failed("Yoru isn't answering.".into()),
            _ => waiting(space),
        };
        let old = matches!(got, Got::Old(_, Why::Failed(_))).then(|| {
            let old = notice("stats-old", Tone::Wait, REFRESH_FAILED)
                .button(button("stats-again", "Try again").on_click(again()));
            div().pt(u(16.)).child(old)
        });
        let title = div()
            .id("page-title")
            .role(Role::Heading)
            .aria_level(1)
            .aria_label("Statistics")
            .title_words()
            .text_color(look.text)
            .child("Statistics");
        let page = div()
            .w_full()
            .flex()
            .flex_col()
            .child(div().min_h(u(56.)).flex().items_center().child(title))
            .child(slot("old", old))
            .child(div().pt(u(16.)).opacity(lit).child(body));
        let content = div()
            .w_full()
            .pt(u(BAR + 8.))
            .pb(u(64. + below(cx)))
            .pl(u(space.left()))
            .pr(u(space.class.side()))
            .child(page);
        div()
            .id("statistics")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|page, event: &KeyDownEvent, window, cx| {
                if page.track.scroll_key(&event.keystroke, window, cx) {
                    cx.stop_propagation();
                }
            }))
            .relative()
            .size_full()
            .child(self.track.draw("stats-scroll", content))
            .test_support()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_time_told_as_nothing_draws_no_bar() {
        assert_eq!([0., 4., 29.9, 30., 3600.].map(trace), [true, true, true, false, false]);
    }

    #[test]
    fn a_season_opens_its_shelf() {
        let Some(Place::Library(library)) = season_place("FALL 2023") else { panic!("no shelf") };
        assert_eq!((library.shelf.seasons, library.shelf.years), (vec!["FALL".to_string()], vec![2023]));
        assert!(season_place("Unknown").is_none() && season_place("FALL x").is_none());
    }

    #[test]
    fn a_genre_opens_its_shelf() {
        let Place::Library(library) = genre_place("Drama") else { panic!("no shelf") };
        assert_eq!(library.shelf.genres, ["Drama"]);
    }
}
