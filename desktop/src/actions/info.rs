use std::collections::HashMap;
use std::time::{Duration, Instant};

use gpui::prelude::*;
use gpui::{
    Anchor, AnyElement, App, Bounds, Context, DispatchPhase, Div, Entity, FocusHandle, Focusable, Global, Hsla,
    MouseMoveEvent, Pixels, Point, Role, SharedString, Size, StyledText, Subscription, Task, WeakEntity, Window,
    WindowId, canvas, deferred, div, linear_color_stop, linear_gradient, point, px,
};
use gpui_kit::TestSupportExt as _;

use super::table;
use super::things::{Episode, In, Show, Thing, clock};
use crate::images::picture;
use crate::look::{self, Look, Words, u};
use crate::nav;
use crate::pages::settings::own;
use crate::parts::button::{button, icon_button};
use crate::parts::card::{Tone, badge};
use crate::parts::controls::skeleton;
use crate::parts::layers::{self, At};
use crate::parts::{grow, icon, motion, on_phone};
use crate::rules::downloads::Row;
use crate::rules::library::play_label;
use crate::rules::show::Hover;
use crate::state::fetching::{SeasonNumber, ShowCard};
use crate::state::places::{Place, Watch as Playing};
use crate::state::store::{self, Look as Known, Watch};

const WIDTH: f32 = 340.;
const GAP: f32 = 12.;
const ABOVE_MIDDLE: f32 = 220.;
const FILL_AFTER: Duration = Duration::from_millis(130);
const OPEN_AFTER: Duration = Duration::from_millis(270);
const CLOSE_AFTER: Duration = Duration::from_millis(110);
const FADES: Duration = Duration::from_millis(110);
const GONE_BY: Duration = Duration::from_millis(180);
const JUST: Duration = Duration::from_millis(60);
const MOVED: f32 = 4.;
const MOST_SPOTS: usize = 600;
const LOW: f32 = 120.;
const OVER_PAGE: usize = 50;
const BEGINS: f32 = 0.7;
const GONE: f32 = 0.02;

#[derive(Default)]
struct Infos {
    spots: HashMap<(WindowId, String), WeakEntity<Rest>>,
    open: Option<WeakEntity<Rest>>,
    leaving: Option<WeakEntity<Rest>>,
    following: bool,
    pointer: Option<(Point<Pixels>, Instant)>,
}

impl Global for Infos {}

pub fn watch_pointer() -> impl IntoElement {
    canvas(
        |_, _, _| {},
        |_, (), window, _| {
            window.on_mouse_event(|event: &MouseMoveEvent, phase, _, cx| {
                if phase == DispatchPhase::Capture {
                    let infos = cx.default_global::<Infos>();
                    if infos.pointer.is_none_or(|(at, _)| at != event.position) {
                        infos.pointer = Some((event.position, Instant::now()));
                    }
                }
            });
        },
    )
    .absolute()
    .size_0()
}

fn moved_since(then: Instant, cx: &App) -> bool {
    cx.try_global::<Infos>().and_then(|infos| infos.pointer).is_none_or(|(_, at)| at + JUST >= then)
}

#[derive(IntoElement)]
pub struct About {
    thing: Thing,
    child: AnyElement,
}

pub fn about(thing: impl Into<Thing>, child: impl IntoElement) -> About {
    About { thing: thing.into(), child: child.into_any_element() }
}

struct Rest {
    thing: Thing,
    holder: FocusHandle,
    bounds: Option<Bounds<Pixels>>,
    placed: Option<Bounds<Pixels>>,
    face: Option<Entity<Face>>,
    leaves: Option<(Bounds<Pixels>, Entity<Face>)>,
    by_key: bool,
    on_item: bool,
    on_card: bool,
    wait: Option<Task<()>>,
    gone: Option<Task<()>>,
    keys: Option<Subscription>,
}

fn id_of(window: &Window) -> WindowId {
    window.window_handle().window_id()
}

