use std::time::{Duration, Instant};

use gpui::prelude::*;
use gpui::{
    AnyElement, App, Context, DispatchPhase, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point,
    ResizeEdge, Role, SharedString, Window, black, canvas, deferred, div, white,
};
use gpui_kit::TestSupportExt as _;

use super::Player;
use super::bits::{Spot, measure};
use super::core::{RING_AFTER, Step};
use super::device::{self, Corner};
use super::ending::{STAYED, airs};
use super::float::{self, EDGES, Grab};
use super::televisions::headline;
use crate::look::{self, Class, Words, u};
use crate::nav;
use crate::parts::button::{button, icon_button, spinner};
use crate::parts::layers::{self, At};
use crate::parts::menu::Item;
use crate::parts::{BAR, DOCK_ROOM, DOCK_WIDE, Space, docked, rail, ring_inside, tip, toast};
use crate::rules::watching::{STILL_WATCHING, Spoilers, close_words, small_asked, small_line};
use crate::server::tv::Phase;
use crate::state::tabs::Shape;
use crate::system::afloat::Spot as Place;

pub const UNDER: f32 = 52.;
const EDGE: f32 = 24.;
const PICKING_WIDE: f32 = 860.;
const LEAST: f32 = 320.;
const MOST: f32 = 0.6;
const SIDE: f32 = 8.;
const CORNER: f32 = 24.;
const REACH: f32 = 0.22;
const SIZES: [(&str, f32); 4] = [("Small", 320.), ("Medium", 400.), ("Large", 480.), ("Extra large", 640.)];
const GLIDE: Duration = Duration::from_millis(280);
const FLIGHT: Duration = Duration::from_millis(320);
const LAYER: usize = 5;

#[derive(Default)]
pub struct Small {
    corner: Corner,
    grab: Option<Grab>,
    at: (f32, f32),
    wide: Option<f32>,
    glide: Option<Glide>,
    more: Spot,
    seen: Option<(Shape, Part)>,
    flight: Option<Flight>,
}

type Part = [f32; 4];

#[derive(Clone, Copy)]
struct Flight {
    from: Option<Part>,
    since: Instant,
}

impl Flight {
    fn done(&self) -> f32 {
        (self.since.elapsed().as_secs_f32() / FLIGHT.as_secs_f32()).min(1.)
    }
}

fn flies(was: Option<Shape>, now: Shape) -> bool {
    match (was, now) {
        (None, now) => now == Shape::Full,
        (Some(was), now) => was != now && was != Shape::Own && now != Shape::Own,
    }
}

#[derive(Clone, Copy)]
struct Glide {
    from: (f32, f32),
    since: Instant,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum End {
    Next { counts: bool, yes: Option<&'static str> },
    Asked,
    Over,
}

impl End {
    pub fn yes(self) -> Option<&'static str> {
        match self {
            End::Next { yes, .. } => yes,
            End::Asked => Some("Keep watching"),
            End::Over => None,
        }
    }

    pub fn no(self) -> &'static str {
        match self {
            End::Next { counts, .. } => close_words(counts),
            End::Asked => "Stop here",
            End::Over => close_words(false),
        }
    }
}

pub struct EndWords {
    pub title: String,
    pub line: String,
    pub kind: End,
}

pub fn picture_size(kept: Option<f32>, class: Class, window: (f32, f32)) -> (f32, f32) {
    let usual = match class {
        Class::S | Class::M => 320.,
        Class::L => 400.,
        Class::XL => 480.,
    };
    let tallest = window.1 - BAR - DOCK_ROOM - EDGE - 2. * UNDER;
    let widest = (window.0 - rail() - 2. * EDGE).min(window.0 * MOST).min(tallest * 16. / 9.);
    let wide = kept.map_or(usual, |wide| wide.max(LEAST).min(widest.max(LEAST))).round();
    (wide, (wide * 9. / 16.).round())
}

