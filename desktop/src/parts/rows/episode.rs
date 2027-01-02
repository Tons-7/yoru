use std::f32::consts::TAU;
use std::rc::Rc;

use gpui::prelude::*;
use gpui::{
    AnyElement, App, Bounds, BoxShadow, ClickEvent, Div, ElementId, Hsla, Modifiers, MouseButton, PathBuilder, Pixels,
    Role, SharedString, Stateful, Window, canvas, div, point, px,
};
use gpui_kit::TestSupportExt as _;

use crate::images::picture;
use crate::look::{self, Look, Words, u};
use crate::parts::button::button;
use crate::parts::card::{CORNER, place_line};
use crate::parts::layers::At;
use crate::parts::{TARGET, icon, ring, ring_inside, tip};
use crate::rules::episodes::{Fact, Pull, Row};
use crate::state::saved::State;

const LETTER: f32 = 8.2;
const FACT_LETTER: f32 = 7.;
const BETWEEN_FACTS: f32 = 14.;
const LINE: f32 = 19.;
const ROOM_FOR_STILL: f32 = 620.;
const SLIM: f32 = 480.;
const TIGHT: f32 = 360.;
const SLIM_STILL: (f32, f32) = (112., 63.);
const CARD_WORDS: f32 = 8. + 40. + 2. + 18.;
const EYE: f32 = 16.;
pub const LEAST_CARD: f32 = 280.;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Size {
    Small,
    #[default]
    Usual,
    Large,
    Card,
}

pub fn card_height(width: f32) -> f32 {
    width * 9. / 16. + CARD_WORDS
}

impl Size {
    pub fn height(self, tile: bool) -> f32 {
        match (self, tile) {
            (Self::Card, false) => card_height(LEAST_CARD),
            (Self::Small, false) => 72.,
            (Self::Usual, false) => 88.,
            (Self::Large, false) => 100.,
            (Self::Small, true) => 56.,
            (_, true) => 64.,
        }
    }