fn remember(name: String, rest: &Entity<Rest>, window: &Window, cx: &mut App) {
    let infos = cx.default_global::<Infos>();
    if infos.spots.len() >= MOST_SPOTS {
        infos.spots.retain(|_, own| own.upgrade().is_some());
    }
    infos.spots.insert((id_of(window), name), rest.downgrade());
}

fn spot_of(thing: &Thing, window: &Window, cx: &App) -> Option<Entity<Rest>> {
    cx.try_global::<Infos>()?.spots.get(&(id_of(window), thing.name()))?.upgrade()
}

fn open_one(cx: &App) -> Option<Entity<Rest>> {
    cx.try_global::<Infos>()?.open.as_ref()?.upgrade()
}

fn wanted(cx: &mut App) -> bool {
    own::install(cx);
    own::get(own::REST, cx) != "false"
}

impl Rest {
    fn new(thing: Thing, cx: &mut Context<Self>) -> Self {
        Self {
            thing,
            holder: cx.focus_handle(),
            bounds: None,
            placed: None,
            face: None,
            leaves: None,
            by_key: false,
            on_item: false,
            on_card: false,
            wait: None,
            gone: None,
            keys: None,
        }
    }

    fn shown(&self) -> bool {
        self.placed.is_some()
    }

    fn hovered(&mut self, on: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.on_item = on;
        if on && let Some(other) = open_one(cx).filter(|other| *other != cx.entity()) {
            other.update(cx, |other, cx| {
                if !other.by_key {
                    other.close(cx);
                }
            });
        }
        if on && !self.shown() {
            return self.soon(window, cx);
        }
        self.settle(cx);
    }

    fn settle(&mut self, cx: &mut Context<Self>) {
        self.wait = None;
        if self.on_item || self.on_card {
            return;
        }
        if !self.shown() {
            self.face = None;
            return;
        }
        if self.by_key {
            return;
        }
        self.wait = Some(cx.spawn(async move |rest, cx| {
            cx.background_executor().timer(CLOSE_AFTER).await;
            rest.update(cx, Self::close).ok();
        }));
    }

    fn soon(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !wanted(cx) || layers::any(window, cx) || cx.has_active_drag() {
            return;
        }
        let entered = Instant::now();
        self.wait = Some(cx.spawn_in(window, async move |rest, cx| {
            loop {
                cx.background_executor().timer(FILL_AFTER).await;
                if rest.update(cx, |_, cx| moved_since(entered, cx)).unwrap_or(true) {
                    break;
                }
            }
            rest.update(cx, |rest, cx| rest.fill(cx)).ok();
            cx.background_executor().timer(OPEN_AFTER).await;
            rest.update_in(cx, |rest, window, cx| {
                if rest.on_item && !layers::any(window, cx) {
                    rest.open(false, window, cx);
                }
            })
            .ok();
        }));
    }

    fn fill(&mut self, cx: &mut Context<Self>) {
        let thing = self.thing.clone();
        self.face = Some(cx.new(|cx| Face::new(thing, cx)));
    }

    fn open(&mut self, by_key: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(bounds) = self.bounds else { return };
        if !by_key && place(bounds, window.viewport_size(), window.rem_size() / 16., false).is_none() {
            return;
        }
        let own = cx.entity();
        if let Some(other) = open_one(cx).filter(|other| *other != own) {
            other.update(cx, Self::close);
        }
        let leaving = cx.default_global::<Infos>().leaving.take().and_then(|other| other.upgrade());
        if let Some(other) = leaving.filter(|other| *other != own) {
            other.update(cx, Self::leave);
        }
        if self.face.is_none() {
            self.fill(cx);
        }
        (self.placed, self.by_key, self.leaves) = (Some(bounds), by_key, None);
        (self.wait, self.gone) = (None, None);
        let here = id_of(window);
        let rest = cx.weak_entity();
        self.keys = Some(cx.intercept_keystrokes(move |event, window, cx| {
            if id_of(window) == here && event.keystroke.key == "escape" {
                cx.stop_propagation();
                cx.default_global::<Infos>().following = false;
                rest.update(cx, Self::close).ok();
            }
        }));
        cx.default_global::<Infos>().open = Some(own.downgrade());
        cx.notify();
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        let was = self.placed.take();
        if let Some(placed) = was {
            self.leaves = self.face.take().filter(|_| !self.by_key).map(|face| (placed, face));
        }
        if was.is_some() && self.leaves.is_some() {
            cx.default_global::<Infos>().leaving = Some(cx.weak_entity());
            self.gone = Some(cx.spawn(async move |rest, cx| {
                cx.background_executor().timer(GONE_BY).await;
                rest.update(cx, Self::leave).ok();
            }));
        }
        (self.face, self.wait, self.by_key, self.on_card) = (None, None, false, false);
        if self.keys.take().is_some() && open_one(cx).is_some_and(|open| open == cx.entity()) {
            cx.default_global::<Infos>().open = None;
        }
        if was.is_some() {
            cx.notify();
        }
    }