fn widened(wide: f32, corner: Corner, sides: (f32, f32), by: (f32, f32)) -> f32 {
    let across = if corner.left() { by.0 } else { -by.0 } * sides.0.abs();
    let down = if corner.top() { by.1 } else { -by.1 } * sides.1.abs() * 16. / 9.;
    wide + if across.abs() >= down.abs() { across } else { down }
}

fn landed_in(spot: Place, speed: (f32, f32), window: (f32, f32)) -> Corner {
    let (across, down) = spot.middle();
    let (across, down) = (across + speed.0 * REACH, down + speed.1 * REACH);
    Corner::near(across / window.0.max(1.), down / window.1.max(1.))
}

fn whole_window(window: (f32, f32)) -> Place {
    Place { left: 0., top: BAR, wide: window.0, tall: window.1 - BAR }
}

pub fn viewport(window: &Window) -> (f32, f32) {
    units(Point::new(window.viewport_size().width, window.viewport_size().height), window)
}

pub fn place(corner: Corner, size: (f32, f32), window: (f32, f32), picking: f32) -> (f32, f32) {
    let left = if corner.left() { rail() + EDGE } else { window.0 - size.0 - EDGE };
    let under = under_it(docked(), picking, size.0, window.0);
    let top = if corner.top() { BAR + EDGE } else { window.1 - size.1 - under };
    (left.max(0.), top.max(0.))
}

fn under_it(docked: bool, picking: f32, wide: f32, window: f32) -> f32 {
    let (across, room) = match picking {
        room if room > 0. => (PICKING_WIDE, room.max(EDGE)),
        _ if docked => (DOCK_WIDE, DOCK_ROOM),
        _ => return EDGE,
    };
    let beside = (window - across) / 2. >= wide + 2. * EDGE;
    if beside { EDGE } else { room }
}

pub fn room_below(corner: Corner, size: (f32, f32), window: f32) -> f32 {
    if corner.top() { 0. } else { size.1 + UNDER + under_it(docked(), 0., size.0, window) }
}

pub fn eased(part: f32) -> f32 {
    let curve = |t: f32, first: f32, second: f32| {
        let rest = 1. - t;
        3. * rest * rest * t * first + 3. * rest * t * t * second + t * t * t
    };
    let (mut low, mut high) = (0., 1.);
    for _ in 0..20 {
        let middle = (low + high) / 2.;
        if curve(middle, 0.2, 0.2) < part { low = middle } else { high = middle }
    }
    curve((low + high) / 2., 0.8, 1.)
}

fn between(from: (f32, f32), to: (f32, f32), part: f32) -> (f32, f32) {
    (from.0 + (to.0 - from.0) * part, from.1 + (to.1 - from.1) * part)
}

fn units(at: Point<Pixels>, window: &Window) -> (f32, f32) {
    let one = f32::from(window.rem_size()) / 16.;
    (f32::from(at.x) / one, f32::from(at.y) / one)
}

impl Player {
    pub fn end_words(&self, cx: &Context<Self>) -> Option<EndWords> {
        let core = self.core.read(cx);
        let run = &core.end()?.asked;
        let left = core.counting();
        let around = core.around(false, true, cx);
        let guest = core.room().guest();
        let show = core.facts().title.clone();
        let next = core.facts().next_words.to_string();
        core.with_ahead(cx, |ahead| {
            if ahead.asks(run) {
                let line = small_asked(run.len());
                return Some(EndWords { title: STILL_WATCHING.into(), line, kind: End::Asked });
            }
            if let Some(line) = ahead.small_over(airs(ahead).as_deref()) {
                return Some(EndWords { title: show.to_string(), line, kind: End::Over });
            }
            let card = ahead.card(Spoilers::default(), &around, guest)?;
            let title = if next.is_empty() { format!("Next: {}", card.title) } else { next };
            let kind = End::Next { counts: left.is_some(), yes: card.play };
            Some(EndWords { title, line: small_line(&card, left, &show), kind })
        })
        .flatten()
    }

