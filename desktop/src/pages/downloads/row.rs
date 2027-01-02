use std::rc::Rc;

use gpui::prelude::*;
use gpui::{
    AnyElement, App, Context, Div, ElementId, HighlightStyle, Hsla, MouseButton, Role, SharedString, StyledText,
    Toggled, Window, canvas, div, relative,
};
use gpui_kit::TestSupportExt as _;

use super::Downloads;
use super::board::{Body, GAP, Head, Line, Shape};
use super::face::{BAR, Face, Fit, Ink, LONGEST, TAP, Tap, taps, wrapping};
use crate::images::picture;
use crate::look::{self, Look, Words, u};
use crate::nav;
use crate::parts::button::button;
use crate::parts::card::place_line;
use crate::parts::{NARROW, TARGET, icon, ring_inside, tip};
use crate::rules::downloads::{Card, GroupKind, Item, Moment, Row};
use crate::server::downloads::QueueState;
use crate::state::places::{Place, Settings, Tab};

pub const AFTER: f32 = 20.;
const SIDE: f32 = 12.;
const BETWEEN: f32 = 16.;
const DISC: f32 = 32.;
const LARGE_DISC: f32 = 40.;
const FACES: f32 = 0.2;

#[derive(Clone)]
pub struct Carried {
    pub id: String,
    pub name: SharedString,
}

impl Render for Carried {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = look::of(cx);
        div()
            .h(u(TARGET))
            .max_w(u(360.))
            .px(u(14.))
            .flex()
            .items_center()
            .gap(u(8.))
            .rounded(u(12.))
            .bg(look.float)
            .border_1()
            .border_color(look.accent_text)
            .shadow(look.floating())
            .text_face()
            .label_words()
            .text_color(look.text)
            .child(icon("grip-vertical").size(u(18.)).text_color(look.muted))
            .child(div().truncate().child(self.name.clone()))
    }
}

pub fn lane_id(line: &Line) -> Option<String> {
    match &line.body {
        Body::Entry(entry) => entry.position.and_then(|_| entry.item.line_id()),
        Body::Run(run, true) if run.waiting => Some(run.key.clone()),
        _ => None,
    }
}

pub fn grip_id(line: &Line) -> Option<String> {
    lane_id(line).filter(|_| matches!(line.body, Body::Entry(_)))
}

fn picture_size(line: &Line, fit: Fit) -> (f32, f32) {
    match &line.body {
        Body::Entry(_) if line.nested() => fit.nested,
        Body::Entry(_) | Body::Hold(_) => fit.picture,
        Body::Offer(_) => fit.offer,
        Body::Done(_) => (30., 42.),
        _ => fit.cover,
    }
}

pub fn before_words(line: &Line, fit: Fit) -> f32 {
    let grip = if grip_id(line).is_some() { TAP } else { SIDE };
    grip + picture_size(line, fit).0 + BETWEEN
}

fn written((size, line): (f32, f32)) -> Div {
    div().text_size(u(size)).line_height(u(line))
}

fn cover(line: &Line) -> Option<String> {
    match &line.body {
        Body::Entry(entry) => entry
            .item
            .row()
            .and_then(|row| row.cover.clone())
            .or_else(|| entry.item.wish().and_then(|wish| wish.cover.clone())),
        Body::Pack(pack) => pack.cover.clone(),
        Body::Run(run, _) => run.cover.clone(),
        Body::Show(show, _) => show.cover.clone(),
        Body::Hold(hold) => hold.cover.clone(),
        Body::Offer(offer) => offer.cover.clone(),
        Body::Later(later) => later.cover.clone(),
        Body::Done(one) => one.cover.clone(),
        _ => None,
    }
}

pub fn show_of(line: &Line) -> i64 {
    match &line.body {
        Body::Entry(entry) => entry.item.anime_id(),
        Body::Pack(pack) => pack.anime_id,
        Body::Run(run, _) => run.anime_id,
        Body::Show(show, _) => show.anime_id,
        Body::Hold(hold) => hold.anime_id,
        Body::Offer(offer) => offer.anime_id,
        Body::Later(later) => later.anime_id,
        Body::Done(one) => one.anime_id,
        _ => 0,
    }
}

pub fn pick_keys(line: &Line) -> Vec<String> {
    line.finished().iter().filter(|row| !row.pinned).map(|row| row.key.clone()).collect()
}