    fn leave(&mut self, cx: &mut Context<Self>) {
        if self.leaves.take().is_some() {
            cx.notify();
        }
    }
}

fn far(one: Bounds<Pixels>, other: Bounds<Pixels>) -> bool {
    let away = |one: Pixels, other: Pixels| (one - other).abs() >= px(MOVED);
    away(one.top(), other.top()) || away(one.left(), other.left())
}

fn measured(rest: &Entity<Rest>, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App) {
    let (moved, by_key) = rest.update(cx, |rest, _| {
        rest.bounds = Some(bounds);
        (rest.placed.is_some_and(|placed| far(placed, bounds)), rest.by_key)
    });
    let shown = rest.read(cx).shown();
    let following = cx.try_global::<Infos>().is_some_and(|infos| infos.following);
    let focused = following && rest.read(cx).holder.contains_focused(window, cx);
    let own = rest.clone();
    if focused && !shown {
        window.defer(cx, move |window, cx| own.update(cx, |rest, cx| rest.open(true, window, cx)));
    } else if focused && moved {
        window.defer(cx, move |_, cx| {
            own.update(cx, |rest, cx| {
                rest.placed = rest.placed.and(rest.bounds);
                cx.notify();
            });
        });
    } else if moved || (shown && by_key && following && !focused) {
        window.defer(cx, move |window, cx| {
            own.update(cx, |rest, cx| rest.close(cx));
            window.on_next_frame(|_, cx| {
                if open_one(cx).is_none() {
                    cx.default_global::<Infos>().following = false;
                }
            });
        });
    }
}

fn place(item: Bounds<Pixels>, window: Size<Pixels>, one: Pixels, anywhere: bool) -> Option<(Anchor, Point<Pixels>)> {
    let (gap, width) = (one * GAP, one * WIDTH);
    let top = item.center().y - one * ABOVE_MIDDLE;
    if item.right() + gap + width + gap <= window.width {
        return Some((Anchor::TopLeft, point(item.right() + gap, top)));
    }
    if item.left() - gap - width >= gap {
        return Some((Anchor::TopRight, point(item.left() - gap, top)));
    }
    if !anywhere {
        return None;
    }
    let right = item.right().min(window.width - gap);
    let above = item.center().y > window.height / 2.;
    Some(if above {
        (Anchor::BottomRight, point(right, item.top() - gap))
    } else {
        (Anchor::TopRight, point(right, item.bottom() + gap))
    })
}

fn beside(item: Bounds<Pixels>, anchor: Anchor, at: Point<Pixels>, one: Pixels) -> Option<Bounds<Pixels>> {
    let own = Size { width: one * WIDTH * BEGINS, height: item.size.height };
    match anchor {
        Anchor::TopLeft if at.x > item.right() => Some(Bounds::new(point(at.x, item.top()), own)),
        Anchor::TopRight if at.x < item.left() => Some(Bounds::new(point(at.x - own.width, item.top()), own)),
        _ => None,
    }
}