    pub fn growing(&self, cx: &App) -> bool {
        let shape = self.shape(cx);
        let starts = flies(self.small.seen.map(|(was, _)| was), shape);
        let flies = starts || self.small.flight.is_some_and(|flight| flight.done() < 1.);
        shape == Shape::Full && flies && !cx.reduce_motion()
    }

    pub fn fly(&mut self, shape: Shape, to: Part, window: &Window, cx: &App) -> (Part, f32) {
        let was = self.small.seen;
        if flies(was.map(|(was, _)| was), shape) && !cx.reduce_motion() {
            self.small.flight = Some(Flight { from: was.map(|(_, part)| part), since: Instant::now() });
        }
        let done = self.small.flight.map_or(1., |flight| flight.done());
        if done >= 1. {
            self.small.flight = None;
        } else {
            window.request_animation_frame();
        }
        let part = eased(done);
        let from = self.small.flight.and_then(|flight| flight.from).unwrap_or(to);
        let now = std::array::from_fn(|side| from[side] + (to[side] - from[side]) * part);
        let now = if done >= 1. { to } else { now };
        self.small.seen = Some((shape, now));
        (now, if done >= 1. { 1. } else { part })
    }

    pub fn forget_place(&mut self) {
        self.small.flight = None;
        self.small.seen = self.small.seen.map(|(_, part)| (Shape::Own, part));
    }

    pub fn enlarge(&mut self, window: &Window, cx: &mut Context<Self>) {
        nav::yoru(cx).update(cx, |yoru, cx| {
            let id = yoru.window_of(window);
            yoru.desk.enlarge(id);
            cx.notify();
        });
    }

    fn move_to(&mut self, corner: Corner, from: (f32, f32), cx: &mut Context<Self>) {
        self.small.corner = corner;
        self.small.glide = (!cx.reduce_motion()).then(|| Glide { from, since: Instant::now() });
        device::keep_corner(corner, cx);
        cx.notify();
    }

