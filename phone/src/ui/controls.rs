use std::cell::Cell;
use std::rc::Rc;
use std::sync::LazyLock;
use std::time::{Duration, Instant};

use gpui::prelude::*;
use gpui::{
    AnyElement, Bounds, Context, Edges, FontWeight, Hitbox, HitboxBehavior, MouseButton, Pixels, Role, SharedString,
    Stateful, Task, TouchDragEvent, TouchPhase, Window, black, canvas, div, px, relative, svg, white,
};

use super::look::{accent, alarm, glass, page, shade, u, words};
use super::rules::{self, Beat, JUMP, Place, Seen, Shown, Wait, clock, part_at, part_of, worth_drawing};
use crate::film;

const BUTTON: f32 = 44.;
const ICON: f32 = 24.;
const ROUND: f32 = 56.;
const ROUND_ICON: f32 = 28.;
const PLAY: f32 = 64.;
const PLAY_ICON: f32 = 32.;
const SOLID_LOOK: f32 = 0.7;
const BELOW_PLAY: f32 = 116.;
const SIDE: f32 = 12.;
const TOP: f32 = 96.;
const BOTTOM: f32 = 140.;
const LINE: f32 = 4.;
const LINE_HELD: f32 = 6.;
const HANDLE: f32 = 14.;
const BUBBLE: f32 = 72.;
const AFTER_TOUCH: i64 = 1_000;
const HURRY: u64 = 100;
const PLAY_KEY: i32 = 0;
const BACK_KEY: i32 = 1;
const FORWARD_KEY: i32 = 2;

pub struct Controls {
    place: Place,
    shown: Shown,
    wait: Wait,
    seen: Seen,
    bar: Rc<Cell<Bounds<Pixels>>>,
    gpu: SharedString,
    solid: bool,
    drawn: Option<bool>,
    hurry: i64,
    beat: Task<()>,
}

fn now() -> i64 {
    static START: LazyLock<Instant> = LazyLock::new(Instant::now);
    START.elapsed().as_millis() as i64
}

fn round_button(
    id: &'static str,
    icon: &'static str,
    name: &'static str,
    size: f32,
    glyph: f32,
) -> Stateful<gpui::Div> {
    div()
        .id(id)
        .role(Role::Button)
        .aria_label(name)
        .relative()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(u(size))
        .rounded_full()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(svg().path(icon).flex_none().size(u(glyph)).text_color(white()))
}

fn over_picture(button: Stateful<gpui::Div>) -> Stateful<gpui::Div> {
    button.bg(page().opacity(0.7)).border_1().border_color(glass(0.15))
}

fn ten() -> impl IntoElement {
    div()
        .absolute()
        .inset_0()
        .flex()
        .items_center()
        .justify_center()
        .pt(u(1.))
        .text_size(u(10.))
        .font_weight(FontWeight::BOLD)
        .child("10")
}

fn notice(inside: impl IntoElement) -> impl IntoElement {
    div().absolute().inset_0().flex().items_center().justify_center().p(u(24.)).child(inside)
}

impl Controls {
    pub fn new(gpu: String, solid: bool, _: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut controls = Self {
            place: Place::default(),
            shown: Shown::new(now()),
            wait: Wait::default(),
            seen: Seen::default(),
            bar: Rc::default(),
            gpu: gpu.into(),
            solid,
            drawn: None,
            hurry: 0,
            beat: Task::ready(()),
        };
        controls.look(cx);
        controls
    }

    pub fn look(&mut self, cx: &mut Context<Self>) {
        self.glance(cx);
        self.beat = cx.spawn(async move |controls, cx| {
            while let Ok(wait) = controls.update(cx, |controls, cx| controls.glance(cx)) {
                cx.background_executor().timer(Duration::from_millis(wait)).await;
            }
        });
    }

    pub fn rest(&mut self) {
        self.beat = Task::ready(());
        self.drawn = None;
    }