fn floating(rest: &Entity<Rest>, window: &mut Window, cx: &mut App) -> Option<AnyElement> {
    let own = rest.read(cx);
    let by_key = own.by_key;
    let (item, face, stays) = match (own.placed, own.face.clone(), own.leaves.clone()) {
        (Some(item), Some(face), _) => (item, face, true),
        (_, _, Some((item, face))) => (item, face, false),
        _ => return None,
    };
    let shown = if by_key { 1. } else { motion::grown_for("info-here", stays, FADES, window, cx) };
    if !stays && shown < GONE {
        rest.update(cx, |rest, _| rest.leaves = None);
        return None;
    }
    let one = window.rem_size() / 16.;
    let (anchor, at) = place(item, window.viewport_size(), one, true)?;
    let own = rest.read(cx);
    let look = look::of(cx);
    let body = div()
        .w(u(WIDTH))
        .max_h(window.viewport_size().height - one * GAP * 2.)
        .p(px(1.))
        .flex()
        .flex_col()
        .overflow_hidden()
        .rounded(u(16.))
        .text_color(look.text)
        .opacity(grow::words(shown, stays));
    let place = grow::Place::Beside { anchor, at, margin: one * GAP };
    let fill = grow::Face { fill: look.float, line: look.line, round: one * 16., shadow: look.floating() };
    if !stays {
        let card = body.child(face);
        let over = grow::grow("info-grow", place, shown, fill, card).from(beside(item, anchor, at, one)).stays(false);
        return Some(deferred(over).with_priority(OVER_PAGE).into_any_element());
    }
    let (hovering, leaving) = (rest.downgrade(), rest.downgrade());
    let card = body
        .id("info-card")
        .role(Role::Group)
        .aria_label(format!("About {}", own.thing.title()))
        .occlude()
        .on_hover(move |on, _, cx| {
            hovering
                .update(cx, |rest, cx| {
                    rest.on_card = *on;
                    if *on {
                        rest.by_key = false;
                    }
                    rest.settle(cx);
                })
                .ok();
        })
        .on_mouse_down_out(move |_, _, cx| {
            cx.default_global::<Infos>().following = false;
            leaving.update(cx, Rest::close).ok();
        })
        .child(face)
        .test_support();
    let over = grow::grow("info-grow", place, shown, fill, card).from(beside(item, anchor, at, one));
    Some(deferred(over).with_priority(OVER_PAGE).into_any_element())
}

impl RenderOnce for About {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let name = self.thing.name();
        let id = SharedString::from(format!("about-{name}"));
        let thing = self.thing.clone();
        let rest = window.use_keyed_state(id.clone(), cx, |_, cx| Rest::new(thing, cx));
        rest.update(cx, |rest, _| rest.thing = self.thing);
        remember(name, &rest, window, cx);
        let (hovered, seen) = (rest.clone(), rest.clone());
        div()
            .id(id)
            .relative()
            .flex_none()
            .track_focus(&rest.read(cx).holder)
            .when(!on_phone(), |all| {
                all.on_hover(move |on, window, cx| hovered.update(cx, |rest, cx| rest.hovered(*on, window, cx)))
            })
            .child(self.child)
            .child(
                canvas(move |bounds, window, cx| measured(&seen, bounds, window, cx), |_, _, _, _| {})
                    .absolute()
                    .inset_0(),
            )
            .children(floating(&rest, window, cx))
    }
}

pub fn info_card(thing: &Thing, at: Option<At>, window: &mut Window, cx: &mut App) {
    let known = spot_of(thing, window, cx).filter(|rest| rest.read(cx).bounds.is_some());
    let Some(rest) = known else {
        let (thing, title) = (thing.clone(), format!("About {}", thing.title()));
        let at = at.unwrap_or_else(|| At::Point(window.mouse_position()));
        let face = cx.new(|cx| Face::new(thing, cx));
        layers::panel(title, face, at, WIDTH, window, cx);
        return;
    };
    if rest.read(cx).shown() {
        return close_info(window, cx);
    }
    let focused = rest.read(cx).holder.contains_focused(window, cx);
    cx.default_global::<Infos>().following = focused;
    rest.update(cx, |rest, cx| rest.open(true, window, cx));
}