    fn small_menu(&mut self, at: At, from: (f32, f32), window: &mut Window, cx: &mut Context<Self>) {
        let (player, corner) = (cx.weak_entity(), self.small.corner);
        let act = |words: &'static str, run: fn(&mut Self, &mut Window, &mut Context<Self>)| {
            let player = player.clone();
            Item::run(words, move |window, cx| {
                player.update(cx, |player, cx| run(player, window, cx)).ok();
            })
        };
        let corners = Corner::ALL.map(|to| {
            let player = player.clone();
            let go = move |_: &mut Window, cx: &mut gpui::App| {
                player.update(cx, |player, cx| player.move_to(to, from, cx)).ok();
            };
            Item::run(to.name(), go).ticked(to == corner)
        });
        let now = self
            .small
            .wide
            .unwrap_or_else(|| picture_size(device::of(cx).small_wide(), Space::of(window).class, viewport(window)).0);
        let sizes = SIZES.map(|(name, wide)| {
            let player = player.clone();
            let go = move |_: &mut Window, cx: &mut gpui::App| {
                device::keep_small_wide(wide, cx);
                player.update(cx, |_, cx| cx.notify()).ok();
            };
            Item::run(name, go).ticked((now - wide).abs() < 1.)
        });
        let items = vec![
            act("Back to the player", |player, window, cx| player.enlarge(window, cx)).icon("maximize"),
            act("Picture in picture", |player, window, cx| player.own_window(window, cx)).icon("picture-in-picture-2"),
            Item::more("Move to", corners.into()).icon("arrow-up-down"),
            Item::more("Size", sizes.into()).icon("scaling"),
            Item::line(),
            act("Stop", |player, window, cx| player.stop(window, cx)).icon("x").keys("Shift+Esc"),
        ];
        layers::menu("Small player", items, at, window, cx);
    }

    pub fn small_lines(&self, end: Option<&EndWords>, cx: &Context<Self>) -> (SharedString, SharedString, bool) {
        let core = self.core.read(cx);
        let facts = core.facts();
        if let Some(end) = end {
            return (end.title.clone().into(), end.line.clone().into(), false);
        }
        if let Step::Tv(tv) = core.step() {
            let lost = core.lost_tv();
            return (facts.title.clone(), headline(tv, lost).into(), lost || tv.phase == Phase::Failed);
        }
        let wrong = match core.step() {
            Step::Broken { .. } | Step::Refused(_) => Some("Playback stopped"),
            Step::Settings | Step::Finding | Step::Loading => Some("Starting…"),
            _ if core.yoru_gone() => Some("Can't reach Yoru"),
            _ => None,
        };
        let line = wrong.map_or_else(|| facts.line.clone(), SharedString::from);
        (facts.title.clone(), line, wrong.is_some())
    }

    fn settle_glide(&mut self, to: (f32, f32), window: &Window) -> (f32, f32) {
        if self.small.moves() {
            return self.small.at;
        }
        let Some(glide) = self.small.glide else { return to };
        let part = glide.since.elapsed().as_secs_f32() / GLIDE.as_secs_f32();
        if part >= 1. {
            self.small.glide = None;
            return to;
        }
        window.request_animation_frame();
        between(glide.from, to, eased(part))
    }

    pub fn small_player(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let look = look::of(cx).clone();
        let space = Space::of(window);
        let viewport = viewport(window);
        let kept = self.small.wide.or_else(|| device::of(cx).small_wide());
        let (wide, tall) = picture_size(kept, space.class, viewport);
        let end = self.end_words(cx);
        let asks = end.as_ref().map(|end| end.kind).filter(|kind| *kind != End::Over);
        let under = if asks.is_some() { UNDER * 2. } else { UNDER };
        let whole = (wide, tall + under);
        if self.small.grab.is_none() {
            self.small.corner = device::of(cx).corner();
        }
        let home = place(self.small.corner, whole, viewport, toast::raised(cx));
        let (left, top) = self.settle_glide(home, window);
        let ([left, top, wide, tall], landed) = self.fly(Shape::Small, [left, top, wide, tall], window, cx);
        let moving = landed < 1.;
        let player = cx.entity();
        let core = self.core.read(cx);
        let status = core.status();
        let waits = core.waits(cx).is_some_and(|(passed, _)| passed >= RING_AFTER) || core.starting(cx).is_some();
        let dark = !matches!(core.step(), Step::Ready) && !core.keeps_last();
        let still = core.facts().still.clone();
        let (title, line, wrong) = self.small_lines(end.as_ref(), cx);
        let ring = ring_inside(&look);
        let spot = Place { left, top, wide, tall: tall + under };
        let hold = move |player: &mut Self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>| {
            window.prevent_default();
            player.small.hold(None, spot, units(event.position, window));
            cx.notify();
        };
        let picture = div()
            .relative()
            .w_full()
            .h(u(tall))
            .bg(black())
            .child(
                canvas(
                    move |bounds, window, cx| {
                        let core = player.read(cx).core.clone();
                        core.update(cx, |core, cx| core.lay(bounds, 0., moving, window, cx));
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .inset_0(),
            )
            .child(
                deferred(
                    div()
                        .id("small-picture")
                        .role(Role::Button)
                        .aria_label("Back to the player")
                        .absolute()
                        .inset_0()
                        .overflow_hidden()
                        .cursor_pointer()
                        .occlude()
                        .tooltip(tip("Back to the player"))
                        .flex()
                        .items_center()
                        .justify_center()
                        .on_mouse_down(MouseButton::Left, cx.listener(hold))
                        .on_mouse_down(
                            MouseButton::Right,
                            cx.listener(move |player, event: &MouseDownEvent, window, cx| {
                                cx.stop_propagation();
                                player.small_menu(At::Point(event.position), (left, top), window, cx);
                            }),
                        )
                        .on_click(cx.listener(|player, _, window, cx| player.enlarge(window, cx)))
                        .when(dark && !still.is_empty(), |it| {
                            it.child(div().absolute().inset_0().child(crate::images::picture(still).size_full()))
                                .child(div().absolute().inset_0().bg(black().opacity(0.6)))
                        })
                        .when(waits, |it| it.child(spinner("small-ring", 32., white())))
                        .test_support(),
                )
                .with_priority(LAYER),
            );
        let (sign, name) = if status.playing { ("pause", "Pause") } else { ("play", "Play") };
        let words = div()
            .id("small-title")
            .role(Role::Button)
            .aria_label(format!("Back to {title}"))
            .tab_index(0)
            .flex_1()
            .min_w_0()
            .h(u(44.))
            .px(u(6.))
            .rounded(u(8.))
            .cursor_pointer()
            .flex()
            .flex_col()
            .justify_center()
            .focus_visible(move |it| it.shadow(ring))
            .on_click(cx.listener(|player, _, window, cx| player.enlarge(window, cx)))
            .child(div().label_words().text_color(look.text).truncate().child(title))
            .child(div().small_words().text_color(if wrong { look.wait } else { look.muted }).truncate().child(line))
            .test_support();
        let more = div().relative().flex_none().child(measure(&self.small.more)).child(
            icon_button("small-more", "ellipsis", "More").on_click(cx.listener(move |player, _, window, cx| {
                let at = At::Above(player.small.more.get());
                player.small_menu(at, (left, top), window, cx);
            })),
        );
        let bar = div()
            .id("small-bar")
            .on_mouse_down(MouseButton::Left, cx.listener(hold))
            .h(u(UNDER))
            .px(u(4.))
            .flex()
            .items_center()
            .child(icon_button("small-play", sign, name).on_click(cx.listener(|player, _, window, cx| {
                match player.core.read(cx).tv().is_some_and(|tv| tv.phase.over()) {
                    true => player.enlarge(window, cx),
                    false => player.play_pause(cx),
                }
            })))
            .child(words)
            .child(more)
            .child(
                icon_button("small-close", "x", "Stop the episode")
                    .on_click(cx.listener(|player, _, window, cx| player.stop(window, cx))),
            );
        let answers = asks.map(|kind| {
            let play = kind.yes().map(|words| {
                let play = cx.listener(move |player, _, _, cx| player.go_on(kind, cx));
                div().flex_1().child(button("small-next", words).main().wide().on_click(play))
            });
            let by = if kind == End::Asked { STAYED } else { "small" };
            let close = button("small-dismiss", kind.no())
                .wide()
                .on_click(cx.listener(move |player, _, window, cx| player.dismiss(by, window, cx)));
            let close = div().flex_1().child(close);
            div().h(u(UNDER)).px(u(8.)).flex().items_center().gap(u(8.)).children(play).child(close)
        });
        let catcher = self.small.grab.is_some().then(|| self.catcher(cx));
        let sizers = (!moving).then(|| self.sizers(spot, cx)).into_iter().flatten();
        div()
            .absolute()
            .inset_0()
            .child(
                div()
                    .id("small-player")
                    .role(Role::Group)
                    .aria_label("Small player")
                    .absolute()
                    .left(u(left))
                    .top(u(top))
                    .w(u(wide))
                    .h(u(tall + under))
                    .track_focus(&self.focus)
                    .on_any_mouse_down(|_, window, _| window.prevent_default())
                    .occlude()
                    .bg(look.float)
                    .shadow(look.floating())
                    .text_color(look.text)
                    .child(picture)
                    .child(bar.opacity(landed))
                    .children(answers.map(|answers| answers.opacity(landed)))
                    .children(sizers)
                    .test_support(),
            )
            .children(catcher)
            .into_any_element()
    }

    fn sizers(&self, spot: Place, cx: &mut Context<Self>) -> [AnyElement; 3] {
        let corner = self.small.corner;
        let (across, down) = (if corner.left() { 1. } else { -1. }, if corner.top() { 1. } else { -1. });
        let ways = [("small-size-side", (across, 0.)), ("small-size-end", (0., down)), ("small-size", (across, down))];
        ways.map(|(name, sides)| {
            let edge = EDGES.into_iter().find(|edge| float::sides(*edge) == sides);
            let strip = div()
                .id(name)
                .role(Role::Splitter)
                .aria_label("Size of the small player")
                .absolute()
                .occlude()
                .map(|it| match sides {
                    (_, 0.) => it.top_0().bottom_0().w(u(SIDE)).cursor_ew_resize(),
                    (0., _) => it.left_0().right_0().h(u(SIDE)).cursor_ns_resize(),
                    _ if across == down => it.size(u(CORNER)).cursor_nwse_resize(),
                    _ => it.size(u(CORNER)).cursor_nesw_resize(),
                })
                .when(sides.0 < 0., |it| it.left_0())
                .when(sides.0 > 0., |it| it.right_0())
                .when(sides.1 < 0., |it| it.top_0())
                .when(sides.1 > 0., |it| it.bottom_0())
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |player, event: &MouseDownEvent, window, cx| {
                        cx.stop_propagation();
                        window.prevent_default();
                        player.small.hold(edge, spot, units(event.position, window));
                        cx.notify();
                    }),
                )
                .test_support();
            deferred(strip).with_priority(LAYER).into_any_element()
        })
    }

    fn pull_small(&mut self, event: &MouseMoveEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.small.grab.is_some() && event.pressed_button != Some(MouseButton::Left) {
            return self.drop_small(window, cx);
        }
        let (at, viewport, class) = (units(event.position, window), viewport(window), Space::of(window).class);
        let Some(grab) = &mut self.small.grab else { return };
        let Some(by) = grab.pull(at, Instant::now(), 1.) else { return };
        let spot = grab.spot;
        match grab.edge {
            Some(edge) => {
                let wide = widened(spot.wide, self.small.corner, float::sides(edge), by);
                self.small.wide = Some(picture_size(Some(wide), class, viewport).0);
            }
            None => {
                let moved = Place { left: spot.left + by.0, top: spot.top + by.1, ..spot };
                let held = float::inside(moved, whole_window(viewport));
                self.small.at = (held.left, held.top);
            }
        }
        cx.notify();
    }

    fn drop_small(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let moves = self.small.moves();
        let Some(grab) = self.small.grab.take() else { return };
        cx.notify();
        if let Some(wide) = self.small.wide.take() {
            device::keep_small_wide(wide, cx);
        }
        if moves {
            let (left, top) = self.small.at;
            let corner = landed_in(Place { left, top, ..grab.spot }, grab.speed(Instant::now()), viewport(window));
            self.move_to(corner, (left, top), cx);
        }
    }

    fn catcher(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let moves = self.small.moves();
        let player = cx.entity();
        let hears = canvas(
            |_, _, _| {},
            move |_, _, window, _| {
                window.on_mouse_event({
                    let player = player.clone();
                    move |event: &MouseMoveEvent, phase, window, cx| {
                        if phase == DispatchPhase::Capture {
                            player.update(cx, |player, cx| player.pull_small(event, window, cx));
                        }
                    }
                });
                window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
                    if phase == DispatchPhase::Capture && event.button == MouseButton::Left {
                        player.update(cx, |player, cx| player.drop_small(window, cx));
                    }
                });
            },
        );
        deferred(
            div()
                .absolute()
                .inset_0()
                .when(moves, |it| it.occlude().cursor_grabbing())
                .child(hears.absolute().top_0().left_0().size_full()),
        )
        .with_priority(LAYER + 1)
    }
}