fn moves(line: &Line) -> bool {
    match line.item() {
        Some(Item::Download(row, _)) => !row.paused && !row.waiting,
        Some(Item::Wish(wish, _)) => wish.state == QueueState::Active,
        None => false,
    }
}

fn ink(ink: Ink, look: &Look) -> Hsla {
    match ink {
        Ink::Accent => look.accent_text,
        Ink::Wait => look.wait,
        Ink::Bad => look.bad,
        Ink::Muted => look.muted,
    }
}

fn box_of(on: bool, some: bool, look: &Look) -> impl IntoElement + use<> {
    let full = on || some;
    div()
        .size(u(24.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(u(6.))
        .border_2()
        .border_color(if full { look.accent } else { look.muted })
        .when(full, |tick| {
            let sign = if on { "check" } else { "minus" };
            tick.bg(look.accent).child(icon(sign).size(u(16.)).text_color(look.on_accent))
        })
}

fn thin_bar(percent: f64, colour: Hsla, back: Hsla) -> impl IntoElement {
    let share = (percent / 100.).clamp(0., 1.) as f32;
    div().h(u(BAR)).flex().items_center().child(
        div()
            .id("progress")
            .role(Role::ProgressIndicator)
            .aria_label("Downloaded")
            .aria_numeric_value(percent.floor())
            .aria_min_numeric_value(0.)
            .aria_max_numeric_value(100.)
            .w_full()
            .h(u(4.))
            .rounded_full()
            .overflow_hidden()
            .bg(back)
            .child(div().h_full().rounded_full().w(relative(share)).bg(colour)),
    )
}

pub fn count_words(lines: &[Line], at: usize) -> (usize, usize) {
    let stops = lines.iter().filter(|line| line.stops()).count();
    let before = lines[..at.min(lines.len())].iter().filter(|line| line.stops()).count();
    (before + 1, stops)
}

impl Downloads {
    pub(super) fn draw(
        &mut self,
        column: usize,
        range: std::ops::Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let wide = self.list_width(column);
        let one = |at: usize| {
            let row = self.one(column, at, wide, window, cx);
            let own = &self.columns[column];
            match own.lines.get(at) {
                Some(line) => own.moves.put(&line.key, row),
                None => row,
            }
        };
        range.map(one).collect()
    }

    fn one(&mut self, column: usize, at: usize, wide: f32, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let own = &self.columns[column];
        let (Some(line), Some(size)) = (own.lines.get(at).cloned(), own.sizes.get(at)) else {
            return div().into_any_element();
        };
        let face = own.faces.get(at).cloned().unwrap_or_default();
        let shell = div().w(u(wide)).h(size.height);
        match &line.body {
            Body::Group(head) => shell.child(self.group(head, wide < NARROW, cx)).into_any_element(),
            Body::Tools => shell.child(self.shelf_tools(wide < NARROW, cx)).into_any_element(),
            Body::End => shell.into_any_element(),
            _ => {
                let place = count_words(&own.lines, at);
                let row = self.card(&line, &face, wide, place, window, cx);
                let gap = if matches!(line.shape, Shape::Alone | Shape::Bottom) { GAP } else { 0. };
                shell.pb(u(gap)).child(row).into_any_element()
            }
        }
    }

    fn group(&self, head: &Head, narrow: bool, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let look = look::of(cx);
        let failed = self.sections.failed.clone();
        let under = matches!(head.kind, Some(GroupKind::Kept | GroupKind::NotKept));
        let id = SharedString::from(format!("group-{}", head.title));
        let words = SharedString::from(head.title.clone());
        let note = (!narrow && !head.note.is_empty())
            .then(|| div().h(u(22.)).small_words().text_color(look.muted).truncate().child(head.note.clone()));
        let below = narrow.then(|| {
            head.under()
                .map(|words| div().small_words().text_color(look.muted).child(words.clone()))
                .collect::<Vec<_>>()
        });
        div()
            .id(id)
            .role(Role::Heading)
            .aria_level(if under { 3 } else { 2 })
            .aria_label(words.clone())
            .pt(u(16.))
            .flex()
            .flex_col()
            .child(
                div()
                    .h(u(TARGET))
                    .flex()
                    .items_center()
                    .gap(u(10.))
                    .child(
                        div()
                            .map(|name| if under { name.strong_words() } else { name.section_words() })
                            .text_color(look.text)
                            .child(words),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .small_words()
                            .text_color(look.muted)
                            .when(!narrow, |line| line.child(head.meta.clone())),
                    )
                    .when(head.retry, |line| {
                        line.child(button("try-all", "Try all again").icon("refresh-cw").on_click(move |_, _, cx| {
                            super::acts::try_all(crate::rules::downloads::retry_all(&failed), cx);
                        }))
                    })
                    .when(head.change, |line| {
                        line.child(button("change-tidy", "Change").plain().on_click(|_, window, cx| {
                            let settings = Settings { tab: Some(Tab::Storage), ..Settings::default() };
                            nav::open(Place::Settings(settings), window, cx);
                        }))
                    })
                    .when(head.clear, |line| {
                        let clear = cx.listener(|page, _, _, cx| {
                            super::log::log(cx).update(cx, |log, cx| {
                                log.dismiss_all();
                                cx.notify();
                            });
                            page.rebuild(cx);
                        });
                        let tip = "Hide this list. The episodes stay.";
                        line.child(button("clear-done", "Clear").plain().tip(tip).on_click(clear))
                    }),
            )
            .children(note)
            .children(below.into_iter().flatten())
            .test_support()
    }

    fn still(&self, line: &Line, card: &Card, fit: Fit, cx: &mut Context<Self>) -> AnyElement {
        let look = look::of(cx).clone();
        let (width, height) = picture_size(line, fit);
        let own = card.look.as_ref();
        let hidden = own.is_some_and(|look| look.hidden);
        let still = own.and_then(|look| look.still.clone());
        let down = if still.is_some() { 0.5 } else { FACES };
        let url = still.or_else(|| cover(line)).map(SharedString::from);
        let quiet = look.quiet;
        let shown =
            picture(url).at(0.5, down).w(u(width)).h(u(height)).rounded(u(8.)).bg(look.control).missing(move |_, _| {
                div()
                    .size_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(icon("film").size(u(20.)).text_color(quiet))
            });
        let shown = if hidden { shown.soft() } else { shown };
        let seen = own.filter(|look| look.percent > 0.).map(|look| place_line((look.percent / 100.) as f32, cx));
        let key = line.key.clone();
        let play = card.play.is_some() && !self.picked.on && line.gone.is_empty() && width > 60.;
        let base = div().relative().flex_none().w(u(width)).h(u(height)).rounded(u(8.)).overflow_hidden().child(shown);
        let base = base.children(seen);
        if !play {
            return base.into_any_element();
        }
        base.id("play")
            .group("play")
            .role(Role::Button)
            .aria_label(format!("Play {}", card.name))
            .cursor_pointer()
            .child(
                div().absolute().inset_0().flex().items_center().justify_center().child(
                    div()
                        .size(u(if fit == Fit::of(f32::MAX) { LARGE_DISC } else { DISC }))
                        .rounded_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .bg(gpui::black().opacity(0.6))
                        .group_hover("play", |disc| disc.bg(gpui::black().opacity(0.85)))
                        .child(icon("play").size(u(16.)).text_color(gpui::white())),
                ),
            )
            .on_click(cx.listener(move |page, _, window, cx| {
                cx.stop_propagation();
                page.press(&key, super::face::Press::Do(crate::actions::Action::Play), window, cx);
            }))
            .test_support()
            .into_any_element()
    }

    fn heads(&self, line: &Line, card: &Card, fit: Fit, cx: &mut Context<Self>) -> Div {
        let look = look::of(cx);
        let id = show_of(line);
        let strong = || {
            let words = div().strong_words().text_size(u(fit.title.0)).line_height(u(fit.title.1));
            words.min_w_0().h(u(fit.title.1)).text_color(look.text).truncate()
        };
        let named = card.look.as_ref().map(|look| look.title.clone()).filter(|title| !title.is_empty());
        let episode = match named {
            Some(title) if !card.episode.is_empty() => format!("{} · {title}", card.episode),
            _ => card.episode.clone(),
        };
        let badges = card.badges.iter().map(|words| {
            let ink = if *words == "Playing" { look.on_tint } else { look.good };
            let fill = if *words == "Playing" { look.tint } else { look.control };
            div()
                .flex_none()
                .h(u(20.))
                .px(u(8.))
                .rounded_full()
                .flex()
                .items_center()
                .bg(fill)
                .tiny_words()
                .text_color(ink)
                .child(*words)
        });
        if line.nested() {
            let words = if episode.is_empty() { card.file.clone() } else { episode };
            return div().flex().items_center().gap(u(8.)).child(strong().child(words)).children(badges);
        }
        let title = strong().child(card.title.clone());
        let title = if id == 0 || self.picked.on {
            title.into_any_element()
        } else {
            let place = Place::Show(id);
            title
                .id("title")
                .role(Role::Link)
                .aria_label(format!("Open {}", card.title))
                .cursor_pointer()
                .hover(|words| words.underline())
                .on_click(move |event, window, cx| {
                    cx.stop_propagation();
                    nav::open_as(place.clone(), nav::how(event, cx), window, cx);
                })
                .test_support()
                .into_any_element()
        };
        div().flex().flex_col().child(div().flex().items_center().gap(u(8.)).child(title).children(badges)).when(
            !episode.is_empty(),
            |all| {
                let words = written(fit.under).h(u(fit.under.1));
                all.child(words.text_color(look.body).truncate().child(episode))
            },
        )
    }

    fn words(&self, line: &Line, face: &Face, fit: Fit, cx: &mut Context<Self>) -> Div {
        let look = look::of(cx).clone();
        let under = || written(fit.under).h(u(fit.under.1));
        let card = &face.card;
        let gone = !line.gone.is_empty();
        let colour = if !card.error.is_empty() {
            look.bad_mark
        } else if moves(line) {
            look.accent
        } else {
            look.muted
        };
        let status = if gone { line.gone.clone() } else { card.status.clone() };
        let seen = (!card.seen.is_empty()).then(|| {
            let colour = if card.seen == "Watched" { look.good } else { look.accent_text };
            let more = if card.details.is_empty() { "" } else { " · " };
            div().flex_none().text_color(colour).child(format!("{}{more}", card.seen))
        });
        let details = (!card.details.is_empty() || seen.is_some()).then(|| {
            under()
                .flex()
                .min_w_0()
                .text_color(look.muted)
                .children(seen)
                .child(div().min_w_0().truncate().child(card.details.clone()))
        });
        let [long_status, long_details] = wrapping(line, card, fit);
        let wraps = || written(fit.under).line_clamp(LONGEST).text_ellipsis();
        let details = match long_details {
            Some(words) => {
                let good = if card.seen == "Watched" { look.good } else { look.accent_text };
                let lit = [(0..card.seen.len(), HighlightStyle::from(good))];
                let words = StyledText::new(words).with_highlights(lit);
                Some(wraps().text_color(look.muted).child(words).into_any_element())
            }
            None => details.map(IntoElement::into_any_element),
        };
        let notes = face.notes.iter().map(|note| {
            written(fit.under)
                .text_color(ink(note.ink, &look))
                .line_clamp(LONGEST)
                .text_ellipsis()
                .child(note.text.clone())
        });
        div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .justify_center()
            .child(self.heads(line, card, fit, cx))
            .when(!gone, |all| all.children(card.percent.map(|percent| thin_bar(percent, colour, look.control))))
            .when(!status.is_empty(), |all| {
                let words = if long_status.is_some() { wraps() } else { under().truncate() };
                all.child(words.font_weight(gpui::FontWeight::MEDIUM).text_color(look.body).child(status))
            })
            .children(details)
            .when(!gone, |all| all.children(notes))
    }

    fn tap(&self, key: &str, tap: Tap, ringed: bool, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let look = look::of(cx);
        let (over, press, ring) = (look.control_hover, look.edge, ring_inside(look));
        let worded = !tap.words.is_empty();
        let colour = if tap.on { look.accent_text } else { look.body };
        let (key, does) = (key.to_string(), tap.press);
        let told = !tap.hint.is_empty();
        let hint = match tap.name.split_once(": ") {
            _ if told => tap.hint.clone(),
            Some((words, _)) => words.to_string().into(),
            None => tap.name.clone(),
        };
        div()
            .id(tap.id)
            .role(Role::Button)
            .aria_label(tap.name.clone())
            .flex_none()
            .w(u(tap.width))
            .h(u(TARGET))
            .px(u(if worded { 2. } else { 0. }))
            .flex()
            .items_center()
            .justify_center()
            .rounded(u(12.))
            .when(ringed, |it| it.aria_active_descendant().shadow(ring))
            .when(tap.off, |it| it.opacity(0.4).aria_disabled(true))
            .when(!worded || told, |it| it.tooltip(tip(hint)))
            .child(
                div()
                    .id("face")
                    .h(u(36.))
                    .w(if worded { relative(1.).into() } else { gpui::Length::from(u(36.)) })
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap(u(6.))
                    .rounded(u(10.))
                    .label_words()
                    .whitespace_nowrap()
                    .text_color(colour)
                    .when(worded, |it| it.bg(look.control).text_color(look.control_text))
                    .when(!tap.off, |it| it.hover(move |it| it.bg(over)).active(move |it| it.bg(press)))
                    .child(icon(tap.icon).size(u(if worded { 16. } else { 20. })).text_color(colour))
                    .when(worded, |it| it.child(tap.words)),
            )
            .when(!tap.off, |it| {
                it.cursor_pointer().on_click(cx.listener(move |page, _, window, cx| {
                    cx.stop_propagation();
                    page.press(&key, does, window, cx);
                }))
            })
            .test_support()
    }

    fn grip(&self, line: &Line, card: &Card, id: String, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let look = look::of(cx);
        let over = look.control;
        let name = SharedString::from(card.name.clone());
        let carried = Carried { id: id.clone(), name: name.clone() };
        let page = cx.weak_entity();
        let still = !self.words.trim().is_empty() || !line.gone.is_empty();
        div()
            .id("grip")
            .role(Role::Button)
            .aria_label(format!("Reorder {name}. Alt and the arrow keys move it"))
            .size(u(TAP))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .rounded(u(12.))
            .when(!still, |it| {
                it.cursor_grab().hover(move |it| it.bg(over)).tooltip(tip("Drag to change the order")).on_drag(
                    carried,
                    move |carried, _, _, cx| {
                        page.update(cx, |page, cx| page.say(Moment::PickedUp, &carried.id, &carried.id, cx)).ok();
                        cx.new(|_| carried.clone())
                    },
                )
            })
            .when(still, |it| it.opacity(0.4))
            .child(icon("grip-vertical").size(u(20.)).text_color(look.muted))
            .test_support()
    }

    fn tick(&self, line: &Line, card: &Card, cx: &App) -> Option<AnyElement> {
        if !self.picked.on || line.rows().is_empty() || !line.rows().iter().all(Row::finished) {
            return None;
        }
        let look = look::of(cx);
        let keys = pick_keys(line);
        let on = self.picked.has_all(&keys);
        let some = !on && keys.iter().any(|key| self.picked.has(key));
        let name = if keys.is_empty() { format!("{} is playing", card.name) } else { format!("Select {}", card.name) };
        Some(
            div()
                .id("tick")
                .role(Role::CheckBox)
                .aria_label(name)
                .aria_toggled(match (on, some) {
                    (true, _) => Toggled::True,
                    (_, true) => Toggled::Mixed,
                    _ => Toggled::False,
                })
                .size(u(TAP))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .when(keys.is_empty(), |it| it.opacity(0.4))
                .child(box_of(on, some, look))
                .test_support()
                .into_any_element(),
        )
    }

    fn more(&self, line: &Line, left: usize, cx: &mut Context<Self>) -> AnyElement {
        let look = look::of(cx);
        let ringed = self.at.as_ref() == Some(&line.key);
        let count = left.min(50);
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .gap(u(12.))
            .label_words()
            .text_color(if ringed { look.text } else { look.accent_text })
            .child(format!("Show {count} more"))
            .child(div().small_words().text_color(look.muted).child(format!("{left} not shown")))
            .into_any_element()
    }

    fn card(
        &mut self,
        line: &Line,
        face: &Face,
        wide: f32,
        (place, count): (usize, usize),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let look = look::of(cx).clone();
        let card = face.card.clone();
        let fit = Fit::of(wide);
        let key = line.key.clone();
        let current = self.at.as_ref() == Some(&key);
        let keys_here = self.focus.is_focused(window) && window.last_input_was_keyboard();
        let ringed = current && keys_here;
        let gone = !line.gone.is_empty();
        let picked = {
            let keys = pick_keys(line);
            self.picked.on && self.picked.has_all(&keys)
        };
        let tick = self.tick(line, &card, cx);
        let lane = lane_id(line);
        let taps = if self.picked.on { Vec::new() } else { taps(line, &card, wide, cx) };
        let stop = self.stop.filter(|_| ringed);
        let spoken = [&card.name, &card.status, &card.details].map(String::as_str);
        let notes = face.notes.first().map(|note| note.text.to_string()).unwrap_or_default();
        let spoken: Vec<&str> =
            spoken.into_iter().chain([notes.as_str(), line.gone.as_str()]).filter(|part| !part.is_empty()).collect();
        let spoken = spoken.join(", ");
        let grip = grip_id(line).filter(|_| !self.picked.on);
        let left = tick.is_some() || grip.is_some();
        let inside = match &line.body {
            Body::More(_, rest) => self.more(line, *rest, cx),
            _ => div()
                .size_full()
                .pl(u(if left { 0. } else { SIDE }))
                .pr(u(8.))
                .flex()
                .items_center()
                .children(tick)
                .children(grip.map(|id| self.grip(line, &card, id, cx)))
                .child(self.still(line, &card, fit, cx))
                .child(self.words(line, face, fit, cx).pl(u(BETWEEN)).pr(u(12.)))
                .children(taps.into_iter().enumerate().map(|(at, tap)| self.tap(&key, tap, stop == Some(at), cx)))
                .into_any_element(),
        };
        let places = self.places.clone();
        let (seen, clicked, menued, hovered) = (key.clone(), key.clone(), key.clone(), key.clone());
        let row = div()
            .id(ElementId::from(SharedString::from(key.clone())))
            .role(if matches!(line.body, Body::More(..)) { Role::Button } else { Role::ListItem })
            .aria_label(spoken)
            .aria_position_in_set(place)
            .aria_size_of_set(count)
            .relative()
            .size_full()
            .bg(if picked { look.tint } else { look.card })
            .map(|row| match line.shape {
                Shape::Alone => row.rounded(u(12.)),
                Shape::Top => row.rounded_t(u(12.)),
                Shape::Middle => row.border_t_1().border_color(look.line),
                Shape::Bottom => row.rounded_b(u(12.)).border_t_1().border_color(look.line),
            })
            .when(look.outline > 0. && !line.nested(), |row| row.border_1().border_color(look.line))
            .when(gone, |row| row.opacity(0.6))
            .when(!picked && !gone, |row| {
                let over = look.hover_row;
                row.hover(move |row| row.bg(over))
            })
            .when(ringed && stop.is_none(), |row| row.aria_active_descendant().shadow(ring_inside(&look)))
            .child(
                canvas(
                    move |bounds, _, _| {
                        let mut places = places.borrow_mut();
                        if places.len() > 300 {
                            places.clear();
                        }
                        places.insert(seen.clone(), bounds);
                    },
                    |_, (), _, _| {},
                )
                .absolute()
                .inset_0(),
            )
            .on_hover(cx.listener(move |page, on: &bool, _, _| {
                if *on {
                    page.under = Some(hovered.clone());
                } else if page.under.as_ref() == Some(&hovered) {
                    page.under = None;
                }
            }));
        let row = if gone {
            row
        } else {
            row.on_click(cx.listener(move |page, event: &gpui::ClickEvent, window, cx| {
                page.clicked(&clicked, event, window, cx);
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |page, event: &gpui::MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    page.row_menu(&menued, Some(event.position), window, cx);
                }),
            )
        };
        let row = match lane {
            Some(id) => {
                let (mine, target, lane) = (id.clone(), id, Rc::new(self.lane.spots.clone()));
                let line = look.accent_text;
                row.can_drop(move |dragged, _, _| {
                    dragged.downcast_ref::<Carried>().is_some_and(|other| other.id != mine)
                })
                .drag_over::<Carried>({
                    let target = target.clone();
                    move |row, other, _, _| {
                        let place = |id: &str| lane.iter().position(|own| own == id);
                        let row = row.border_color(line);
                        if place(&other.id) > place(&target) { row.border_t_2() } else { row.border_b_2() }
                    }
                })
                .on_drop(cx.listener(move |page, other: &Carried, _, cx| page.dropped(&other.id, &target, cx)))
            }
            None => row,
        };
        row.child(inside).test_support()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rules::downloads::Entry;
    use crate::server::downloads::Queued;

    #[test]
    fn only_what_waits_can_be_dragged() {
        let wish = Queued { anime_id: 4, ep_key: "2".into(), ..Queued::default() };
        let entry = |position| Entry { item: Item::Wish(wish.clone(), None), position };
        let (waits, failed) = (Line::entry("a", entry(Some(1))), Line::entry("a", entry(None)));
        assert_eq!(lane_id(&waits).as_deref(), Some("q-4-2"));
        assert_eq!(lane_id(&failed), None);
        let fit = Fit::of(0.);
        assert!(before_words(&waits, fit) > before_words(&failed, fit));
        assert_eq!(count_words(&[waits.clone(), failed, waits], 2), (3, 3));
    }
}