#[cfg(target_os = "android")]
pub fn closed_info(window: &mut Window, cx: &mut App) -> bool {
    let open = open_one(cx).is_some_and(|rest| rest.read(cx).shown());
    close_info(window, cx);
    open
}

pub fn close_info(_: &mut Window, cx: &mut App) {
    cx.default_global::<Infos>().following = false;
    if let Some(open) = open_one(cx) {
        open.update(cx, Rest::close);
    }
}

pub fn place_of(thing: &Thing, window: &mut Window, cx: &mut App) -> At {
    let bounds = spot_of(thing, window, cx).and_then(|rest| rest.read(cx).bounds);
    match bounds {
        Some(bounds) if bounds.size.height <= window.rem_size() * (LOW / 16.) => At::Under(bounds),
        Some(bounds) => At::Point(bounds.center()),
        None => At::Point(window.mouse_position()),
    }
}

struct Face {
    thing: Thing,
    show: Show,
    card: Watch<ShowCard>,
    season: Watch<SeasonNumber>,
    focus: FocusHandle,
    waited: bool,
    came: Option<Instant>,
}

impl Focusable for Face {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

fn release_words(row: &Row) -> String {
    let facts = [row.resolution.as_str(), row.group.as_str(), row.codec.as_str()];
    let facts: Vec<&str> = facts.into_iter().filter(|fact| !fact.is_empty()).collect();
    facts.join(" · ")
}

fn state_tone(status: Option<&str>) -> Tone {
    match status {
        Some("RELEASING" | "NOT_YET_RELEASED") => Tone::Air,
        Some("HIATUS") => Tone::Wait,
        _ => Tone::Plain,
    }
}

fn outside(id: i64, mal: Option<i64>) -> Vec<(&'static str, &'static str, String)> {
    let mal = mal
        .filter(|mal| *mal > 0)
        .map(|mal| ("MyAnimeList", "myanimelist", format!("https://myanimelist.net/anime/{mal}")));
    let anilist = (id > 0).then(|| ("AniList", "anilist", format!("https://anilist.co/anime/{id}")));
    mal.into_iter().chain(anilist).collect()
}

fn go(place: Place, window: &mut Window, cx: &mut App) {
    close_info(window, cx);
    layers::close(window, cx);
    nav::open(place, window, cx);
}

fn play(show: i64, episode: i64, window: &mut Window, cx: &mut App) {
    close_info(window, cx);
    layers::close(window, cx);
    nav::play(Playing::new(show, episode), window, cx);
}

fn later(run: impl Fn(&mut Window, &mut App) + Clone + 'static) -> impl Fn(&gpui::ClickEvent, &mut Window, &mut App) {
    move |_, window: &mut Window, cx: &mut App| {
        let run = run.clone();
        window.defer(cx, move |window, cx| run(window, cx));
    }
}

fn small(words: impl Into<SharedString>, ink: Hsla) -> Div {
    div().small_words().text_color(ink).child(words.into())
}

fn starred(facts: &[&str], ink: Hsla) -> StyledText {
    let line = facts.join(" · ").replace("★ ", "★\u{a0}");
    let gold =
        line.find('★').map(|from| (from..line[from..].find(" · ").map_or(line.len(), |to| from + to), ink.into()));
    StyledText::new(line).with_highlights(gold)
}

impl Face {
    fn new(thing: Thing, cx: &mut Context<Self>) -> Self {
        let show = thing.show().unwrap_or_default();
        Self {
            card: store::watch(ShowCard(show.id), cx),
            season: store::watch(SeasonNumber(show.id), cx),
            thing,
            show,
            focus: cx.focus_handle(),
            waited: false,
            came: None,
        }
    }

    fn lit(&mut self, window: &mut Window, cx: &App) -> f32 {
        if matches!(self.card.look(cx), Known::Loading) {
            (self.waited, self.came) = (true, None);
            return 1.;
        }
        if std::mem::take(&mut self.waited) && !cx.reduce_motion() && !window.last_input_was_keyboard() {
            self.came = Some(Instant::now());
        }
        let lit = self.came.map_or(1., |came| (came.elapsed().as_secs_f32() / motion::QUICK.as_secs_f32()).min(1.));
        if lit < 1. {
            window.request_animation_frame();
        }
        lit
    }