impl Small {
    fn hold(&mut self, edge: Option<ResizeEdge>, spot: Place, from: (f32, f32)) {
        self.glide = None;
        self.at = (spot.left, spot.top);
        self.grab = Some(Grab::new(edge, spot, from, Instant::now()));
    }

    fn moves(&self) -> bool {
        self.grab.as_ref().is_some_and(|grab| grab.moved && grab.edge.is_none())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_stands_clear_of_the_rail_and_the_bar() {
        assert_eq!((under_it(true, 0., 400., 1360.), under_it(true, 0., 480., 2560.)), (DOCK_ROOM, EDGE));
        assert_eq!(under_it(false, 0., 400., 1360.), EDGE);
        assert_eq!((under_it(true, 136., 400., 1360.), under_it(false, 136., 480., 2560.)), (136., EDGE));
        let (size, window) = ((400., 277.), (1360., 860.));
        assert_eq!(place(Corner::BottomRight, size, window, 0.), (936., 559.));
        assert_eq!(place(Corner::BottomRight, size, window, 88.), (936., 495.));
        assert_eq!(place(Corner::TopLeft, size, window, 88.), (rail() + EDGE, BAR + EDGE));
        assert_eq!(place(Corner::BottomRight, size, (300., 200.), 0.), (0., 0.));
    }

    #[test]
    fn its_size_is_kept_and_always_fits() {
        let window = (1707., 1067.);
        assert_eq!(picture_size(None, Class::L, window), (400., 225.));
        assert_eq!(picture_size(Some(640.), Class::L, window), (640., 360.));
        assert_eq!(picture_size(Some(10.), Class::L, window).0, LEAST);
        for window in [window, (900., 700.), (700., 560.), (2560., 1600.)] {
            let (wide, tall) = picture_size(Some(9000.), Class::L, window);
            assert!(wide + 2. * EDGE <= window.0 && tall + BAR + EDGE + 2. * UNDER + DOCK_ROOM <= window.1 + 1.);
        }
    }

    #[test]
    fn it_grows_away_from_its_corner() {
        assert_eq!(widened(400., Corner::BottomRight, (-1., 0.), (-60., 300.)), 460.);
        assert_eq!(widened(400., Corner::TopLeft, (1., 1.), (60., 5.)), 460.);
        assert_eq!(widened(400., Corner::TopLeft, (0., 1.), (500., 90.)), 560.);
        assert_eq!(widened(400., Corner::BottomRight, (-1., -1.), (60., 5.)), 340.);
    }

    #[test]
    fn a_throw_carries_it_to_the_next_corner() {
        let spot = Place { left: 1000., top: 700., wide: 400., tall: 277. };
        let window = (1707., 1067.);
        assert_eq!(landed_in(spot, (0., 0.), window), Corner::BottomRight);
        assert_eq!(landed_in(spot, (-3000., 0.), window), Corner::BottomLeft);
        assert_eq!(landed_in(spot, (-3000., -3000.), window), Corner::TopLeft);
    }

    #[test]
    fn every_end_has_its_own_answers() {
        let next = |counts, yes| End::Next { counts, yes };
        let plays = next(true, Some("Play now"));
        assert_eq!((plays.yes(), plays.no()), (Some("Play now"), "Cancel"));
        assert_eq!((next(false, None).yes(), next(false, None).no()), (None, "Dismiss"));
        assert_eq!((End::Asked.yes(), End::Asked.no()), (Some("Keep watching"), "Stop here"));
        assert_eq!((End::Over.yes(), End::Over.no()), (None, "Dismiss"));
    }

    #[test]
    fn only_the_same_window_has_a_way_between() {
        assert!(flies(None, Shape::Full) && !flies(None, Shape::Small));
        assert!(flies(Some(Shape::Full), Shape::Small) && flies(Some(Shape::Small), Shape::Full));
        assert!(!flies(Some(Shape::Full), Shape::Full) && !flies(Some(Shape::Own), Shape::Full));
    }

    #[test]
    fn a_glide_starts_and_ends_at_its_places() {
        assert!(eased(0.).abs() < 0.001 && (eased(1.) - 1.).abs() < 0.001);
        assert!(eased(0.3) > 0.7);
        assert_eq!(between((0., 10.), (100., 20.), 0.5), (50., 15.));
    }
}