    fn glance(&mut self, cx: &mut Context<Self>) -> u64 {
        let (now, state) = (now(), film::state());
        if state.open && !self.seen.open {
            self.place = Place::default();
            self.shown.show(now);
        }
        self.place.settle(state.at_ms, now);
        let waiting = state.waiting && state.trouble.is_none();
        let seen = Seen {
            open: state.open,
            playing: state.playing,
            slow: self.wait.slow(waiting, now),
            second: self.place.shown(state.at_ms, state.length_ms) / 1000,
            length: state.length_ms,
            late: state.late,
            dropped: state.dropped,
            title: state.title,
            trouble: state.trouble,
        };
        let was = self.shown.on();
        self.shown.pass(self.place.holding() || !state.playing || seen.trouble.is_some(), now);
        let on = self.shown.on() && seen.open;
        let new_layer = self.solid && self.drawn.is_none();
        if new_layer || was != self.shown.on() || worth_drawing(on, &self.seen, &seen) {
            cx.notify();
        }
        self.seen = seen;
        let sought = self.place.sought();
        let beat = Beat { shown: on, playing: state.playing, waiting, sought, at: state.at_ms };
        if on && now < self.hurry { HURRY } else { beat.wait() }
    }

    fn acted(&mut self, cx: &mut Context<Self>) {
        let now = now();
        self.hurry = now + AFTER_TOUCH;
        self.shown.show(now);
        self.look(cx);
        cx.notify();
    }

    fn tap(&mut self, cx: &mut Context<Self>) {
        self.shown.tap(now());
        self.look(cx);
        cx.notify();
    }

    fn play(&mut self, cx: &mut Context<Self>) {
        let state = film::state();
        if rules::over(state.playing, state.at_ms, state.length_ms) {
            film::seek(self.place.send(0, now()));
        }
        film::play(!state.playing);
        self.acted(cx);
    }

    fn jump(&mut self, by: i64, cx: &mut Context<Self>) {
        let state = film::state();
        film::seek(self.place.jump(by, state.at_ms, state.length_ms, now()));
        self.acted(cx);
    }

    pub fn press(&mut self, key: i32, cx: &mut Context<Self>) {
        if !self.seen.open || self.seen.trouble.is_some() {
            return;
        }
        match key {
            PLAY_KEY => self.play(cx),
            BACK_KEY => self.jump(-JUMP, cx),
            FORWARD_KEY => self.jump(JUMP, cx),
            _ => {}
        }
    }

    fn leave(&mut self, cx: &mut Context<Self>) {
        film::close();
        self.look(cx);
        crate::ask_frame();
    }

    fn drag(&mut self, phase: TouchPhase, x: Pixels, cx: &mut Context<Self>) {
        let bar = self.bar.get();
        let part = part_at(x.into(), bar.origin.x.into(), bar.size.width.into());
        match phase {
            TouchPhase::Started => {
                self.place.press(part);
                cx.notify();
            }
            TouchPhase::Moved => {
                if self.place.drag(part) {
                    cx.notify();
                }
            }
            TouchPhase::Ended => {
                self.place.drag(part);
                if let Some(to) = self.place.let_go(self.seen.length, now()) {
                    film::seek(to);
                }
                self.acted(cx);
            }
            TouchPhase::Cancelled => {
                self.give_up(cx);
            }
        }
    }

    pub fn give_up(&mut self, cx: &mut Context<Self>) -> bool {
        let held = self.place.give_up();
        if held {
            self.acted(cx);
        }
        held
    }