    fn listed(&self) -> Option<&Episode> {
        match &self.thing {
            Thing::Episode(it) if it.place == In::List => Some(it),
            _ => None,
        }
    }

    fn started(&self, show: &Show) -> bool {
        match &self.thing {
            Thing::Episode(it) => it.started,
            _ => show.play(&clock()).is_some_and(|(_, started)| started),
        }
    }

    fn plays(&self, show: &Show, hover: &Hover) -> Option<(i64, String)> {
        match &self.thing {
            Thing::Episode(it) if !it.out => None,
            Thing::Episode(it) => Some((it.number, play_label(it.number, it.started, show.film()))),
            _ => hover.play.clone(),
        }
    }

    fn links(show: &Show) -> Div {
        let links = outside(show.id, show.mal).into_iter().map(|(name, sign, link)| {
            icon_button(name, sign, format!("Open on {name}")).on_click(move |_, _, cx| cx.open_url(&link))
        });
        div().ml_auto().mr(u(-8.)).my(u(-9.)).flex().flex_none().children(links)
    }

    fn foot(show: &Show, plays: Option<(i64, String)>, look: &Look) -> Div {
        let id = show.id;
        let own = plays.is_none();
        let details = button("details", "Details").on_click(later(move |window, cx| go(Place::Show(id), window, cx)));
        let main = plays.map(|(episode, words)| {
            let main = button("play", words).main().icon("play").wide();
            div().flex_1().min_w_0().child(main.on_click(later(move |window, cx| play(id, episode, window, cx))))
        });
        div()
            .flex_none()
            .px(u(16.))
            .py(u(10.))
            .border_t_1()
            .border_color(look.line)
            .flex()
            .items_center()
            .gap(u(8.))
            .children(main)
            .child(if own { div().flex_1().child(details.wide()) } else { div().flex_none().child(details) })
    }

    fn picture(&self, hover: &Hover, look: &Look, cx: &App) -> Div {
        let known = self.card.data(cx);
        let banner = known.as_ref().and_then(|card| card.banner.clone()).filter(|url| !url.is_empty());
        let large = known.as_ref().and_then(|card| card.cover_large.clone()).or_else(|| self.show.large.clone());
        let art = match (&banner, large.or_else(|| self.show.cover.clone())) {
            (Some(banner), _) => picture(SharedString::from(banner.clone())),
            (None, cover) => picture(cover.map(SharedString::from)).at(0.5, 0.22),
        };
        let shade =
            linear_gradient(0., linear_color_stop(look.float, 0.), linear_color_stop(look.float.opacity(0.), 0.8));
        let status = known.as_ref().and_then(|card| card.status.clone()).or_else(|| self.show.airing.clone());
        let named = [&hover.format, &hover.seasons].into_iter().filter(|words| !words.is_empty()).cloned();
        div()
            .relative()
            .flex_none()
            .w_full()
            .h(u(112.))
            .rounded_t(u(15.))
            .bg(look.card)
            .child(art.colour(self.show.colour.clone().map(SharedString::from)).size_full().rounded_t(u(15.)))
            .child(div().absolute().inset_0().rounded_t(u(15.)).bg(shade))
            .child(
                div()
                    .absolute()
                    .top(u(10.))
                    .left(u(10.))
                    .right(u(10.))
                    .flex()
                    .gap(u(6.))
                    .children(named.map(|words| badge(words, Tone::Plain, cx)))
                    .child(div().flex_1())
                    .children(hover.status.map(|words| badge(words, state_tone(status.as_deref()), cx))),
            )
    }

