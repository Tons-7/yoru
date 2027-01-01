use std::sync::Arc;

use gpui::prelude::*;
use gpui::{
    AnyElement, App, ClickEvent, Context, Div, FocusHandle, Focusable, KeyDownEvent, Role, SharedString, TextRun,
    Window, div, font, px,
};
use gpui_kit::TestSupportExt as _;

use super::sheet::{self, Card, Go, Section, Shape, Sheet, initials};
use crate::images::picture;
use crate::look::{self, Class, Look, Words, u};
use crate::nav::{self, Spot, Top};
use crate::pages::Page;
use crate::pages::notices::strip::{Strip, Track, at, even};
use crate::parts::button::button;
use crate::parts::card::{CORNER, Tone, badge};
use crate::parts::controls::{notice, skeleton};
use crate::parts::empty::empty;
use crate::parts::glide::Glide;
use crate::parts::settle::{settle, slot, takes_over};
use crate::parts::{BAR, Space, TARGET, below, ring, tip};
use crate::server::people::{CharacterPage, Person};
use crate::server::{Fault, Trouble};
use crate::state::fetching::{CharacterOf, PersonOf};
use crate::state::links::from_mal;
use crate::state::places::Place;
use crate::state::store::{Change, Look as Got, Watch, Why, watch};
use crate::state::tabs::{How, Scroll};

const GAP: f32 = 16.;
const ROW_GAP: f32 = 20.;
const FACE_ROW: f32 = 64.;
const FACE_WIDE: f32 = 232.;
const FACE_MOST: f32 = 400.;
const LINES: usize = 5;
const ABOUT: (f32, f32) = (15., 22.);
const WIDEST: f32 = 768.;
const MOST_SECTIONS: usize = 4;
const HEAD: f32 = 44.;
const REFRESH_FAILED: &str = "Couldn't refresh. You see what was loaded before.";

enum Who {
    Person(i64, Watch<PersonOf>, Option<Arc<Person>>),
    Character(i64, Watch<CharacterOf>, Option<Arc<CharacterPage>>),
}

enum State {
    Loading,
    Shown,
    Stale,
    Failed(Arc<Fault>),
    Away,
}

struct Part {
    open: bool,
    at: usize,
    low: bool,
    focus: FocusHandle,
    strip: Strip,
}

pub struct People {
    spot: Spot,
    who: Who,
    sheet: Arc<Sheet>,
    parts: Vec<Part>,
    whole: bool,
    told: bool,
    track: Track,
    back_to: Option<f32>,
    focus: FocusHandle,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Grid {
    across: usize,
    wide: f32,
    art: f32,
    row: f32,
    gap: f32,
}

fn level(most: usize, count: usize) -> usize {
    if count <= most {
        return most;
    }
    let least = (most - most / 3).max(1);
    (least..=most).rev().find(|across| count.is_multiple_of(*across)).unwrap_or(most)
}

impl Grid {
    fn of(shape: Shape, count: usize, space: Space) -> Self {
        if shape == Shape::Faces {
            let across = level(space.columns(FACE_WIDE, 8.), count);
            let most = if count < across { FACE_MOST } else { f32::MAX };
            let wide = space.column(across, 8.).min(most);
            return Self { across, wide, art: 0., row: FACE_ROW, gap: 8. };
        }
        let least = if space.class == Class::XL { 152. } else { 116. };
        let across = space.columns(least, GAP);
        let wide = space.column(across, GAP);
        let art = (wide * 1.5).round();
        let words = if shape == Shape::Roles { 8. + 40. + 62. } else { 8. + 60. + 36. };
        Self { across, wide, art, row: art + words + ROW_GAP, gap: GAP }
    }