    fn still(self) -> (f32, f32) {
        match self {
            Self::Small => (96., 54.),
            Self::Usual => (136., 76.),
            Self::Large => (160., 90.),
            Self::Card => (LEAST_CARD, LEAST_CARD * 9. / 16.),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub enum Get {
    #[default]
    Nothing,
    Offer(SharedString),
    Again,
    Waits(SharedString),
    Loads(f32, SharedString),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Asking {
    pub question: SharedString,
    pub note: SharedString,
    pub yes: SharedString,
    pub yes_first: bool,
    pub busy: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Press {
    Row(Modifiers),
    Unveil,
    Tick,
    Download,
    More(At),
    Yes,
    No,
    Again,
    Dismiss,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stop {
    Unveil,
    Tick,
    Download,
    More,
}

pub type On = Rc<dyn Fn(Press, &mut Window, &mut App)>;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct EpisodeLook {
    pub number: i64,
    pub shown: i64,
    pub size: Size,
    pub width: f32,
    pub heading: SharedString,
    pub spoken: SharedString,
    pub facts: Vec<(Fact, SharedString)>,
    pub synopsis: SharedString,
    pub still: Option<SharedString>,
    pub tile: bool,
    pub out: bool,
    pub watched: bool,
    pub hidden: bool,
    pub next: bool,
    pub playing: bool,
    pub sought: bool,
    pub ringed: bool,
    pub at: bool,
    pub stop: Option<Stop>,
    pub place: Option<f32>,
    pub picked: Option<bool>,
    pub tick: Option<SharedString>,
    pub ticking: bool,
    pub get: Get,
    pub more: bool,
    pub asks: Option<Asking>,
    pub wrong: Option<SharedString>,
}

fn said(fact: Fact, text: &str) -> SharedString {
    match fact {
        Fact::Downloaded | Fact::LocalFile => if crate::here::alone() { "Saved" } else { "On the PC" }.into(),
        Fact::Mixed => "Part filler".into(),
        _ => text.to_string().into(),
    }
}

impl EpisodeLook {
    pub fn of(row: &Row, still: Option<&str>, stills: bool, size: Size) -> Self {
        let get = match &row.download {
            None => Get::Nothing,
            Some(pull) if !pull.queued && row.facts.iter().any(|(fact, _)| *fact == Fact::Failed) => Get::Again,
            Some(pull) if !pull.queued => Get::Offer(pull.label.into()),
            Some(pull) if pull.label == Pull::Downloading.word() => Get::Loads(0., pull.label.into()),
            Some(pull) => Get::Waits(pull.label.into()),
        };
        let facts: Vec<_> = row.facts.iter().map(|(fact, text)| (*fact, said(*fact, text))).collect();
        let has = |wanted: Fact| facts.iter().any(|(fact, _)| *fact == wanted);
        let watched = row.watched;
        let secret = row.hidden && row.named;
        Self {
            number: row.number,
            shown: row.shown,
            size,
            heading: if secret { format!("Episode {}", row.shown) } else { row.heading(stills) }.into(),
            spoken: row.spoken.clone().into(),
            synopsis: row.synopsis.clone().into(),
            still: still.filter(|_| stills).map(|url| url.to_string().into()),
            tile: !stills,
            out: row.out,
            watched,
            hidden: row.hidden,
            next: has(Fact::Next),
            playing: has(Fact::Playing),
            place: (row.played > 0. && row.played < 100.).then_some((row.played / 100.) as f32),
            tick: row.out.then(|| row.mark.name.clone().into()),
            get,
            more: true,
            facts,
            ..Self::default()
        }
    }

    pub fn on_device(&mut self, state: &State) {
        let (fact, words) = match state {
            State::Saved => (Fact::OnDevice, "On this device"),
            State::Saving(_) => (Fact::ToDevice, "Saving to this device"),
            State::Failed(_) => (Fact::DeviceFailed, "Couldn't save"),
        };
        let after = |fact: &Fact| matches!(fact, Fact::Downloaded | Fact::LocalFile | Fact::Length);
        let after = |fact: &Fact| after(fact) || matches!(fact, Fact::Aired | Fact::Score);
        let at = self.facts.iter().position(|(fact, _)| after(fact)).unwrap_or(self.facts.len());
        self.facts.insert(at, (fact, words.into()));
        self.spoken = format!("{}, {}", self.spoken, words.to_lowercase()).into();
    }

    fn card(&self) -> bool {
        self.size == Size::Card && !self.tile
    }

    fn slim(&self) -> bool {
        !matches!(self.size, Size::Small | Size::Card) && self.width > 0. && self.width < SLIM
    }

    fn ticks(&self) -> bool {
        self.tick.is_some() && !self.slim() && !self.tight()
    }

    fn tight(&self) -> bool {
        self.size == Size::Small && self.width > 0. && self.width < TIGHT
    }

    fn still_size(&self) -> (f32, f32) {
        if self.slim() { SLIM_STILL } else { self.size.still() }
    }

    pub fn height(&self) -> f32 {
        if self.card() { card_height(self.width) } else { self.size.height(self.tile) }
    }

    pub fn stops(&self) -> Vec<Stop> {
        let get = self.size != Size::Small && matches!(self.get, Get::Offer(_) | Get::Again);
        let there =
            [(self.veiled(), Stop::Unveil), (self.ticks(), Stop::Tick), (get, Stop::Download), (self.more, Stop::More)];
        there.into_iter().filter(|(there, _)| *there).map(|(_, stop)| stop).collect()
    }

    fn veiled(&self) -> bool {
        self.hidden && self.picked.is_none() && self.asks.is_none() && self.wrong.is_none()
    }

    fn veil_width(&self) -> f32 {
        let words = self.heading.chars().count() as f32 * LETTER;
        (words + EYE + 20.).clamp(TARGET, self.text_width().max(TARGET))
    }

    fn text_width(&self) -> f32 {
        if self.card() {
            return self.width;
        }
        let picture = if self.tile { TARGET } else { self.still_size().0 };
        let buttons = if self.picked.is_some() { 0. } else { self.buttons() as f32 * TARGET };
        self.width - picture - buttons - 30.
    }

    fn buttons(&self) -> usize {
        let get = !(self.size == Size::Small || self.get == Get::Nothing && self.width < 560.);
        usize::from(self.ticks()) + usize::from(get) + usize::from(self.more)
    }

    fn lines(&self) -> usize {
        (((self.height() - 8.) / LINE) as usize).max(2)
    }

    fn facts_that_fit(&self) -> Vec<(Fact, SharedString)> {
        let (room, least): (f32, &[Fact]) = if self.card() {
            let least = &[Fact::Length, Fact::Score, Fact::Aired, Fact::Watched, Fact::LinedUp];
            (self.text_width() + BETWEEN_FACTS, least)
        } else if self.tight() {
            (self.text_width(), &[Fact::Length, Fact::Score, Fact::Downloaded, Fact::LocalFile])
        } else {
            (self.text_width(), &[Fact::Length, Fact::Score])
        };
        let mut kept = self.facts.clone();
        for fact in kept.iter_mut().filter(|(fact, _)| *fact == Fact::NotFound) {
            if fact_width(fact) > room {
                let short = fact.1.split(" · ").next().unwrap_or_default().to_string();
                fact.1 = short.into();
            }
        }
        if self.card() && self.tick.is_some() && self.picked.is_none() {
            kept.retain(|(fact, _)| *fact != Fact::Watched);
        }
        for least in least {
            if kept.iter().map(fact_width).sum::<f32>() > room {
                kept.retain(|(fact, _)| fact != least);
            }
        }
        if self.slim() && !self.tile && self.lines_wanted() > self.title_lines(&kept) {
            let undated: Vec<_> = kept.iter().filter(|(fact, _)| *fact != Fact::Aired).cloned().collect();
            if self.title_lines(&undated) > self.title_lines(&kept) {
                return undated;
            }
        }
        kept
    }

    fn heading_lines(&self) -> usize {
        if self.wrong.is_some() && self.slim() { 1 } else { self.title_lines(&self.facts_that_fit()) }
    }

    fn title_lines(&self, facts: &[(Fact, SharedString)]) -> usize {
        let room = self.text_width();
        let (lines, _) =
            facts.iter().map(fact_width).fold((1, 0.), |(lines, filled), width| match filled + width > room {
                true if filled > 0. => (lines + 1, width),
                _ => (lines, filled + width),
            });
        let most = if self.slim() { 3 } else { 2 };
        if self.tile { 1 } else { self.lines().saturating_sub(lines).clamp(1, most) }
    }

    fn lines_wanted(&self) -> usize {
        (self.heading.chars().count() as f32 * LETTER / self.text_width().max(LETTER)).ceil() as usize
    }

    fn room_for_synopsis(&self) -> bool {
        if self.card() {
            return false;
        }
        let one_line = self.heading.chars().count() as f32 * LETTER < self.text_width();
        !self.synopsis.is_empty() && self.width >= ROOM_FOR_STILL && !self.tile && one_line
    }
}

fn fact_width((fact, text): &(Fact, SharedString)) -> f32 {
    let pill = if matches!(fact, Fact::Filler | Fact::Mixed | Fact::Recap) { 12. } else { 0. };
    text.chars().count() as f32 * FACT_LETTER + BETWEEN_FACTS + pill
}

fn fact_ink(fact: Fact, look: &Look) -> (Hsla, bool) {
    match fact {
        Fact::ComesOut => (look.air, true),
        Fact::Playing | Fact::Resume | Fact::Next | Fact::LinedUp => (look.accent_text, true),
        Fact::Watched | Fact::Downloaded | Fact::LocalFile | Fact::OnDevice => (look.good, true),
        Fact::Filler | Fact::Mixed => (look.filler, true),
        Fact::Recap => (look.recap, true),
        Fact::Pulled(Pull::Ahead) => (look.muted, false),
        Fact::Pulled(_) | Fact::ToDevice | Fact::Score => (look.wait, false),
        Fact::Failed | Fact::DeviceFailed => (look.bad, true),
        Fact::NotFound | Fact::Length | Fact::Aired => (look.muted, false),
    }
}

pub fn fact_line(facts: &[(Fact, SharedString)], ink: Option<Hsla>, look: &Look) -> impl IntoElement + use<> {
    let parts = facts.iter().map(|(fact, text)| {
        let (own, strong) = fact_ink(*fact, look);
        let colour = ink.unwrap_or(own);
        let pill = matches!(fact, Fact::Filler | Fact::Mixed | Fact::Recap);
        let words = div()
            .whitespace_nowrap()
            .text_color(colour)
            .when(strong, |words| words.font_weight(gpui::FontWeight::MEDIUM))
            .when(pill, |words| words.px(u(5.)).rounded(u(5.)).border_1().border_color(colour).line_height(u(15.)))
            .child(text.clone());
        let dot = div().flex_none().w(u(BETWEEN_FACTS)).flex().justify_center();
        div().flex().items_center().child(dot.text_color(ink.unwrap_or(look.quiet)).child("·")).child(words)
    });
    let line = div().ml(u(-BETWEEN_FACTS)).flex().flex_wrap().items_center().small_words();
    div().overflow_hidden().child(line.children(parts.collect::<Vec<_>>()))
}

fn circle(part: f32, ink: Hsla, track: Hsla) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            let arc = |to: f32, colour: Hsla, window: &mut Window| {
                let (middle, radius) = (bounds.center(), f32::from(bounds.size.width) / 2. - 1.5);
                let steps = (to * 48.).ceil().max(1.) as usize;
                let mut path = PathBuilder::stroke(px(2.5));
                for step in 0..=steps {
                    let turn = to * step as f32 / steps as f32 * TAU;
                    let place = point(middle.x + px(radius * turn.sin()), middle.y - px(radius * turn.cos()));
                    if step == 0 { path.move_to(place) } else { path.line_to(place) }
                }
                if let Ok(path) = path.build() {
                    window.paint_path(path, colour);
                }
            };
            arc(1., track, window);
            if part > 0. {
                arc(part.min(1.), ink, window);
            }
        },
    )
    .size(u(20.))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Backing {
    Row,
    Picture,
}

fn sign(
    id: &'static str,
    name: SharedString,
    face: AnyElement,
    ringed: bool,
    on: Backing,
    look: &Look,
    press: Option<(On, fn(Bounds<Pixels>) -> Press)>,
) -> impl IntoElement + use<> {
    let place = Rc::new(std::cell::Cell::new(Bounds::default()));
    let measured = place.clone();
    let shade = |part: f32| if look.plain { look.page } else { gpui::black().opacity(part) };
    let (size, ground, over, down) = match on {
        Backing::Picture => (32., Some(shade(0.65)), shade(0.85), shade(1.)),
        Backing::Row if look.plain => (40., None, look.page, look.page),
        Backing::Row => (40., None, look.control, look.control_hover),
    };
    div()
        .id(id)
        .group("sign")
        .role(Role::Button)
        .aria_label(name.clone())
        .relative()
        .flex_none()
        .size(u(TARGET))
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .tooltip(tip(name))
        .child(canvas(move |bounds, _, _| measured.set(bounds), |_, _, _, _| {}).absolute().inset_0())
        .child(
            div()
                .id("face")
                .size(u(size))
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .when_some(ground, |face, ground| face.bg(ground))
                .when(ringed, |face| face.shadow(ring(look)))
                .when(press.is_some(), |face| {
                    face.group_hover("sign", move |face| face.bg(over)).group_active("sign", move |face| face.bg(down))
                })
                .child(face),
        )
        .when(press.is_none(), |whole| whole.aria_disabled(true))
        .map(|whole| match press {
            Some((on, press)) => whole.cursor_pointer().on_click(move |_: &ClickEvent, window, cx| {
                cx.stop_propagation();
                on(press(place.get()), window, cx);
            }),
            None => whole.on_click(|_: &ClickEvent, _, cx| cx.stop_propagation()),
        })
        .test_support()
}

pub fn dark_edge() -> Vec<BoxShadow> {
    vec![BoxShadow {
        color: gpui::black().opacity(0.55),
        offset: gpui::point(px(0.), px(0.)),
        blur_radius: px(0.),
        spread_radius: px(1.),
        inset: false,
    }]
}

pub fn tick_box(on: bool, look: &Look) -> impl IntoElement + use<> {
    div()
        .size(u(24.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(u(6.))
        .border_2()
        .border_color(if on { look.accent } else { gpui::white() })
        .bg(if on { look.accent } else { gpui::black().opacity(0.6) })
        .shadow(dark_edge())
        .when(on, |tick| tick.child(icon("check").size(u(16.)).text_color(look.on_accent)))
}

#[derive(IntoElement)]
pub struct EpisodeRow {
    id: ElementId,
    look: EpisodeLook,
    on: On,
}

pub fn episode_row(
    id: impl Into<ElementId>,
    look: EpisodeLook,
    on: impl Fn(Press, &mut Window, &mut App) + 'static,
) -> EpisodeRow {
    EpisodeRow { id: id.into(), look, on: Rc::new(on) }
}

impl EpisodeRow {
    fn picture(&self, look: &Look, cx: &App) -> impl IntoElement + use<> {
        let own = &self.look;
        let number = SharedString::from(own.shown.to_string());
        let digits = number.len();
        let (wide, high) = if own.tile { (TARGET, TARGET) } else { own.still_size() };
        let ink = match own.watched {
            true if !own.playing => look.good,
            _ => look.muted,
        };
        let still = own.still.clone().map(|url| {
            let shown = picture(Some(url)).absolute().inset_0().rounded(u(CORNER));
            let shown = if own.hidden { shown.soft() } else { shown };
            shown.when(own.watched && !own.playing, |shown| shown.opacity(0.6))
        });
        let numbered = still.is_none() && !(own.tile && own.playing);
        let plays = own.out && !own.playing && !own.tile && own.picked.is_none();
        let small = own.size == Size::Small;
        div()
            .relative()
            .flex_none()
            .w(u(wide))
            .h(u(high))
            .rounded(u(CORNER))
            .bg(look.control)
            .children(still)
            .when(numbered, |frame| {
                let size = if digits <= 2 { 20. } else { 16. };
                frame.child(
                    div()
                        .absolute()
                        .inset_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .strong_words()
                        .text_size(u(size))
                        .text_color(ink)
                        .when(plays, |number| number.items_start().justify_start().p(u(6.)).text_size(u(14.)))
                        .child(number),
                )
            })
            .when(plays, |frame| {
                frame.child(
                    div().absolute().inset_0().flex().items_center().justify_center().child(
                        div()
                            .size(u(if small { 24. } else { 28. }))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_full()
                            .bg(gpui::black().opacity(0.6))
                            .child(icon("play").size(u(14.)).text_color(gpui::white())),
                    ),
                )
            })
            .when(own.playing, |frame| {
                frame.child(
                    div()
                        .absolute()
                        .inset_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(u(CORNER))
                        .bg(look.page.opacity(0.6))
                        .child(icon("audio-lines").size(u(20.)).text_color(look.accent_text)),
                )
            })
            .children(own.place.map(|place| {
                div().absolute().inset_0().rounded(u(CORNER)).overflow_hidden().child(place_line(place, cx))
            }))
            .children(own.picked.filter(|_| own.out).map(|on| {
                div()
                    .absolute()
                    .left(u(if own.tile { 10. } else { 4. }))
                    .top(u(if own.tile { 10. } else { 4. }))
                    .child(tick_box(on, look))
            }))
    }

    fn veil(&self, top: f32, look: &Look) -> Option<AnyElement> {
        let own = &self.look;
        let (on, shade) = (self.on.clone(), if look.plain { look.page } else { look.control });
        own.veiled().then(|| {
            let face = div()
                .id("face")
                .w_full()
                .h(u(24.))
                .rounded(u(7.))
                .group_hover("unveil", move |face| face.bg(shade.opacity(0.6)))
                .group_active("unveil", move |face| face.bg(shade))
                .when(own.stop == Some(Stop::Unveil), |face| face.shadow(ring(look)));
            div()
                .id("unveil")
                .group("unveil")
                .role(Role::Button)
                .aria_label(format!("Show what is hidden, episode {}", own.shown))
                .absolute()
                .left(u(-8.))
                .top(u(top))
                .w(u(own.veil_width()))
                .h(u(TARGET))
                .flex()
                .items_center()
                .cursor_pointer()
                .child(face)
                .on_click(move |_: &ClickEvent, window, cx| {
                    cx.stop_propagation();
                    on(Press::Unveil, window, cx);
                })
                .test_support()
                .into_any_element()
        })
    }

    fn veiled_heading(&self, ink: Hsla) -> Option<Div> {
        let own = &self.look;
        own.veiled().then(|| {
            div()
                .flex_none()
                .flex()
                .items_center()
                .gap(u(6.))
                .text_color(ink)
                .child(div().min_w_0().truncate().child(own.heading.clone()))
                .child(icon("eye").size(u(EYE)).flex_none().text_color(ink))
        })
    }

    fn words(&self, look: &Look, filled: bool) -> impl IntoElement + use<> {
        let own = &self.look;
        let quiet = own.hidden || !own.out || (own.watched && !own.playing);
        let over = (look.plain && filled).then_some(look.on_tint);
        let ink = over.unwrap_or(if quiet { look.muted } else { look.text });
        let small = own.size == Size::Small;
        let heading = self.veiled_heading(ink).unwrap_or_else(|| {
            div().flex_none().text_color(ink).line_clamp(own.heading_lines()).text_ellipsis().child(own.heading.clone())
        });
        let heading = if small { heading.label_words() } else { heading.strong_words() };
        let wrong = own.wrong.clone().map(|words| {
            div()
                .id("wrong")
                .role(Role::Alert)
                .aria_label(words.clone())
                .small_words()
                .text_color(over.unwrap_or(look.bad))
                .line_clamp(if own.slim() { 3 } else { 2 })
                .text_ellipsis()
                .child(words)
                .test_support()
        });
        let synopsis = (wrong.is_none() && own.room_for_synopsis())
            .then(|| div().small_words().text_color(over.unwrap_or(look.quiet)).truncate().child(own.synopsis.clone()));
        let facts = wrong.is_none().then(|| {
            let most = (own.lines() - 1) as f32 * LINE;
            div().flex_none().max_h(u(most)).overflow_hidden().child(fact_line(&own.facts_that_fit(), over, look))
        });
        let words = div()
            .max_h(u(own.height() - 8.))
            .overflow_hidden()
            .flex()
            .flex_col()
            .justify_center()
            .child(heading)
            .children(wrong)
            .children(facts)
            .children(synopsis);
        div().flex_1().min_w_0().relative().children(self.veil(-12., look)).child(words)
    }

    fn marks(&self, place: Backing, look: &Look) -> (Option<AnyElement>, Option<AnyElement>) {
        let own = &self.look;
        let on = |press: fn(Bounds<Pixels>) -> Press| Some((self.on.clone(), press));
        let ringed = |stop: Stop| own.stop == Some(stop);
        let ticked = own.watched != own.ticking;
        let over = place == Backing::Picture;
        let (large, usual) = if over { (20., 18.) } else { (24., 20.) };
        let (quiet, body) = if over && !look.plain {
            (gpui::white(), gpui::white())
        } else if over {
            (look.text, look.text)
        } else {
            (look.quiet, look.body)
        };
        let tick = own.tick.clone().filter(|_| own.ticks()).map(|name| {
            let face = match ticked {
                true => icon("circle-check").size(u(large)).text_color(look.good),
                false => icon("circle").size(u(large)).text_color(quiet),
            };
            let press = if own.ticking { None } else { on(|_| Press::Tick) };
            sign("tick", name, face.into_any_element(), ringed(Stop::Tick), place, look, press).into_any_element()
        });
        let named = |name: &SharedString| SharedString::from(format!("{name}, episode {}", own.shown));
        let small = |name: &'static str, ink: Hsla| icon(name).size(u(usual)).text_color(ink).into_any_element();
        let get = match &own.get {
            _ if own.size == Size::Small => None,
            Get::Nothing => None,
            Get::Offer(name) => Some((named(name), small("download", body), on(|_| Press::Download))),
            Get::Again => {
                let name = SharedString::from(format!("Try the download again, episode {}", own.shown));
                Some((name, small("rotate-cw", look.bad), on(|_| Press::Download)))
            }
            Get::Waits(name) => Some((named(name), small("clock", look.wait), None)),
            Get::Loads(part, name) => {
                let name = SharedString::from(format!("{name} {:.0}%, episode {}", part * 100., own.shown));
                Some((name, circle(*part, look.wait, look.control_hover).into_any_element(), None))
            }
        };
        let get = get.map(|(name, face, press)| {
            sign("download", name, face, ringed(Stop::Download), place, look, press).into_any_element()
        });
        (tick, get)
    }

    fn more(&self, look: &Look) -> Option<AnyElement> {
        let own = &self.look;
        own.more.then(|| {
            let name = SharedString::from(format!("More for episode {}", own.shown));
            let face = icon("ellipsis").size(u(20.)).text_color(look.body).into_any_element();
            let press: fn(Bounds<Pixels>) -> Press = |bounds| Press::More(At::UnderRight(bounds));
            let ringed = own.stop == Some(Stop::More);
            sign("more", name, face, ringed, Backing::Row, look, Some((self.on.clone(), press))).into_any_element()
        })
    }

    fn signs(&self, look: &Look) -> impl IntoElement + use<> {
        let own = &self.look;
        let (tick, get) = self.marks(Backing::Row, look);
        let gap = own.size != Size::Small && get.is_none() && own.width >= 560.;
        let more = self.more(look);
        div()
            .flex()
            .flex_none()
            .items_center()
            .children(tick)
            .children(get)
            .when(gap, |signs| signs.child(div().flex_none().size(u(TARGET))))
            .children(more)
    }

    fn question(&self, asks: &Asking, window: &Window, look: &Look) -> impl IntoElement + use<> {
        let keys = window.last_input_was_keyboard() && self.look.at;
        let marked = |it: gpui::Div, on: bool| it.rounded(u(12.)).when(on && keys, |it| it.shadow(ring(look)));
        let (yes, no) = (self.on.clone(), self.on.clone());
        let card = self.look.card();
        let buttons = if card { div().flex().justify_end().gap(u(8.)) } else { div().flex().flex_none().gap(u(8.)) };
        div()
            .flex_1()
            .min_w_0()
            .flex()
            .gap(u(8.))
            .map(|all| if card { all.flex_col().justify_between() } else { all.items_center() })
            .child(
                div()
                    .id("question")
                    .role(Role::Alert)
                    .aria_label(asks.question.clone())
                    .when(!card, |words| words.flex_1())
                    .min_w_0()
                    .when(card, |words| {
                        let heading = self.look.heading.clone();
                        words.child(div().small_words().text_color(look.muted).truncate().child(heading))
                    })
                    .child(div().label_words().text_color(look.text).line_clamp(2).child(asks.question.clone()))
                    .when(!asks.note.is_empty(), |all| {
                        all.child(div().small_words().text_color(look.wait).child(asks.note.clone()))
                    })
                    .test_support(),
            )
            .child(
                buttons
                    .child(
                        marked(div(), !asks.yes_first).child(
                            button("no", "Cancel").plain().on_click(move |_, window, cx| no(Press::No, window, cx)),
                        ),
                    )
                    .child(
                        marked(div(), asks.yes_first).child(
                            button("yes", asks.yes.clone())
                                .main()
                                .busy(asks.busy)
                                .on_click(move |_, window, cx| yes(Press::Yes, window, cx)),
                        ),
                    ),
            )
    }

    fn trouble(&self) -> Div {
        let (again, away) = (self.on.clone(), self.on.clone());
        div()
            .flex()
            .flex_none()
            .child(button("again", "Try again").on_click(move |_, window, cx| again(Press::Again, window, cx)))
            .child(crate::parts::button::icon_button("dismiss", "x", "Close").on_click(move |_, window, cx| {
                away(Press::Dismiss, window, cx);
            }))
    }

    fn shell(&self) -> Stateful<Div> {
        let own = &self.look;
        let (press, menu) = (self.on.clone(), self.on.clone());
        let clicks = own.out && own.asks.is_none();
        let more = own.more && own.picked.is_none();
        div()
            .id(self.id.clone())
            .role(Role::ListItem)
            .aria_label(own.spoken.clone())
            .when(own.at, |row| row.aria_active_descendant())
            .when_some(own.picked, |row, on| row.aria_selected(on))
            .when(!own.out, |row| row.aria_disabled(true))
            .relative()
            .w_full()
            .h(u(own.height()))
            .when(clicks, |row| {
                row.cursor_pointer().on_click(move |event: &ClickEvent, window, cx| {
                    press(Press::Row(event.modifiers()), window, cx);
                })
            })
            .when(more, |row| {
                row.on_mouse_down(MouseButton::Right, move |event, window, cx| {
                    cx.stop_propagation();
                    menu(Press::More(At::Point(event.position)), window, cx);
                })
            })
    }

    fn screen(&self, look: &Look, cx: &App) -> Div {
        let own = &self.look;
        let shade = if look.plain { look.page } else { gpui::black().opacity(0.6) };
        let ink = if look.plain { look.text } else { gpui::white() };
        let (accent, on_accent) = (look.accent, look.on_accent);
        let over = || div().absolute().inset_0().rounded(u(CORNER));
        let still = own.still.clone().map(|url| {
            let shown = picture(Some(url)).absolute().inset_0().rounded(u(CORNER));
            let shown = if own.hidden { shown.soft() } else { shown };
            shown.when(own.watched && !own.playing, |shown| shown.opacity(0.5))
        });
        let bare = still.is_none();
        let lead = own.next || own.playing;
        let picked = own.picked == Some(true);
        let sign = if own.playing { "audio-lines" } else { "play" };
        let plays = own.out && own.picked.is_none();
        let waits_for_hand = !lead && own.place.is_none();
        let (tick, get) =
            if own.picked.is_none() && own.wrong.is_none() { self.marks(Backing::Picture, look) } else { (None, None) };
        div()
            .relative()
            .w_full()
            .h(u(own.width * 9. / 16.))
            .rounded(u(CORNER))
            .bg(look.control)
            .children(still)
            .when(bare, |frame| {
                let number = SharedString::from(own.shown.to_string());
                let number = div().section_words().text_color(look.muted).child(number);
                frame.child(over().flex().items_center().justify_center().child(number))
            })
            .children(own.place.map(|place| over().overflow_hidden().child(place_line(place, cx))))
            .when(plays, |frame| {
                frame.child(
                    div()
                        .absolute()
                        .left(u(8.))
                        .bottom(u(if own.place.is_some() { 12. } else { 8. }))
                        .size(u(36.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded_full()
                        .bg(if lead { accent } else { shade })
                        .when(waits_for_hand, |face| face.opacity(0.))
                        .group_hover("card", move |face| face.bg(accent).opacity(1.))
                        .child(
                            icon(sign)
                                .size(u(18.))
                                .text_color(if lead { on_accent } else { ink })
                                .group_hover("card", move |face| face.text_color(on_accent)),
                        ),
                )
            })
            .when(picked && !look.plain, |frame| frame.child(over().bg(look.tint_strong)))
            .when(lead || picked, |frame| frame.child(over().border_2().border_color(accent)))
            .children(
                own.picked
                    .filter(|_| own.out)
                    .map(|on| div().absolute().left(u(8.)).top(u(8.)).child(tick_box(on, look))),
            )
            .child(div().absolute().right(u(2.)).top(u(2.)).flex().children(get).children(tick))
            .when_some(own.wrong.clone(), |frame, words| {
                let ground = look.float.opacity(if look.plain { 1. } else { 0.9 });
                let words = div()
                    .id("wrong")
                    .role(Role::Alert)
                    .aria_label(words.clone())
                    .w_full()
                    .small_words()
                    .text_center()
                    .text_color(look.bad)
                    .line_clamp(3)
                    .text_ellipsis()
                    .child(words)
                    .test_support();
                let all = over().bg(ground).p(u(12.)).flex().flex_col().items_center().justify_center().gap(u(8.));
                frame.child(all.child(words).child(self.trouble()))
            })
    }

    fn card(&self, window: &Window, look: &Look, cx: &App) -> AnyElement {
        let own = &self.look;
        let quiet = own.hidden || !own.out || (own.watched && !own.playing);
        let shadow = match () {
            () if own.ringed => ring(look),
            () if own.sought => ring_inside(look),
            () => Vec::new(),
        };
        let shell = self.shell().rounded(u(CORNER)).when(!shadow.is_empty(), |card| card.shadow(shadow));
        if let Some(asks) = &own.asks {
            let question = self.question(asks, window, look);
            return shell.p(u(12.)).flex().bg(look.float).child(question).test_support().into_any_element();
        }
        let more = if own.picked.is_none() { self.more(look) } else { None };
        let room = if more.is_some() { 32. } else { 0. };
        let facts = fact_line(&own.facts_that_fit(), None, look);
        let under = div().max_h(u(LINE)).overflow_hidden().child(facts);
        let ink = if quiet { look.muted } else { look.text };
        let heading = self
            .veiled_heading(ink)
            .unwrap_or_else(|| div().text_color(ink).line_clamp(2).text_ellipsis().child(own.heading.clone()));
        shell
            .group("card")
            .child(self.screen(look, cx))
            .child(
                div()
                    .relative()
                    .pt(u(8.))
                    .children(self.veil(-4., look))
                    .child(heading.pr(u(room)).label_words())
                    .child(div().pt(u(2.)).child(under))
                    .children(more.map(|more| div().absolute().top(u(-4.)).right(u(-12.)).child(more))),
            )
            .test_support()
            .into_any_element()
    }
}

impl RenderOnce for EpisodeRow {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let look = look::of(cx).clone();
        let own = &self.look;
        if own.card() {
            return self.card(window, &look, cx);
        }
        let lead = own.next || own.playing;
        let filled = own.picked == Some(true) || lead;
        let ground = match own.picked {
            Some(true) => look.float.blend(look.tint_strong),
            _ if lead => look.float.blend(look.tint),
            _ => look.float,
        };
        let over = if filled { ground.blend(gpui::white().opacity(0.03)) } else { look.hover_row };
        let hovers = own.out && own.asks.is_none() && !look.plain;
        let shadow = if own.ringed {
            ring(&look)
        } else if own.sought {
            ring_inside(&look)
        } else {
            Vec::new()
        };
        let edge = if own.tile { 10. } else { 6. };
        let still = own.asks.is_none() && own.wrong.is_none() || own.width >= ROOM_FOR_STILL;
        let picture = still.then(|| self.picture(&look, cx));
        let wrong = own.wrong.is_some();
        let body: AnyElement = match &own.asks {
            Some(asks) => self.question(asks, window, &look).into_any_element(),
            None => self.words(&look, filled).into_any_element(),
        };
        let buttons: Option<AnyElement> = match (&own.asks, own.picked) {
            (Some(_), _) | (_, Some(_)) => None,
            _ if wrong => Some(self.trouble().into_any_element()),
            _ => Some(self.signs(&look).into_any_element()),
        };
        self.shell()
            .pl(u(edge))
            .pr(u(if own.asks.is_some() || wrong { 8. } else { 4. }))
            .flex()
            .items_center()
            .gap(u(12.))
            .rounded(u(12.))
            .bg(ground)
            .when(look.outline > 0., |row| row.border_1().border_color(look.line))
            .when(!shadow.is_empty(), |row| row.shadow(shadow))
            .when(hovers, |row| row.hover(move |row| row.bg(over)))
            .children(picture)
            .child(body)
            .children(buttons)
            .when(lead, |row| {
                row.child(
                    div().absolute().left_0().top(u(12.)).bottom(u(12.)).w(u(3.)).rounded(u(2.)).bg(if look.plain {
                        look.on_tint
                    } else {
                        look.accent_text
                    }),
                )
            })
            .test_support()
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rules::episodes::{Mark, Pulling};

    fn row(facts: Vec<(Fact, String)>, download: Option<Pulling>) -> Row {
        Row {
            number: 3,
            shown: 3,
            title: "The end".into(),
            named: true,
            hidden: false,
            synopsis: String::new(),
            out: true,
            played: 0.,
            watched: false,
            facts,
            mark: Mark { episode: 3, watched: true, label: "Mark watched".into(), name: "Mark".into(), ask: None },
            download,
            choices: Vec::new(),
            spoken: "Episode 3".into(),
        }
    }

    #[test]
    fn a_row_says_on_the_pc_and_part_filler() {
        let facts = vec![(Fact::Downloaded, "Downloaded".to_string()), (Fact::Mixed, "Mixed".to_string())];
        let look = EpisodeLook::of(&row(facts, None), None, true, Size::Usual);
        let words: Vec<_> = look.facts.iter().map(|(_, text)| text.to_string()).collect();
        assert_eq!(words, ["On the PC", "Part filler"]);
        assert_eq!((look.get, look.heading.as_ref()), (Get::Nothing, "3. The end"));
    }

    #[test]
    fn a_row_says_what_this_device_holds() {
        let facts = vec![(Fact::Next, "Next".to_string()), (Fact::Downloaded, "Downloaded".to_string())];
        let words = |state: State| {
            let mut look = EpisodeLook::of(&row(facts.clone(), None), None, true, Size::Usual);
            look.on_device(&state);
            (look.facts.iter().map(|(_, text)| text.to_string()).collect::<Vec<_>>(), look.spoken.to_string())
        };
        let (shown, spoken) = words(State::Saved);
        assert_eq!(shown, ["Next", "On this device", "On the PC"]);
        assert_eq!(spoken, "Episode 3, on this device");
        assert_eq!(words(State::Saving(String::new())).0[1], "Saving to this device");
        assert_eq!(words(State::Failed("No room".into())).0[1], "Couldn't save");
    }

    #[test]
    fn a_half_watched_episode_marked_watched_keeps_its_tick() {
        let look =
            |played, watched| EpisodeLook::of(&Row { played, watched, ..row(vec![], None) }, None, true, Size::Usual);
        assert_eq!((look(20., true).watched, look(20., true).place), (true, Some(0.2)));
        assert_eq!((look(20., false).watched, look(100., true).place), (false, None));
    }

    #[test]
    fn a_hidden_title_is_only_its_number() {
        let secret = Row { hidden: true, title: "Title hidden".into(), ..row(vec![], None) };
        assert_eq!(EpisodeLook::of(&secret, None, true, Size::Card).heading.as_ref(), "Episode 3");
        assert_eq!(EpisodeLook::of(&secret, None, false, Size::Usual).heading.as_ref(), "Episode 3");
    }

    #[test]
    fn a_hidden_title_can_be_pressed_to_see_it() {
        let look = |hidden: bool, width: f32| {
            let look = EpisodeLook::of(&Row { hidden, ..row(vec![], None) }, None, true, Size::Usual);
            EpisodeLook { width, ..look }
        };
        let secret = look(true, 900.);
        assert_eq!(secret.stops(), [Stop::Unveil, Stop::Tick, Stop::More]);
        assert_eq!(look(false, 900.).stops(), [Stop::Tick, Stop::More]);
        assert!(!EpisodeLook { picked: Some(false), ..secret.clone() }.veiled());
        assert!(!EpisodeLook { asks: Some(Asking::default()), ..secret.clone() }.veiled());
        assert!(secret.veil_width() > TARGET && secret.veil_width() < 200.);
        assert!(look(true, 300.).veil_width() <= look(true, 300.).text_width());
    }

    #[test]
    fn a_card_says_watched_once() {
        let facts = vec![(Fact::Watched, "Watched".to_string()), (Fact::LocalFile, "Local file".to_string())];
        let look = |size: Size, picked: Option<bool>| {
            let look = EpisodeLook::of(&row(facts.clone(), None), None, true, size);
            let look = EpisodeLook { width: 320., picked, ..look };
            look.facts_that_fit().iter().map(|(_, text)| text.to_string()).collect::<Vec<_>>()
        };
        assert_eq!(look(Size::Card, None), ["On the PC"]);
        assert_eq!(look(Size::Card, Some(false)), ["Watched", "On the PC"]);
        assert_eq!(look(Size::Usual, None), ["Watched", "On the PC"]);
    }

    #[test]
    fn a_card_is_as_tall_as_its_picture_and_words() {
        let look = EpisodeLook::of(&row(vec![], None), None, true, Size::Card);
        let look = EpisodeLook { width: 320., ..look };
        assert_eq!((look.height(), look.text_width()), (180. + 68., 320.));
        let bare = EpisodeLook { tile: true, ..look };
        assert_eq!(bare.height(), 64.);
    }

    #[test]
    fn a_missing_episode_drops_when_it_was_checked_before_its_words_are_cut() {
        let facts = vec![(Fact::NotFound, "Not found yet · checked 10h ago".to_string())];
        let said = |width: f32| {
            let look = EpisodeLook { width, ..EpisodeLook::of(&row(facts.clone(), None), None, true, Size::Usual) };
            look.facts_that_fit().remove(0).1.to_string()
        };
        assert_eq!(said(353.), "Not found yet");
        assert_eq!(said(1200.), "Not found yet · checked 10h ago");
    }

    #[test]
    fn a_card_keeps_the_download_when_its_one_line_is_full() {
        let facts = vec![
            (Fact::Resume, "Resume 12:34".to_string()),
            (Fact::LinedUp, "In Up next".to_string()),
            (Fact::Failed, "Download failed".to_string()),
            (Fact::Length, "24 min".to_string()),
            (Fact::Aired, "Dec 15, 1999".to_string()),
        ];
        let kept = |size: Size, width: f32| {
            let look = EpisodeLook { width, ..EpisodeLook::of(&row(facts.clone(), None), None, true, size) };
            look.facts_that_fit().into_iter().map(|(fact, _)| fact).collect::<Vec<_>>()
        };
        assert_eq!(kept(Size::Card, 280.), [Fact::Resume, Fact::Failed]);
        assert_eq!(kept(Size::Card, 320.), [Fact::Resume, Fact::LinedUp, Fact::Failed]);
        assert_eq!(kept(Size::Usual, 1200.).len(), 5);
        assert_eq!(kept(Size::Usual, 420.), [Fact::Resume, Fact::LinedUp, Fact::Failed, Fact::Aired]);
    }

    #[test]
    fn a_failed_download_offers_another_try() {
        let offer = Some(Pulling { label: "Download", queued: false });
        let failed = vec![(Fact::Failed, "Download failed".to_string())];
        assert_eq!(EpisodeLook::of(&row(failed, offer.clone()), None, true, Size::Usual).get, Get::Again);
        assert_eq!(EpisodeLook::of(&row(vec![], offer), None, true, Size::Usual).get, Get::Offer("Download".into()));
        let waits = Some(Pulling { label: "Queued for download", queued: true });
        let waits = EpisodeLook::of(&row(vec![], waits), None, true, Size::Usual).get;
        assert_eq!(waits, Get::Waits("Queued for download".into()));
    }

    #[test]
    fn a_place_is_shown_only_in_the_middle_of_an_episode() {
        let at = |played: f64| {
            let row = Row { played, watched: played >= 100., ..row(vec![], None) };
            EpisodeLook::of(&row, None, true, Size::Usual)
        };
        assert_eq!((at(0.).place, at(40.).place, at(100.).place), (None, Some(0.4), None));
        assert!(at(100.).watched && !at(40.).watched);
    }

    #[test]
    fn many_facts_leave_the_title_one_whole_line() {
        let facts = |many: usize| {
            let all = [
                (Fact::Watched, "Watched"),
                (Fact::Mixed, "Part filler"),
                (Fact::Failed, "Queued for download"),
                (Fact::Length, "25 min"),
                (Fact::Aired, "Dec 15, 1999"),
                (Fact::Score, "4.1/5"),
            ];
            all.into_iter().take(many).map(|(fact, text)| (fact, text.to_string())).collect::<Vec<_>>()
        };
        let lines = |many: usize, width: f32| {
            let look = EpisodeLook::of(&row(facts(many), None), None, true, Size::Usual);
            EpisodeLook { width, more: true, ..look }.heading_lines()
        };
        assert_eq!((lines(1, 592.), lines(6, 300.), lines(6, 1200.)), (2, 1, 2));
        assert_eq!(lines(6, 420.), 1);
        let long = Row { title: "A long farewell to the town by the sea".into(), ..row(facts(6), None) };
        let look = EpisodeLook::of(&long, None, true, Size::Usual);
        assert_eq!(EpisodeLook { width: 420., more: true, ..look }.heading_lines(), 2);
    }

    #[test]
    fn a_phone_list_gives_the_title_the_room_of_the_tick() {
        let facts = vec![(Fact::Playing, "Now playing".to_string()), (Fact::Downloaded, "Saved".to_string())];
        let look = |width: f32| {
            let look = EpisodeLook::of(&row(facts.clone(), None), None, true, Size::Small);
            EpisodeLook { width, ..look }
        };
        assert_eq!((look(320.).ticks(), look(320.).heading_lines()), (false, 2));
        assert!(look(376.).ticks());
    }
}