    fn numbers(hover: &Hover, show: &Show, look: &Look) -> Div {
        let chip = |words: SharedString| {
            div()
                .h(u(26.))
                .px(u(8.))
                .flex()
                .items_center()
                .gap(u(4.))
                .rounded(u(6.))
                .bg(look.control)
                .small_words()
                .text_color(look.control_text)
                .child(words)
        };
        let score = hover.score.clone().map(|score| {
            let star = icon("star-fill").size(u(14.)).text_color(look.wait_mark);
            chip(SharedString::default()).child(star).child(score)
        });
        let rest = [&hover.episodes, &hover.length].into_iter().flatten().cloned().map(|words| chip(words.into()));
        let chips = div().flex_1().min_w_0().flex().flex_wrap().gap(u(6.)).children(score).children(rest);
        div().min_h(u(26.)).flex().items_center().gap(u(6.)).child(chips).child(Self::links(show))
    }

    fn whole_show(&self, lit: f32, look: &Look, cx: &App) -> Div {
        let show = self.show.now(cx);
        let mut card = self.card.data(cx).map_or_else(|| show.card(), |card| (*card).clone());
        (card.progress, card.list_status) = (show.progress, show.status);
        let season = self.season.data(cx);
        let hover = Hover::of(&card, season.as_deref(), self.started(&show), &clock());
        let edge = look::cover_colour(card.color.as_deref()).unwrap_or(look.accent_text);
        let told = self.card.look(cx);
        let rows = hover.rows.iter().map(|(name, value)| {
            div()
                .flex()
                .gap(u(8.))
                .child(small(*name, look.quiet).w(u(60.)).flex_none())
                .child(small(value.clone(), look.body).flex_1().min_w_0().truncate())
        });
        let coming = hover.coming.clone().map(|words| {
            div()
                .flex()
                .items_center()
                .gap(u(6.))
                .child(icon("clock").size(u(14.)).text_color(look.air))
                .child(small(words, look.air))
        });
        let synopsis = (!hover.synopsis.is_empty()).then(|| {
            let words = small(hover.synopsis.clone(), look.body).line_clamp(4).text_ellipsis();
            div().flex().gap(u(10.)).child(div().w(u(3.)).flex_none().bg(edge)).child(words.flex_1().min_w_0())
        });
        let watched = hover.watched.clone().map(|(words, part)| {
            let share = (part / 100.).clamp(0., 1.) as f32;
            let line = div().h(u(4.)).w(gpui::relative(share)).rounded_full().bg(look.accent);
            div()
                .flex()
                .flex_col()
                .gap(u(4.))
                .child(small(words, look.muted))
                .child(div().h(u(4.)).w_full().rounded_full().bg(look.control).child(line))
        });
        let waiting = matches!(told, Known::Loading).then(|| {
            let facts = hover.rows.is_empty().then(|| skeleton("waiting-facts").block(None, 62.));
            div().flex().flex_col().gap(u(10.)).child(skeleton("waiting").block(None, 72.)).children(facts)
        });
        let failed = matches!(told, Known::Failed(_) | Known::Away)
            .then(|| small("Couldn't load more about this show.", look.muted));
        let known = Show { mal: card.mal_id.or(show.mal), ..show };
        let words = div()
            .id("words")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .restrict_scroll_to_axis()
            .px(u(16.))
            .pb(u(12.))
            .flex()
            .flex_col()
            .gap(u(10.))
            .child(
                div()
                    .child(
                        div()
                            .strong_words()
                            .text_color(look.text)
                            .line_clamp(2)
                            .text_ellipsis()
                            .child(card.title.clone()),
                    )
                    .when(!hover.other_title.is_empty(), |all| {
                        all.child(small(hover.other_title.clone(), look.muted).truncate())
                    }),
            )
            .child(Self::numbers(&hover, &known, look))
            .children(coming)
            .children(synopsis.map(|words| words.opacity(lit)))
            .children(waiting)
            .children(failed)
            .when(!hover.rows.is_empty(), |all| {
                all.child(div().flex().flex_col().gap(u(4.)).opacity(lit).children(rows))
            })
            .children(watched);
        let plays = self.plays(&known, &hover);
        div()
            .flex()
            .flex_col()
            .min_h_0()
            .child(self.picture(&hover, look, cx))
            .child(words)
            .child(Self::foot(&known, plays, look))
    }