    fn top_bar(&self, title: SharedString, edge: &Edges<Pixels>, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let numbers = format!("{}, {} late, {} dropped", self.gpu, self.seen.late, self.seen.dropped);
        let back =
            round_button("back", "arrow-left", "Back", BUTTON, ICON).on_click(cx.listener(|controls, _, _, cx| {
                cx.stop_propagation();
                controls.leave(cx);
            }));
        div()
            .absolute()
            .top_0()
            .left_0()
            .right_0()
            .h(u(TOP) + edge.top.to_rems())
            .bg(shade(180., 0.7))
            .flex()
            .items_start()
            .pt(edge.top.to_rems() + u(8.))
            .pl(edge.left.to_rems() + u(SIDE))
            .pr(edge.right.to_rems() + u(SIDE + 8.))
            .gap(u(4.))
            .child(back)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .px(u(8.))
                    .text_size(u(18.))
                    .line_height(u(BUTTON))
                    .font_weight(FontWeight::SEMIBOLD)
                    .truncate()
                    .child(title),
            )
            .child(div().flex_none().text_size(u(12.)).line_height(u(BUTTON)).text_color(glass(0.75)).child(numbers))
    }

    fn middle(&self, over: bool, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let (icon, name) = match (over, self.seen.playing) {
            (true, _) => ("rotate-ccw", "Play again"),
            (_, true) => ("pause", "Pause"),
            _ => ("play", "Play"),
        };
        let jump = |id, icon, name, by| {
            over_picture(round_button(id, icon, name, ROUND, ROUND_ICON)).child(ten()).on_click(cx.listener(
                move |controls, _, _, cx| {
                    cx.stop_propagation();
                    controls.jump(by, cx);
                },
            ))
        };
        div()
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .gap(u(40.))
            .child(jump("back-ten", "rotate-ccw", "Back 10 seconds", -JUMP))
            .child(over_picture(round_button("play", icon, name, PLAY, PLAY_ICON)).on_click(cx.listener(
                |controls, _, _, cx| {
                    cx.stop_propagation();
                    controls.play(cx);
                },
            )))
            .child(jump("forward-ten", "rotate-cw", "Forward 10 seconds", JUMP))
    }

    fn touches(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let (spot, controls) = (self.bar.clone(), cx.entity().downgrade());
        canvas(
            move |bounds, window, _| {
                spot.set(bounds);
                window.insert_hitbox(bounds, HitboxBehavior::Normal)
            },
            move |_, hitbox: Hitbox, window, _| {
                window.on_mouse_event(move |event: &TouchDragEvent, phase, window, cx| {
                    if !phase.bubble() {
                        return;
                    }
                    let started = event.phase == TouchPhase::Started;
                    let ours = controls.read_with(cx, |controls, _| controls.place.holding()).unwrap_or(false);
                    if (started && !hitbox.is_hovered(window)) || (!started && !ours) {
                        return;
                    }
                    window.prevent_default();
                    cx.stop_propagation();
                    controls.update(cx, |controls, cx| controls.drag(event.phase, event.position.x, cx)).ok();
                });
            },
        )
        .absolute()
        .inset_0()
    }

    fn seek_bar(&self, at: i64, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let length = self.seen.length;
        let (held, part) = (self.place.holding(), part_of(at, length));
        let line = if held { LINE_HELD } else { LINE };
        let bubble = held.then(|| {
            div().absolute().bottom(u(36.)).left(relative(part)).child(
                div()
                    .w(u(BUBBLE))
                    .ml(u(-BUBBLE / 2.))
                    .flex()
                    .justify_center()
                    .child(div().px(u(10.)).py(u(4.)).rounded(u(8.)).bg(black().opacity(0.8)).child(clock(at))),
            )
        });
        div()
            .id("position")
            .role(Role::Slider)
            .aria_label("Position")
            .relative()
            .flex_1()
            .min_w(u(60.))
            .h(u(BUTTON))
            .flex()
            .items_center()
            .child(self.touches(cx))
            .child(
                div()
                    .relative()
                    .w_full()
                    .h(u(line))
                    .rounded_full()
                    .bg(glass(0.22))
                    .child(div().absolute().left_0().top_0().bottom_0().w(relative(part)).bg(accent()).rounded_full())
                    .child(
                        div()
                            .absolute()
                            .top(u((line - HANDLE) / 2.))
                            .left(relative(part))
                            .ml(u(-HANDLE / 2.))
                            .size(u(HANDLE))
                            .rounded_full()
                            .bg(white()),
                    ),
            )
            .children(bubble)
    }

    fn bottom_bar(&self, at: i64, edge: &Edges<Pixels>, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let time = |words: String| div().flex_none().min_w(u(48.)).child(words);
        div()
            .absolute()
            .bottom_0()
            .left_0()
            .right_0()
            .h(u(BOTTOM) + edge.bottom.to_rems())
            .bg(shade(0., 0.8))
            .flex()
            .flex_col()
            .justify_end()
            .pb(edge.bottom.to_rems() + u(12.))
            .pl(edge.left.to_rems() + u(SIDE + 8.))
            .pr(edge.right.to_rems() + u(SIDE + 8.))
            .child(
                div()
                    .id("bottom-row")
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(|_, _, cx| cx.stop_propagation())
                    .flex()
                    .items_center()
                    .gap(u(12.))
                    .text_size(u(14.))
                    .line_height(u(20.))
                    .font_weight(FontWeight::MEDIUM)
                    .child(time(clock(at)))
                    .child(self.seek_bar(at, cx))
                    .child(time(rules::left(at, self.seen.length)).flex().justify_end()),
            )
    }

    fn trouble(&self, words: &str) -> AnyElement {
        let card = div()
            .flex()
            .items_center()
            .gap(u(12.))
            .max_w(u(420.))
            .px(u(16.))
            .py(u(12.))
            .rounded(u(12.))
            .bg(page().opacity(0.92))
            .border_1()
            .border_color(glass(0.15))
            .child(svg().path("circle-alert").flex_none().size(u(ICON)).text_color(alarm()))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .min_w_0()
                    .text_size(u(14.))
                    .line_height(u(20.))
                    .child(div().font_weight(FontWeight::SEMIBOLD).child("This can't be played"))
                    .child(div().text_color(glass(0.8)).child(words.to_string())),
            );
        notice(card).into_any_element()
    }

    fn loading(&self, below: f32) -> impl IntoElement + use<> {
        let words = div()
            .mt(u(below))
            .px(u(14.))
            .py(u(8.))
            .rounded_full()
            .bg(page().opacity(0.7))
            .text_size(u(14.))
            .line_height(u(20.))
            .font_weight(FontWeight::MEDIUM)
            .child("Loading");
        notice(words)
    }
}

