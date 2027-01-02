use std::rc::Rc;
use std::time::Instant;

use gpui::prelude::*;
use gpui::{
    AnyElement, App, Bounds, ClickEvent, Context, DispatchPhase, Entity, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, Pixels, Point, Role, SharedString, Size as Extent, WeakEntity, Window, anchored, deferred, div,
    point, px, size,
};
use gpui_kit::TestSupportExt as _;

use super::doing::{self, Failed};
use super::grid::{BETWEEN, FOLD, GAP};
use super::{Again, Asked, Episodes, kept};
use crate::actions::{self, Action, Show, Thing};
use crate::look::{self, Words, u};
use crate::nav;
use crate::parts::below;
use crate::parts::layers::{self, At};
use crate::parts::menu::Item;
use crate::parts::rows::{Asking, EpisodeLook, Get, Press, Stop, episode_row};
use crate::parts::{icon, ring_inside};
use crate::rules::choosing::{Choosing, Sweep};
use crate::rules::episodes::{Act, Choice, Mark, Row};
use crate::server::episodes::Episode;
use crate::state::places::Watch;
use crate::state::saved;

const SLACK: f32 = 8.;
const EDGE: f32 = 56.;
const HANDLE: f32 = 20.;
const FASTEST: f32 = 22.;

pub type Part = (Point<Pixels>, Extent<Pixels>, AnyElement);

#[derive(Clone)]
pub struct Pull {
    from: (f32, f32),
    to: (f32, f32),
    pointer: Point<Pixels>,
    moving: bool,
    creeping: bool,
    pub(super) sweep: Sweep,
}

#[derive(Clone, Copy, Default)]
pub struct Tracks {
    handle: bool,
    pointer: Point<Pixels>,
}

fn creep_speed(pointer: f32, top: f32, bottom: f32) -> f32 {
    let into = |depth: f32| (depth / EDGE).clamp(0., 1.) * FASTEST;
    if pointer < top + EDGE { into(top + EDGE - pointer) } else { -into(pointer - (bottom - EDGE)) }
}

impl Episodes {
    pub(super) fn sight(&self, window: &Window) -> (Pixels, Pixels) {
        let bounds = self.scroll.bounds();
        if self.lives && bounds.size.height > px(0.) {
            return (bounds.top(), bounds.bottom());
        }
        (px(0.), window.viewport_size().height)
    }

    fn window_y(&self, y: f32, window: &Window) -> Pixels {
        self.here.top() - self.scrolled + self.scroll.offset().y + px(y * self.scale(window))
    }

    fn list_y(&self, y: Pixels, window: &Window) -> f32 {
        f32::from(y - self.window_y(0., window)) / self.scale(window)
    }

    fn inner(&self, at: Point<Pixels>, window: &Window) -> (f32, f32) {
        (f32::from(at.x - self.here.left()) / self.scale(window), self.list_y(at.y, window))
    }

    fn stuck(&self, window: &Window) -> f32 {
        let under = self.sight(window).0 + px(self.stick * self.scale(window));
        self.list_y(under, window).clamp(0., (self.grid.height() - self.grid.top - self.grid.row).max(0.))
    }

    pub(super) fn is_below(&self, window: &Window) -> bool {
        self.window_y(super::TOOLS, window) > self.sight(window).1
    }

    pub(super) fn to_top_if_inside(&self, window: &Window) {
        let under = self.sight(window).0 + px(self.stick * self.scale(window));
        let above = under - self.window_y(0., window);
        if above > px(0.) {
            let now = self.scroll.offset();
            self.scroll.set_offset(point(now.x, now.y + above));
        }
    }

    pub(super) fn reach(&self, top: f32, bottom: f32, centre: bool, window: &mut Window, cx: &mut Context<Self>) {
        let scale = self.scale(window);
        let (over, under) = self.sight(window);
        let head = if top < self.grid.top { 0. } else { self.grid.top + GAP };
        let over = over + px((self.stick + head) * scale);
        let covered = match () {
            () if self.picks.on => self.bar_room(),
            () if self.beside => GAP,
            () => GAP + below(cx),
        };
        let under = under - px(covered * scale);
        let (top, bottom) = (self.window_y(top, window), self.window_y(bottom, window));
        let by = match () {
            () if centre => (top + bottom) / 2. - (over + under) / 2.,
            () if top < over => top - over,
            () if bottom > under => (bottom - under).min(top - over),
            () => return,
        };
        let to = self.scroll.offset().y - by;
        if by.abs() > (under - over) * 1.5 {
            self.scroll.set_offset(point(self.scroll.offset().x, to.min(px(0.))));
            self.redraw(cx);
        } else {
            self.glide.go(f32::from(to), self.host, window, cx);
        }
    }