    fn rows(self, count: usize) -> usize {
        count.div_ceil(self.across.max(1))
    }
}

fn moved(key: &str, now: (usize, bool), count: usize, across: usize, low: bool) -> Option<(usize, bool)> {
    let last = count.checked_sub(1)?;
    let (at, under) = now;
    Some(match key {
        "left" => (at.saturating_sub(1), under),
        "right" => ((at + 1).min(last), under),
        "home" => (0, false),
        "end" => (last, false),
        "down" if low && !under => (at, true),
        "down" if at / across == last / across => return None,
        "down" => ((at + across).min(last), false),
        "up" if under => (at, false),
        "up" if at < across => return None,
        "up" => (at - across, low),
        _ => return None,
    })
}

fn open(go: &Go, how: How, window: &mut Window, cx: &mut App) {
    let mal = match go {
        Go::To(place) => {
            nav::open_as(place.clone(), how, window, cx);
            return;
        }
        Go::Mal(mal) => *mal,
    };
    let handle = window.window_handle();
    Change::new(move |yoru| match yoru.show_from_mal(mal) {
        Err(fault) if fault.trouble == Trouble::Missing => Ok(None),
        found => found.map(Some),
    })
    .failing("Couldn't open the show")
    .then(move |found, cx| {
        let place = from_mal(*found, mal);
        let _ = handle.update(cx, |_, window, cx| nav::open_as(place, how, window, cx));
    })
    .send(cx);
}

fn clicks(element: gpui::Stateful<Div>, go: Go) -> gpui::Stateful<Div> {
    let aside = go.clone();
    element.cursor_pointer().on_click(move |event, window, cx| open(&go, nav::how(event, cx), window, cx)).on_aux_click(
        move |event, window, cx| {
            if event.is_middle_click() {
                open(&aside, nav::how(event, cx), window, cx);
            }
        },
    )
}

fn letters(name: &str, size: f32, look: &Look) -> impl Fn(&mut Window, &mut App) -> Div + use<> {
    let (words, ink) = (SharedString::from(initials(name)), look.muted);
    move |_, _| {
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .title_face()
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .text_size(u(size))
            .line_height(u(size * 1.2))
            .text_color(ink)
            .child(words.clone())
    }
}

fn long(text: &str, width: f32, window: &Window) -> bool {
    let one = f32::from(window.rem_size()) / 16.;
    let run = TextRun {
        len: text.len(),
        font: font(look::TEXT),
        color: gpui::black(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let (size, wide) = (px(ABOUT.0 * one), px(width * one));
    let shaped = window.text_system().shape_text(text.to_string().into(), size, &[run], Some(wide), None);
    shaped.is_ok_and(|lines| lines.iter().map(|line| line.wrap_boundaries.len() + 1).sum::<usize>() > LINES)
}

impl People {
    pub fn new(place: &Place, spot: Spot, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let who = match place {
            Place::Character(id) => Who::Character(*id, watch(CharacterOf(*id), cx), None),
            Place::Person(id) => Who::Person(*id, watch(PersonOf(*id), cx), None),
            _ => Who::Person(0, watch(PersonOf(0), cx), None),
        };
        let track = Track::new(cx.entity_id());
        let back = spot.scroll(cx).offset;
        let opened = spot.note("open", cx);
        let parts = (0..MOST_SECTIONS).map(|part| Part {
            open: opened.contains(&part.to_string()),
            at: 0,
            low: false,
            focus: cx.focus_handle().tab_stop(true),
            strip: Strip::new(&track),
        });
        let page = Self {
            parts: parts.collect(),
            spot,
            who,
            sheet: Arc::default(),
            whole: spot.note("about", cx) == "1",
            told: false,
            track,
            back_to: (back < 0.).then_some(back),
            focus: cx.focus_handle(),
        };
        for (part, held) in page.parts.iter().enumerate() {
            let shown =
                move |page: &mut Self, window: &mut Window, cx: &mut Context<Self>| page.reveal(part, window, cx);
            cx.on_focus(&held.focus, window, shown).detach();
        }
        page
    }

    fn reveal(&mut self, part: usize, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(section), Some(held)) = (self.sheet.sections.get(part), self.parts.get(part)) else { return };
        if window.last_input_was_keyboard() {
            let grid = Grid::of(section.shape, section.cards.len(), Space::of(window));
            let top = (held.at / grid.across) as f32 * grid.row;
            held.strip.show(top, top + grid.row, window, cx);
        }
        cx.notify();
    }

    fn again(&self, cx: &mut App) {
        match &self.who {
            Who::Person(_, told, _) => told.again(cx),
            Who::Character(_, told, _) => told.again(cx),
        }
    }

    fn learn(&mut self, cx: &mut Context<Self>) -> State {
        let (state, new) = match &mut self.who {
            Who::Person(_, told, held) => {
                let (state, data) = split(told.look(cx));
                let new = data.filter(|data| !held.as_ref().is_some_and(|held| Arc::ptr_eq(held, data)));
                let sheet = new.as_ref().map(|person| sheet::person(person));
                if new.is_some() {
                    *held = new;
                }
                (state, sheet)
            }
            Who::Character(_, told, held) => {
                let (state, data) = split(told.look(cx));
                let new = data.filter(|data| !held.as_ref().is_some_and(|held| Arc::ptr_eq(held, data)));
                let sheet = new.as_ref().map(|one| sheet::character(one));
                if new.is_some() {
                    *held = new;
                }
                (state, sheet)
            }
        };
        if let Some(sheet) = new {
            let (spot, name, cover) = (self.spot, sheet.name.clone(), sheet.image.clone().unwrap_or_default());
            cx.defer(move |cx| spot.call(&name, &cover, cx));
            self.sheet = Arc::new(sheet);
        }
        state
    }

    fn toggle(&mut self, part: usize, by_key: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(section) = self.sheet.sections.get(part) else { return };
        let cap = section.limit(Grid::of(section.shape, section.cards.len(), Space::of(window)).across);
        let held = &mut self.parts[part];
        held.open = !held.open;
        if held.open {
            if by_key {
                (held.at, held.low) = (cap, false);
                held.focus.focus(window, cx);
            }
        } else {
            (held.at, held.low) = (held.at.min(cap.saturating_sub(1)), false);
            held.strip.show(-HEAD, 0., window, cx);
        }
        let open = self.parts.iter().enumerate().filter(|(_, part)| part.open);
        let open: String = open.map(|(at, _)| at.to_string()).collect();
        self.spot.keep("open", &open, cx);
        cx.notify();
    }

    fn key(&mut self, part: usize, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let sheet = self.sheet.clone();
        let (Some(section), Some(held)) = (sheet.sections.get(part), self.parts.get_mut(part)) else { return };
        if !held.focus.is_focused(window) {
            return;
        }
        let press = &event.keystroke;
        let grid = Grid::of(section.shape, section.cards.len(), Space::of(window));
        let count = section.shown(held.open, grid.across);
        held.at = held.at.min(count.saturating_sub(1));
        let card = section.cards.get(held.at);
        if press.key == "enter" {
            let go = card.and_then(|card| if held.low { card.show.as_ref() } else { card.go.as_ref() });
            let how = match (press.modifiers.secondary(cx), press.modifiers.shift) {
                (true, true) => How::Front,
                (true, false) => How::Behind,
                _ => How::Here,
            };
            if let Some(go) = go {
                cx.stop_propagation();
                open(go, how, window, cx);
            }
            return;
        }
        if press.modifiers.modified() {
            return;
        }
        let low = section.shape == Shape::Roles;
        let Some(to) = moved(&press.key, (held.at, held.low), count, grid.across, low) else { return };
        cx.stop_propagation();
        (held.at, held.low) = to;
        let top = (to.0 / grid.across) as f32 * grid.row;
        held.strip.show(top, top + grid.row, window, cx);
        cx.notify();
    }

    fn head(&self, sheet: &Sheet, space: Space, look: &Look, window: &Window, cx: &Context<Self>) -> AnyElement {
        let small = matches!(space.class, Class::S | Class::M);
        let (wide, tall) = if small { (120., 180.) } else { (176., 264.) };
        let room = (space.content - wide - 24.).clamp(120., WIDEST);
        let words = sheet.safe.as_ref().filter(|_| !self.told).unwrap_or(&sheet.about);
        let cut = !words.is_empty() && long(words, room, window);
        let hides = sheet.safe.is_some();
        let art = picture(sheet.image.clone().map(SharedString::from))
            .missing(letters(&sheet.name, 36., look))
            .flex_none()
            .w(u(wide))
            .h(u(tall))
            .rounded(u(CORNER))
            .bg(look.card);
        let name = SharedString::from(sheet.name.clone());
        let title = div()
            .id("page-title")
            .role(Role::Heading)
            .aria_level(1)
            .aria_label(name.clone())
            .show_words(space.class)
            .text_color(look.text)
            .child(name)
            .test_support();
        let line = |words: &str| div().pt(u(4.)).body_words().text_color(look.muted).child(words.to_string());
        let about = div()
            .id("about")
            .max_w(u(WIDEST))
            .pt(u(12.))
            .child(settle(
                "about-words",
                self.whole as u64 + 2 * self.told as u64,
                div()
                    .text_size(u(ABOUT.0))
                    .line_height(u(ABOUT.1))
                    .text_color(look.body)
                    .when(!self.whole, |text| text.line_clamp(LINES).text_ellipsis())
                    .child(words.clone()),
            ))
            .when(cut || hides, |all| {
                let words = if self.whole { "Show less" } else { "Show more" };
                let turn = cx.listener(|page, _: &ClickEvent, _, cx| {
                    page.whole = !page.whole;
                    page.spot.keep("about", if page.whole { "1" } else { "" }, cx);
                    cx.notify();
                });
                let tell = cx.listener(|page, _: &ClickEvent, _, cx| {
                    page.told = !page.told;
                    page.whole |= page.told;
                    cx.notify();
                });
                let (secret, sign) = if self.told { ("Hide spoilers", "eye-off") } else { ("Show spoilers", "eye") };
                all.child(
                    div()
                        .pt(u(4.))
                        .ml(u(-16.))
                        .flex()
                        .when(cut, |line| {
                            line.child(button("about-more", words).plain().opens(self.whole).on_click(turn))
                        })
                        .when(hides, |line| {
                            line.child(button("about-spoilers", secret).plain().icon(sign).on_click(tell))
                        }),
                )
            });
        div()
            .flex()
            .items_start()
            .gap(u(24.))
            .child(art)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(title)
                    .when(!sheet.native.is_empty(), |all| all.child(line(&sheet.native)))
                    .when(!sheet.facts.is_empty(), |all| all.child(line(&sheet.facts)))
                    .when(!words.is_empty() || hides, |all| all.child(about)),
            )
            .into_any_element()
    }

    fn section(
        &self,
        part: usize,
        section: &Section,
        space: Space,
        look: &Look,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let held = &self.parts[part];
        let grid = Grid::of(section.shape, section.cards.len(), space);
        let shown = section.shown(held.open, grid.across);
        let current = held.at.min(shown.saturating_sub(1));
        let tops = even(grid.rows(shown), grid.row);
        let lit = held.focus.is_focused(window) && window.last_input_was_keyboard();
        let rows: Vec<_> = held
            .strip
            .seen(&tops, window)
            .map(|row| {
                let first = row * grid.across;
                let cards = (first..(first + grid.across).min(shown)).map(|index| {
                    let on = (lit && index == current).then_some(held.low);
                    draw(section, index, grid, on, look, cx)
                });
                at(tops[row], grid.row, div().flex().items_start().gap(u(grid.gap)).children(cards.collect::<Vec<_>>()))
            })
            .collect();
        let more = section.button(held.open, grid.across).map(|words| {
            let turn = cx.listener(move |page, event: &ClickEvent, window, cx| {
                page.toggle(part, event.is_keyboard(), window, cx);
            });
            let button = button(("all", part), words).plain().name(format!("{words}, {}", section.title));
            let button = div().flex().child(button.opens(held.open).on_click(turn));
            self.track.hold(("all-held", part), button, window, cx).flex_none().mr(u(-16.))
        });
        let head = div()
            .h(u(HEAD))
            .flex()
            .items_center()
            .gap(u(8.))
            .child(
                div()
                    .id(section.id)
                    .role(Role::Heading)
                    .aria_level(2)
                    .aria_label(section.title)
                    .section_words()
                    .text_color(look.text)
                    .child(section.title),
            )
            .child(div().flex_1().body_words().text_color(look.muted).child(section.cards.len().to_string()))
            .children(more);
        let cards = div()
            .id(("cards", part))
            .role(Role::List)
            .aria_label(section.title)
            .track_focus(&held.focus)
            .tab_index(0)
            .on_key_down(cx.listener(move |page, event, window, cx| page.key(part, event, window, cx)))
            .child(held.strip.draw(tops.last().copied().unwrap_or_default(), rows))
            .test_support();
        div().child(head).child(settle(("cards-fold", part), held.open, cards)).into_any_element()
    }

    fn lost(&self, state: &State, cx: &Context<Self>) -> AnyElement {
        let again = button("people-again", "Try again").main();
        let again = again.on_click(cx.listener(|page, _, _, cx| page.again(cx)));
        let known = match self.who {
            Who::Person(id, ..) | Who::Character(id, ..) => id > 0,
        };
        let unknown = if matches!(self.who, Who::Person(..)) { "Unknown person" } else { "Unknown character" };
        let back = button("go-back", "Go back").on_click(|_, window, cx| {
            if !nav::back(window, cx) {
                nav::open(Place::Home, window, cx);
            }
        });
        match state {
            _ if !known => empty("circle-alert", unknown).button(back),
            State::Failed(fault) if fault.trouble == Trouble::Missing => {
                empty("circle-alert", fault.words.clone()).button(back)
            }
            State::Failed(fault) => {
                empty("cloud-off", "Couldn't load this page").line(fault.words.clone()).button(again)
            }
            _ => empty("cloud-off", "Couldn't load this page").line("Yoru isn't answering.").button(again),
        }
        .into_any_element()
    }

    fn waiting(&self, space: Space) -> AnyElement {
        let small = matches!(space.class, Class::S | Class::M);
        let (wide, tall) = if small { (120., 180.) } else { (176., 264.) };
        let grid = Grid::of(Shape::Shows, 0, space);
        let words = div()
            .flex_1()
            .flex()
            .flex_col()
            .gap(u(12.))
            .child(skeleton("name-waits").block(256., 36.))
            .child(skeleton("facts-wait").block(160., 16.))
            .child(skeleton("about-waits").block((space.content - wide - 24.).clamp(120., WIDEST), 72.));
        div()
            .flex()
            .flex_col()
            .gap(u(space.class.between_blocks()))
            .child(
                div()
                    .flex()
                    .gap(u(24.))
                    .child(div().flex_none().w(u(wide)).child(skeleton("face-waits").block(wide, tall)))
                    .child(words.min_w_0()),
            )
            .child(skeleton("cards-wait").covers(grid.wide, grid.across * 3))
            .into_any_element()
    }

    fn follow_scroll(&mut self, cx: &mut Context<Self>) {
        if let Some(back) = self.back_to
            && !self.sheet.name.is_empty()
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

fn split<T: Send + Sync + 'static>(got: Got<T>) -> (State, Option<Arc<T>>) {
    match got {
        Got::Loading => (State::Loading, None),
        Got::Shown(data) => (State::Shown, Some(data)),
        Got::Old(data, Why::Failed(_)) => (State::Stale, Some(data)),
        Got::Old(data, _) => (State::Shown, Some(data)),
        Got::Failed(fault) => (State::Failed(fault), None),
        Got::Away => (State::Away, None),
    }
}

fn draw(section: &Section, index: usize, grid: Grid, on: Option<bool>, look: &Look, cx: &App) -> AnyElement {
    let card = &section.cards[index];
    if section.shape == Shape::Faces {
        return face(section.id, index, card, grid, on.is_some(), look);
    }
    let (over, lines) = (look.accent_text, if section.shape == Shape::Roles { 2 } else { 3 });
    let (ring_card, ring_show) = (ring(look), ring(look));
    let image = card.image.clone().map(SharedString::from);
    let art = div()
        .relative()
        .w_full()
        .h(u(grid.art))
        .rounded(u(CORNER))
        .bg(look.card)
        .child(picture(image).missing(letters(&card.name, 24., look)).absolute().inset_0().rounded(u(CORNER)))
        .when(!card.badge.is_empty(), |art| {
            art.child(div().absolute().left(u(8.)).top(u(8.)).child(badge(card.badge, Tone::Plain, cx)))
        });
    let spoken = if card.badge.is_empty() { card.name.clone() } else { format!("{}, {}", card.name, card.badge) };
    let main = div()
        .id((section.id, index))
        .role(Role::Link)
        .aria_label(SharedString::from(spoken))
        .w_full()
        .rounded(u(CORNER))
        .text_color(look.text)
        .hover(move |card| card.text_color(over))
        .when(on == Some(false), |card| card.shadow(ring_card))
        .child(art)
        .child(div().pt(u(8.)).child(div().label_words().line_clamp(lines).text_ellipsis().child(card.name.clone())))
        .tooltip(tip(card.name.clone()));
    let main = match card.go.clone() {
        Some(go) => clicks(main, go).test_support().into_any_element(),
        None => main.test_support().into_any_element(),
    };
    let words = div().small_words().text_color(look.muted);
    let under = match card.show.clone() {
        _ if card.under.is_empty() => None,
        None => Some(words.line_clamp(2).text_ellipsis().child(card.under.clone()).into_any_element()),
        Some(show) => {
            let more = card.more.clone();
            let link = div()
                .id(SharedString::from(format!("{}-show-{index}", section.id)))
                .role(Role::Link)
                .aria_label(SharedString::from(card.under.clone()))
                .min_h(u(TARGET))
                .pt(u(4.))
                .rounded(u(6.))
                .small_words()
                .text_color(look.muted)
                .hover(move |link| link.text_color(over))
                .when(on == Some(true), |link| link.shadow(ring_show))
                .child(div().line_clamp(if more.is_empty() { 3 } else { 2 }).text_ellipsis().child(card.under.clone()))
                .when(!more.is_empty(), |link| link.child(more));
            Some(clicks(link, show).test_support().into_any_element())
        }
    };
    div().flex_none().w(u(grid.wide)).child(main).children(under).into_any_element()
}

fn face(id: &'static str, index: usize, card: &Card, grid: Grid, on: bool, look: &Look) -> AnyElement {
    let (over, ring) = (look.hover_row, ring(look));
    let row = div()
        .id((id, index))
        .aria_label(SharedString::from(format!("{}, {}", card.name, card.under)))
        .flex_none()
        .w(u(grid.wide))
        .h(u(FACE_ROW - 8.))
        .pl(u(8.))
        .pr(u(16.))
        .flex()
        .items_center()
        .gap(u(12.))
        .rounded(u(12.))
        .bg(look.card)
        .when(look.outline > 0., |row| row.border_1().border_color(look.line))
        .when(on, |row| row.shadow(ring))
        .child(
            picture(card.image.clone().map(SharedString::from))
                .from_top()
                .missing(letters(&card.name, 14., look))
                .size(u(40.))
                .flex_none()
                .rounded_full()
                .bg(look.control),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(div().label_words().text_color(look.text).truncate().child(card.name.clone()))
                .child(div().small_words().text_color(look.muted).truncate().child(card.under.clone())),
        );
    match card.go.clone() {
        Some(go) => clicks(row.role(Role::Link).hover(move |row| row.bg(over)), go).test_support().into_any_element(),
        None => row.role(Role::ListItem).test_support().into_any_element(),
    }
}

impl Focusable for People {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Page for People {
    fn rolls(&self) -> Vec<Glide> {
        vec![self.track.glide()]
    }

    fn shown_again(&mut self, _: &Place, _: &mut Window, cx: &mut Context<Self>) {
        cx.notify();
    }

    fn refresh(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.again(cx);
    }

    fn to_top(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.track.to_top(window, cx)
    }
}

impl Render for People {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = look::of(cx).clone();
        let space = Space::of(window);
        let state = self.learn(cx);
        self.follow_scroll(cx);
        let sheet = self.sheet.clone();
        let waits = matches!(state, State::Loading);
        let lit = takes_over("people-here", !waits, window, cx);
        let body = match &state {
            State::Shown | State::Stale => {
                let sections = sheet.sections.iter().enumerate().take(MOST_SECTIONS);
                let sections: Vec<_> =
                    sections.map(|(part, section)| self.section(part, section, space, &look, window, cx)).collect();
                let between = u(space.class.between_blocks());
                let old = matches!(state, State::Stale).then(|| {
                    let again = cx.listener(|page: &mut Self, _: &ClickEvent, _: &mut Window, cx| page.again(cx));
                    let old = notice("people-old", Tone::Wait, REFRESH_FAILED)
                        .button(button("people-again", "Try again").on_click(again));
                    div().pb(between).child(old)
                });
                let whole = div().flex().flex_col().gap(between);
                let whole = whole.child(self.head(&sheet, space, &look, window, cx)).children(sections);
                div().child(slot("old", old)).child(whole).into_any_element()
            }
            State::Loading => self.waiting(space),
            _ => self.lost(&state, cx),
        };
        let content = div()
            .w_full()
            .pt(u(BAR + 16.))
            .pb(u(64. + below(cx)))
            .pl(u(space.left()))
            .pr(u(space.class.side()))
            .child(div().w_full().opacity(lit).child(body));
        div()
            .id("people")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|page, event: &KeyDownEvent, window, cx| {
                if page.track.scroll_key(&event.keystroke, window, cx) {
                    cx.stop_propagation();
                }
            }))
            .relative()
            .size_full()
            .child(self.track.draw("people-scroll", content))
            .test_support()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn faces_fill_their_last_line_when_they_can() {
        assert_eq!(
            [(6, 10), (5, 8), (6, 12), (6, 11), (4, 10), (6, 4), (1, 3)].map(|(most, count)| level(most, count)),
            [5, 4, 6, 6, 4, 6, 1]
        );
    }

    #[test]
    fn arrows_walk_cards_and_the_show_under_them() {
        assert_eq!(moved("right", (0, false), 5, 3, true), Some((1, false)));
        assert_eq!(moved("down", (1, false), 5, 3, true), Some((1, true)));
        assert_eq!(moved("down", (1, true), 5, 3, true), Some((4, false)));
        assert_eq!(moved("down", (2, true), 5, 3, true), Some((4, false)));
        assert_eq!(moved("down", (4, true), 5, 3, true), None);
        assert_eq!(moved("up", (4, false), 5, 3, true), Some((1, true)));
        assert_eq!(moved("up", (1, true), 5, 3, true), Some((1, false)));
        assert_eq!(moved("up", (1, false), 5, 3, true), None);
        assert_eq!(moved("down", (0, false), 5, 3, false), Some((3, false)));
        assert_eq!(moved("end", (0, true), 5, 3, true), Some((4, false)));
        assert_eq!(moved("down", (0, false), 0, 3, true), None);
    }
}