trait InRems {
    fn to_rems(self) -> gpui::Rems;
}

impl InRems for Pixels {
    fn to_rems(self) -> gpui::Rems {
        u(self.into())
    }
}

impl Render for Controls {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let edge = window.insets().effective();
        let state = film::state();
        let at = self.place.shown(state.at_ms, self.seen.length);
        let over = rules::over(state.playing, at, self.seen.length);
        let title = match self.seen.title.is_empty() {
            true => crate::title().into(),
            false => SharedString::from(self.seen.title.clone()),
        };
        let open = self.seen.open;
        let trouble = self.seen.trouble.clone();
        let shown = self.shown.on() && open;
        let loading = open && self.seen.slow && trouble.is_none();
        let drawn = shown || loading || trouble.is_some();
        if self.solid && self.drawn.replace(drawn) != Some(drawn) {
            crate::fade(if drawn { SOLID_LOOK } else { 0. });
        }
        div()
            .id("film")
            .relative()
            .size_full()
            .font(words(FontWeight::NORMAL))
            .text_color(white())
            .on_click(cx.listener(|controls, _, _, cx| controls.tap(cx)))
            .when(shown, |it| {
                it.child(self.top_bar(title, &edge, cx))
                    .child(self.bottom_bar(at, &edge, cx))
                    .when(trouble.is_none() && !self.place.holding(), |it| it.child(self.middle(over, cx)))
            })
            .when(loading, |it| it.child(self.loading(if shown { BELOW_PLAY } else { 0. })))
            .when_some(trouble, |it, words| it.child(self.trouble(&words)))
            .min_h(px(1.))
    }
}