    fn one_episode(&self, it: &Episode, look: &Look, cx: &App) -> Div {
        let release = table::rows_of(it, cx).first().map(release_words).filter(|words| !words.is_empty());
        let still = picture(it.picture.clone().map(SharedString::from));
        let still = if it.spoiler { still.soft() } else { still };
        let named = !it.title.is_empty() && it.title != format!("Episode {}", it.shown);
        let facts: Vec<&str> = it.facts.iter().map(String::as_str).filter(|words| !words.is_empty()).collect();
        let known = Show { mal: self.show.mal, ..self.show.now(cx) };
        let words = div()
            .id("words")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .restrict_scroll_to_axis()
            .px(u(16.))
            .py(u(12.))
            .flex()
            .flex_col()
            .gap(u(8.))
            .child(
                div()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .child(small(format!("Episode {}", it.shown), look.muted).flex_1().min_w_0())
                            .child(Self::links(&known)),
                    )
                    .when(named, |all| all.child(div().strong_words().text_color(look.text).child(it.title.clone()))),
            )
            .when(!facts.is_empty(), |all| {
                all.child(div().small_words().text_color(look.muted).child(starred(&facts, look.wait)))
            })
            .when(!it.synopsis.is_empty(), |all| {
                all.child(div().body_words().text_color(look.body).child(it.synopsis.clone()))
            })
            .children(release.map(|words| small(format!("On {}: {words}", here!()), look.muted)));
        let art = div().relative().flex_none().w_full().h(u(191.)).rounded_t(u(15.)).bg(look.card);
        let art = art.child(still.size_full().rounded_t(u(15.)));
        let plays = it.out.then(|| (it.number, play_label(it.number, it.started, it.show.film())));
        div()
            .flex()
            .flex_col()
            .min_h_0()
            .when(it.picture.is_some(), |all| all.child(art))
            .child(words)
            .child(Self::foot(&known, plays, look))
    }
}

impl Render for Face {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = look::of(cx).clone();
        let lit = self.lit(window, cx);
        let all = match self.listed() {
            Some(it) => self.one_episode(it, &look, cx),
            None => self.whole_show(lit, &look, cx),
        };
        all.track_focus(&self.focus)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(left: f32, top: f32, width: f32, height: f32) -> Bounds<Pixels> {
        Bounds { origin: point(px(left), px(top)), size: gpui::size(px(width), px(height)) }
    }

    #[test]
    fn the_card_never_lies_over_its_cover() {
        let window = gpui::size(px(1360.), px(860.));
        let at = |item, anywhere| place(item, window, px(1.), anywhere);
        assert_eq!(at(item(100., 300., 180., 270.), false), Some((Anchor::TopLeft, point(px(292.), px(215.)))));
        assert_eq!(at(item(1100., 300., 180., 270.), false), Some((Anchor::TopRight, point(px(1088.), px(215.)))));
        assert_eq!(at(item(80., 100., 1240., 100.), false), None);
        assert_eq!(at(item(80., 100., 1240., 100.), true), Some((Anchor::TopRight, point(px(1320.), px(212.)))));
        assert_eq!(at(item(80., 700., 1240., 100.), true), Some((Anchor::BottomRight, point(px(1320.), px(688.)))));
    }

    #[test]
    fn a_small_shake_is_no_scroll() {
        assert!(!far(item(10., 10., 5., 5.), item(12., 13., 5., 5.)));
        assert!(far(item(10., 10., 5., 5.), item(10., 14., 5., 5.)));
    }

    #[test]
    fn links_only_where_the_show_is_known() {
        assert!(outside(-3, None).is_empty());
        let both = outside(5, Some(7));
        assert_eq!(both[0].2, "https://myanimelist.net/anime/7");
        assert_eq!(both[1].2, "https://anilist.co/anime/5");
        assert!(both.iter().all(|(_, sign, _)| crate::assets::has_icon(sign)));
        assert_eq!(outside(5, Some(0)).len(), 1);
    }
}