    pub(super) fn bring(&self, top: f32, window: &mut Window, cx: &mut Context<Self>) {
        let under = self.sight(window).0 + px((self.stick + self.grid.top + GAP) * self.scale(window));
        let to = self.scroll.offset().y - (self.window_y(top, window) - under);
        self.scroll.set_offset(point(self.scroll.offset().x, to.min(px(0.))));
        self.redraw(cx);
    }

    pub(super) fn reach_row(&self, index: usize, centre: bool, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((_, y)) = self.grid.place(index) {
            self.reach(y, y + self.grid.row, centre, window, cx);
        }
    }

    fn in_sight(&self, window: &Window) -> Vec<(i64, f32)> {
        let from = self.stuck(window) + self.grid.top;
        let to = self.list_y(self.sight(window).1, window);
        let placed = |index: usize| Some((*self.told.numbers.get(index)?, self.grid.place(index)?.1));
        let rows = self.grid.seen(from, to).into_iter().filter_map(placed);
        rows.filter(|(_, y)| *y >= from - 1.).collect()
    }

    pub(super) fn hold(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        change: impl FnOnce(&mut Self, &mut Context<Self>),
    ) {
        let before = self.in_sight(window);
        change(self, cx);
        self.lay_out(window, cx);
        self.redraw(cx);
        let after = before.into_iter().find_map(|(number, y)| {
            let (_, now) = self.grid.place(self.index_of(number)?)?;
            Some(now - y)
        });
        let Some(moved) = after.filter(|moved| moved.abs() > 0.5) else { return };
        self.lifts = None;
        let now = self.scroll.offset();
        self.scroll.set_offset(point(now.x, (now.y - px(moved * self.scale(window))).min(px(0.))));
        if let Some(pull) = &mut self.pull {
            pull.from.1 += moved;
            pull.to.1 += moved;
        }
    }

    pub(super) fn row_of<T>(&self, number: i64, cx: &App, run: impl FnOnce(&Row, &Episode) -> T) -> Option<T> {
        self.read(cx, |seen| {
            let episode = seen.scene.listed.shown.iter().find(|own| own.number == number)?;
            Some(run(&seen.scene.row(episode), episode))
        })?
    }

    fn looks(&self, indexes: &[usize], window: &Window, cx: &App) -> Vec<EpisodeLook> {
        let looks = self.read(cx, |seen| {
            let episodes = indexes.iter().filter_map(|index| seen.found.rows.get(*index));
            let look = |episode: &&Episode| {
                let mut look =
                    EpisodeLook::of(&seen.scene.row(episode), episode.still.as_deref(), !self.told.tile, self.size);
                if let (Get::Loads(part, _), Some((_, percent))) =
                    (&mut look.get, seen.scene.stock.pulls.get(&episode.number))
                {
                    *part = *percent as f32 / 100.;
                }
                look
            };
            episodes.map(look).collect::<Vec<_>>()
        });
        let ringed = self.focus.is_focused(window) && window.last_input_was_keyboard();
        let mut looks = looks.unwrap_or_default();
        for look in &mut looks {
            let number = look.number;
            if let Some(state) = saved::state((self.show, number), cx) {
                look.on_device(&state);
            }
            look.width = self.grid.column();
            look.sought = self.told.sought == Some(number);
            look.next = look.out && self.told.next == Some(number);
            look.at = self.at == Some(number);
            look.stop = self.stop.filter(|_| look.at && ringed);
            look.ringed = look.at && ringed && look.stop.is_none();
            look.picked = self.picks.on.then(|| self.picks.picked.contains(&number));
            look.asks = self.asked.as_ref().filter(|asked| asked.mark.episode == number).and_then(asking);
            look.wrong = self.wrong.get(&number).map(|(words, _)| words.clone());
        }
        looks
    }

    pub(super) fn draw(
        &mut self,
        late: f32,
        bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<Part> {
        let scale = self.scale(window);
        let resized = self.beside && (bounds.size.width - px(self.grid.width * scale)).abs() > px(0.6);
        (self.here, self.scrolled) = (bounds, self.scroll.offset().y);
        if (self.beside && !self.placed && self.grid.count > 0) || resized {
            self.placed = !resized;
            let list = cx.entity();
            window.on_next_frame(move |window, cx| {
                list.update(cx, |list, cx| {
                    list.lay_out(window, cx);
                    list.to_next(window, cx);
                    cx.notify();
                });
            });
        }
        if self.wanted && self.grid.count > 0 {
            self.wanted = false;
            let list = cx.entity();
            window.on_next_frame(move |window, cx| list.update(cx, |list, cx| list.go_there(window, cx)));
        }
        let look = look::of(cx).clone();
        let mask = window.content_mask().bounds;
        let (lift, lit) = (self.lift(), self.lit());
        let (from, to) = (self.list_y(mask.top(), window) - lift, self.list_y(mask.bottom(), window) - lift);
        let height = (self.grid.height() + late + lift).max(self.grid.top + super::NOTHING);
        let whole = size(bounds.size.width, px(height * scale));
        let indexes = self.grid.sliding(late, from, to);
        let looks = self.looks(&indexes, window, cx);
        let column = self.grid.column();
        let list = cx.entity().downgrade();
        let rows: Vec<AnyElement> = indexes
            .iter()
            .zip(looks)
            .filter_map(|(index, look)| {
                let ((x, y, shown), number, list) = (self.grid.slid(*index, late)?, look.number, list.clone());
                let row = episode_row(("episode", number as u64), look, move |press, window, cx| {
                    list.update(cx, |list, cx| list.press(number, press, window, cx)).ok();
                });
                let place = div().absolute().left(u(x)).top(u(y + lift)).w(u(column)).opacity(shown * lit);
                Some(place.child(row).into_any_element())
            })
            .collect();
        let frame = self.pull.as_ref().filter(|pull| pull.moving).map(|pull| {
            let (left, right) = (pull.from.0.min(pull.to.0), pull.from.0.max(pull.to.0));
            let (top, bottom) = (pull.from.1.min(pull.to.1), pull.from.1.max(pull.to.1));
            div()
                .absolute()
                .left(u(left))
                .top(u(top))
                .w(u(right - left))
                .h(u(bottom - top))
                .rounded(u(4.))
                .border_1()
                .border_color(look.accent_text)
                .bg(look.tint)
        });
        let nothing = (self.grid.count == 0).then(|| {
            div()
                .absolute()
                .left_0()
                .right_0()
                .top(u(self.grid.top + lift))
                .opacity(lit)
                .h(u(88.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(u(12.))
                .bg(look.float)
                .body_words()
                .text_color(look.muted)
                .child(self.told.empty)
        });
        let all = div()
            .id("list")
            .role(Role::List)
            .aria_label("Episode list")
            .track_focus(&self.focus)
            .relative()
            .size_full()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|list, event: &MouseDownEvent, window, _| {
                    list.begin_pull(event.position, window);
                }),
            )
            .children((self.grid.folded > 0).then(|| self.fold_line(cx)))
            .children(nothing)
            .children(rows)
            .children(frame)
            .test_support();
        let mut parts: Vec<Part> = vec![(bounds.origin, whole, all.into_any_element())];
        if self.grid.top > 0. {
            let y = self.stuck(window);
            let tools = self.tools(y > 0.5, cx);
            let place = point(bounds.left(), bounds.top() + px(y * scale));
            parts.push((place, size(bounds.size.width, px(self.grid.top * scale)), tools));
        }
        let floats = [self.floating_bar(window, cx), self.label(window, cx)];
        parts.extend(floats.into_iter().flatten().map(|float| (bounds.origin, bounds.size, float)));
        parts
    }

    fn fold_line(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let look = look::of(cx).clone();
        let numbers = &self.told.numbers;
        let first = numbers.first().map_or(1, |number| self.shown_of(*number));
        let last = numbers.get(self.grid.folded - 1).map_or(first, |number| self.shown_of(*number));
        let (word, sign) = if self.open { ("Hide", "chevron-up") } else { ("Show", "chevron-down") };
        let ring = ring_inside(&look);
        let (text, muted) = (look.text, look.muted);
        div()
            .id("fold")
            .role(Role::Button)
            .aria_label(format!("Episodes {first} to {last}, watched. {word}"))
            .aria_expanded(self.open)
            .tab_index(0)
            .absolute()
            .left(u(-8.))
            .top(u(self.grid.top + self.lift()))
            .h(u(FOLD))
            .px(u(8.))
            .flex()
            .items_center()
            .gap(u(8.))
            .rounded(u(10.))
            .focus_visible(move |line| line.shadow(ring))
            .cursor_pointer()
            .label_words()
            .text_color(muted)
            .hover(move |line| line.text_color(text))
            .on_click(cx.listener(|list, event: &ClickEvent, window, cx| {
                list.turned = (!event.is_keyboard() && !cx.reduce_motion()).then(Instant::now);
                list.unfold(window, cx);
            }))
            .child(icon("circle-check").size(u(18.)).text_color(look.good))
            .child(format!("{word} watched episodes {first} to {last}"))
            .child(icon(sign).size(u(16.)).text_color(muted))
            .test_support()
    }

    fn label(&self, window: &Window, cx: &App) -> Option<AnyElement> {
        let number = self.in_sight(window).first().filter(|_| self.tracks.handle).map(|(number, _)| *number)?;
        let look = look::of(cx);
        let (_, bottom) = self.sight(window);
        let y = self.tracks.pointer.y.min(bottom - px(40.));
        let place = point(window.viewport_size().width - px(28. * self.scale(window)), y);
        let words = format!("Ep {}", self.shown_of(number));
        let label = div()
            .h(u(36.))
            .px(u(12.))
            .flex()
            .items_center()
            .rounded(u(10.))
            .bg(look.card)
            .shadow(look.floating())
            .label_words()
            .text_color(look.text)
            .child(words);
        let float = anchored().anchor(gpui::Anchor::TopRight).position(place).child(label);
        Some(deferred(float).with_priority(60).into_any_element())
    }

    fn begin_pull(&mut self, at: Point<Pixels>, window: &Window) {
        self.pulled = false;
        let from = self.inner(at, window);
        let bare = from.1 >= self.grid.top && self.grid.hit(from.0, from.1).is_none();
        if self.beside || self.sending.is_some() || (!self.picks.on && !bare) {
            return;
        }
        let sweep = self.picks.sweep(true);
        self.pull = Some(Pull { from, to: from, pointer: at, moving: false, creeping: false, sweep });
    }

    fn pull_to(&mut self, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let to = self.inner(at, window);
        let Some(pull) = &mut self.pull else { return };
        (pull.to, pull.pointer) = (to, at);
        pull.moving |= (to.0 - pull.from.0).hypot(to.1 - pull.from.1) > SLACK;
        if pull.moving {
            self.take_box(window, cx);
            self.creep(window, cx);
        }
    }

    fn take_box(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let boxed = |list: &Self| {
            let pull = list.pull.as_ref()?;
            let rows = list.grid.boxed(pull.from, pull.to).into_iter();
            let numbers: Vec<i64> = rows.filter_map(|index| list.told.numbers.get(index).copied()).collect();
            Some(pull.sweep.over(&numbers, &list.told.field))
        };
        let Some(mut picks) = boxed(self) else { return };
        if picks.on && !self.picks.on {
            self.start(None, window, cx);
            picks = boxed(self).unwrap_or(picks);
        }
        self.picks = picks;
        cx.notify();
    }

    fn creep(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (top, bottom) = self.sight(window);
        let top = top + px((self.stick + self.grid.top) * self.scale(window));
        let Some(pull) = self.pull.as_mut().filter(|pull| pull.moving && !pull.creeping) else { return };
        let speed = creep_speed(f32::from(pull.pointer.y), f32::from(top), f32::from(bottom));
        let now = self.scroll.offset();
        let to = (now.y + px(speed)).clamp(-self.scroll.max_offset().y, px(0.));
        if to == now.y {
            return;
        }
        pull.creeping = true;
        let pointer = pull.pointer;
        self.scroll.set_offset(point(now.x, to));
        self.redraw(cx);
        let list = cx.entity();
        window.on_next_frame(move |window, cx| {
            list.update(cx, |list, cx| {
                if let Some(pull) = &mut list.pull {
                    pull.creeping = false;
                    list.pull_to(pointer_now(list, pointer), window, cx);
                }
            });
        });
    }

    fn end_pull(&mut self, cx: &mut Context<Self>) {
        if self.pull.take().is_some_and(|pull| pull.moving) {
            self.pulled = true;
            cx.notify();
        }
    }

    pub(super) fn listen(list: &Entity<Self>, window: &mut Window, _: &mut App) {
        let (moved, ended, pressed) = (list.downgrade(), list.downgrade(), list.downgrade());
        window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
            if phase != DispatchPhase::Capture || event.pressed_button != Some(MouseButton::Left) {
                return;
            }
            moved
                .update(cx, |list, cx| {
                    if list.pull.is_some() {
                        list.pull_to(event.position, window, cx);
                    }
                    if list.tracks.handle {
                        list.tracks.pointer = event.position;
                        cx.notify();
                    }
                })
                .ok();
        });
        window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
            if phase == DispatchPhase::Capture && event.button == MouseButton::Left {
                ended
                    .update(cx, |list, cx| {
                        list.end_pull(cx);
                        if std::mem::take(&mut list.tracks.handle) {
                            cx.notify();
                        }
                    })
                    .ok();
            }
        });
        window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
            if phase != DispatchPhase::Capture || event.button != MouseButton::Left {
                return;
            }
            pressed
                .update(cx, |list, _| {
                    let bounds = list.scroll.bounds();
                    let near = bounds.right() - px(HANDLE * list.scale(window));
                    let on = list.lives && bounds.contains(&event.position) && event.position.x > near;
                    list.tracks = Tracks { handle: on, pointer: event.position };
                })
                .ok();
        });
    }

    pub(super) fn start(&mut self, first: Option<i64>, window: &mut Window, cx: &mut Context<Self>) {
        if self.beside {
            return;
        }
        self.hold(window, cx, |list, _| {
            (list.asked, list.asked_all) = (None, None);
            (list.problem, list.bar_ask, list.stop) = (None, None, None);
            list.picks = Choosing::default();
            list.picks.start(first);
        });
        self.focus.focus(window, cx);
    }

    pub(super) fn done(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.hold(window, cx, |list, _| {
            (list.sending, list.problem, list.bar_ask) = (None, None, None);
            list.picks.stop();
        });
        self.focus.focus(window, cx);
    }

    pub(super) fn start_playing(&mut self, number: i64, window: &mut Window, cx: &mut Context<Self>) {
        match self.play.clone() {
            Some(play) => play(number, window, cx),
            None => nav::play(Watch::new(self.show, number), window, cx),
        }
    }

    pub(super) fn is_out(&self, number: i64) -> bool {
        self.told.field.listed.contains(&number)
    }

    pub(super) fn tap(&mut self, number: i64, shift: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.sending.is_some() || !self.is_out(number) {
            return;
        }
        if self.picks.on {
            self.picks.tap(number, shift, &self.told.field);
        } else {
            let from = self.at.filter(|at| shift && self.is_out(*at));
            self.start(Some(from.unwrap_or(number)), window, cx);
            if from.is_some_and(|from| from != number) {
                self.picks.tap(number, true, &self.told.field);
            }
        }
        (self.at, self.bar_ask) = (Some(number), None);
        cx.notify();
    }

    fn press(&mut self, number: i64, press: Press, window: &mut Window, cx: &mut Context<Self>) {
        match press {
            Press::Row(held) => {
                if std::mem::take(&mut self.pulled) {
                    return;
                }
                let picks = self.picks.on || held.shift || held.secondary(cx);
                if picks && !self.beside {
                    self.tap(number, held.shift, window, cx);
                } else {
                    self.at = Some(number);
                    self.start_playing(number, window, cx);
                }
            }
            Press::Unveil if std::mem::take(&mut self.pulled) => return,
            Press::Unveil => self.unveil(number, cx),
            Press::Tick => self.tick(number, window, cx),
            Press::Download => self.get(number, cx),
            Press::More(at) => self.menu(number, at, window, cx),
            Press::Yes => self.yes(window, cx),
            Press::No => {
                self.asked = None;
                self.focus.focus(window, cx);
            }
            Press::Again => match self.wrong.remove(&number) {
                Some((_, Again::Mark(watched))) => self.send_mark(number, watched, cx),
                Some((_, Again::Download)) => self.get(number, cx),
                Some((_, Again::LineUp)) => self.line_up(number, cx),
                None => {}
            },
            Press::Dismiss => {
                self.wrong.remove(&number);
            }
        }
        cx.notify();
    }

    pub(super) fn unveil(&mut self, number: i64, cx: &mut Context<Self>) {
        (self.at, self.stop) = (Some(number), None);
        kept::reveal(self.show, number, true, cx);
    }

    pub(super) fn failed(&self, number: i64, again: Again, cx: &Context<Self>) -> Failed {
        let list = cx.entity().downgrade();
        Rc::new(move |words, cx| {
            list.update(cx, |list, cx| {
                list.wrong.insert(number, (SharedString::from(words), again));
                cx.notify();
            })
            .ok();
        })
    }

    pub(super) fn tick(&mut self, number: i64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(mark) = self.row_of(number, cx, |row, _| row.mark.clone()) else { return };
        if mark.watched && !self.is_out(number) {
            return;
        }
        self.wrong.remove(&number);
        self.at = Some(number);
        match &mark.ask {
            Some(ask) => {
                let yes_first = ask.note.is_empty();
                self.asked = Some(Asked { mark, yes_first });
                self.focus.focus(window, cx);
            }
            None => self.send_mark(number, mark.watched, cx),
        }
        cx.notify();
    }

    pub(super) fn yes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(Asked { mark, .. }) = self.asked.take() {
            self.focus.focus(window, cx);
            self.send_mark(mark.episode, mark.watched, cx);
        }
    }

    fn send_mark(&mut self, number: i64, watched: bool, cx: &mut Context<Self>) {
        let failed = self.failed(number, Again::Mark(watched), cx);
        let failed: Failed = Rc::new(move |words, cx| failed(format!("Couldn't mark: {words}"), cx));
        doing::mark(self.show, number, watched, failed, cx);
    }

    pub(super) fn get(&mut self, number: i64, cx: &mut Context<Self>) {
        let offered = self.row_of(number, cx, |row, _| row.download.as_ref().is_some_and(|pull| !pull.queued));
        if offered != Some(true) {
            return;
        }
        self.wrong.remove(&number);
        let failed = self.failed(number, Again::Download, cx);
        let failed: Failed = Rc::new(move |words, cx| failed(format!("Couldn't queue: {words}"), cx));
        doing::download(self.show, vec![number], Rc::new(|_| {}), failed, cx);
    }

    pub(super) fn line_up(&mut self, number: i64, cx: &mut Context<Self>) {
        let failed = self.failed(number, Again::LineUp, cx);
        let failed: Failed = Rc::new(move |words, cx| failed(format!("Couldn't add it to Up next: {words}"), cx));
        doing::line_up(self.show, vec![number], Rc::new(|_| {}), failed, cx);
    }

    pub(super) fn menu(&mut self, number: i64, at: At, window: &mut Window, cx: &mut Context<Self>) {
        self.at = Some(number);
        let Some(choices) = self.row_of(number, cx, |row, _| row.choices.clone()) else { return };
        let list = cx.entity().downgrade();
        let mine = |action: Action| {
            let fits = |act: &Act| match action {
                Action::Play => *act == Act::Play,
                Action::Watched => *act == Act::Mark,
                Action::Select => *act == Act::Select,
                Action::UpNext => matches!(act, Act::LineUp(_)),
                Action::Download => *act == Act::Download,
                Action::Secret => matches!(act, Act::Reveal(_)),
                Action::Discuss => matches!(act, Act::Discuss(_)),
                _ => false,
            };
            let choice = choices.iter().find(|choice| fits(&choice.act))?;
            Some(Self::item(&list, self.beside, number, choice.clone()))
        };
        match self.thing(number, cx) {
            Some(thing) => actions::menu_with(&thing, at, !self.beside, mine, window, cx),
            None => {
                let items = choices.iter().map(|choice| Self::item(&list, self.beside, number, choice.clone()));
                layers::menu("Episode", items.collect(), at, window, cx);
            }
        }
    }

    pub(super) fn thing(&self, number: i64, cx: &App) -> Option<Thing> {
        let page = self.page.data(cx)?;
        let show = Show::from(&*page).spot("page");
        self.row_of(number, cx, |row, episode| actions::Episode::listed(&show, episode, row).into())
    }

    fn item(list: &WeakEntity<Self>, beside: bool, number: i64, choice: Choice) -> Item {
        let Choice { act, label, note, enabled, .. } = choice;
        let (sign, keys) = match &act {
            Act::Play => ("play", "Enter"),
            Act::Mark => ("circle-check", "W"),
            Act::Select => ("list-checks", "Space"),
            Act::LineUp(_) => ("list-plus", "U"),
            Act::Download => ("download", "Shift+D"),
            Act::Reveal(true) => ("eye", ""),
            Act::Reveal(false) => ("eye-off", ""),
            Act::Discuss(_) => ("message-circle", ""),
        };
        let list = list.clone();
        Item::run(label, move |window, cx| {
            list.update(cx, |list, cx| list.act(number, &act, window, cx)).ok();
        })
        .icon(sign)
        .keys(if beside { "" } else { keys })
        .note(note)
        .off((!enabled).then(SharedString::default))
    }

    fn act(&mut self, number: i64, act: &Act, window: &mut Window, cx: &mut Context<Self>) {
        match act {
            Act::Play => self.start_playing(number, window, cx),
            Act::Mark => self.tick(number, window, cx),
            Act::Select => self.start(Some(number), window, cx),
            Act::LineUp(true) => self.line_up(number, cx),
            Act::LineUp(false) => doing::take_out(self.show, number, cx),
            Act::Download => self.get(number, cx),
            Act::Reveal(on) => kept::reveal(self.show, number, *on, cx),
            Act::Discuss(link) if link.starts_with("https://") => cx.open_url(link),
            Act::Discuss(_) => {}
        }
        cx.notify();
    }

    pub(super) fn row_bounds(&self, number: i64, window: &Window) -> Option<Bounds<Pixels>> {
        let (x, y) = self.grid.place(self.index_of(number)?)?;
        let scale = self.scale(window);
        let origin = point(self.here.left() + px(x * scale), self.window_y(y, window));
        Some(Bounds { origin, size: size(px(self.grid.column() * scale), px(self.grid.row * scale)) })
    }

    pub(super) fn stops_of(&self, number: i64, cx: &App) -> Vec<Stop> {
        let look = |row: &Row, _: &Episode| {
            let mut look = EpisodeLook::of(row, None, !self.told.tile, self.size);
            look.width = self.grid.column();
            look.stops()
        };
        self.row_of(number, cx, look).unwrap_or_default()
    }
}

fn pointer_now(list: &Episodes, before: Point<Pixels>) -> Point<Pixels> {
    list.pull.as_ref().map_or(before, |pull| pull.pointer)
}

fn asking(asked: &Asked) -> Option<Asking> {
    let Mark { ask, .. } = &asked.mark;
    let ask = ask.as_ref()?;
    Some(Asking {
        question: ask.question.clone().into(),
        note: ask.note.clone().into(),
        yes: ask.yes.clone().into(),
        yes_first: asked.yes_first,
        busy: false,
    })
}

const _: () = assert!(BETWEEN > SLACK);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_box_scrolls_the_list_only_near_its_ends() {
        assert_eq!(creep_speed(400., 100., 800.), 0.);
        assert!(creep_speed(110., 100., 800.) > 0.);
        assert!(creep_speed(790., 100., 800.) < 0.);
        assert_eq!(creep_speed(-500., 100., 800.), FASTEST);
        assert_eq!(creep_speed(5000., 100., 800.), -FASTEST);
    }
}
