use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::prelude::*;
use gpui::{
    App, Bounds, Context, DispatchPhase, Div, Entity, FocusHandle, HitboxBehavior, KeyDownEvent, Pixels, Point, Role,
    ScrollDelta, ScrollEvent, ScrollSource, SharedString, Task, TouchPhase, Window, canvas, div, px,
};
use gpui_kit::TestSupportExt as _;

use super::{kept, room};
use crate::actions::{self, Focus, Show};
use crate::look::{self, Class, Words, u};
use crate::nav::{self, Spot};
use crate::pages::show::bits::Letters;
use crate::parts::button::{Button, button, icon_button};
use crate::parts::layers::At;
use crate::parts::stage::{Art, Room, Scene, buttons_box, chip, words_box};
use crate::parts::{Space, TARGET, layers, on_phone, ring};
use crate::rules::home::{SLIDE_TIME, Slide as Told};
use crate::rules::library::{is_film, play_label, status_label};
use crate::state::places::{Place, Watch};

const TICK: Duration = Duration::from_secs(1);
const OUT: f32 = 0.16;
const IN: f32 = 0.24;
const LONG: usize = 40;
const RESTS: f32 = 0.28;
const FAR: f32 = 96.;
const LETTER: f32 = 7.7;
const BUTTONS_BESIDE: f32 = 236.;
const FLICKED: f32 = 30.;
const FLICK: Duration = Duration::from_millis(300);

#[derive(Clone, Debug, PartialEq)]
pub struct Slide {
    pub show: i64,
    pub own: Show,
    pub title: SharedString,
    pub badge: SharedString,
    pub facts: SharedString,
    pub score: Option<SharedString>,
    pub synopsis: SharedString,
    pub play: Option<(i64, SharedString)>,
    pub art: Option<Art>,
}

impl Slide {
    pub fn of(told: &Told, started: bool, now: i64) -> Self {
        let card = told.card;
        let film = is_film(card.format.as_deref(), card.episodes);
        Self {
            show: card.id,
            own: Show::from(card).spot("stage"),
            title: card.title.clone().into(),
            badge: told.badge().into(),
            facts: told.facts().into(),
            score: told.score().map(SharedString::from),
            synopsis: told.synopsis().into(),
            play: told.next_episode(now).map(|next| (next, play_label(next, started, film).into())),
            art: Art::of_card(card),
        }
    }
}

fn next_to(at: usize, on: bool, count: usize) -> usize {
    let count = count.max(1);
    (at + if on { 1 } else { count - 1 }) % count
}

fn after_tick(left: Duration, blocked: bool) -> (Duration, bool) {
    let left = if blocked { SLIDE_TIME } else { left.saturating_sub(TICK) };
    if left.is_zero() { (SLIDE_TIME, true) } else { (left, false) }
}

struct Swipe {
    from: f32,
    moved: f32,
    since: Instant,
}

#[derive(Default)]
struct Hand {
    wide: f32,
    caught: bool,
    swipe: Option<Swipe>,
    rests: Option<(f32, Instant)>,
}

impl Hand {
    fn offset(&self) -> f32 {
        if let Some(swipe) = &self.swipe {
            return (swipe.from + swipe.moved).clamp(-self.wide, self.wide);
        }
        let Some((from, since)) = self.rests else { return 0. };
        let left = (1. - since.elapsed().as_secs_f32() / RESTS).max(0.);
        from * left * left * left
    }

    fn begin(&mut self, moved: f32) {
        self.swipe = Some(Swipe { from: self.offset(), moved, since: Instant::now() });
        (self.caught, self.rests) = (false, None);
    }

    fn let_go(&mut self) {
        (self.caught, self.swipe, self.rests) = (false, None, None);
    }
}

fn turns(moved: f32, took: Duration, wide: f32) -> Option<bool> {
    let far = moved.abs() > FAR.min(wide / 5.);
    let flicked = took < FLICK && moved.abs() > FLICKED;
    (far || flicked).then_some(moved < 0.)
}

pub struct Slides {
    list: Vec<Slide>,
    at: usize,
    before: Option<Slide>,
    since: Instant,
    scene: Entity<Scene>,
    beside: Entity<Scene>,
    beside_at: Option<usize>,
    hand: Hand,
    spot: Spot,
    whole: FocusHandle,
    main: FocusHandle,
    list_button: Rc<Cell<Bounds<Pixels>>>,
    left: Duration,
    over: bool,
    away: bool,
    still: bool,
    waiting: bool,
    ready_for: Option<(i64, Room)>,
    _turning: Task<()>,
}

impl Slides {
    pub fn new(spot: Spot, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let turning = cx.spawn_in(window, async move |slides, cx| {
            loop {
                cx.background_executor().timer(TICK).await;
                if slides.update_in(cx, |slides, window, cx| slides.tick(window, cx)).is_err() {
                    return;
                }
            }
        });
        Self {
            list: Vec::new(),
            at: 0,
            before: None,
            since: Instant::now(),
            scene: cx.new(|_| Scene::new()),
            beside: cx.new(|_| Scene::new()),
            beside_at: None,
            hand: Hand::default(),
            spot,
            whole: cx.focus_handle(),
            main: cx.focus_handle(),
            list_button: Rc::default(),
            left: SLIDE_TIME,
            over: false,
            away: false,
            still: kept::still(cx),
            waiting: true,
            ready_for: None,
            _turning: turning,
        }
    }

    pub fn whole(&self) -> &FocusHandle {
        &self.whole
    }

    pub fn main(&self) -> &FocusHandle {
        &self.main
    }

    pub fn there(&self) -> bool {
        self.waiting || !self.list.is_empty()
    }

    pub fn fill(&mut self, list: Vec<Slide>, waiting: bool, cx: &mut Context<Self>) {
        if self.list == list && self.waiting == waiting {
            return;
        }
        let shown = self.list.get(self.at).map(|slide| slide.show);
        self.at = list.iter().position(|slide| Some(slide.show) == shown).unwrap_or(0);
        (self.list, self.waiting) = (list, waiting);
        self.beside_at = None;
        self.hand.let_go();
        cx.notify();
    }

    pub fn scrolled_away(&mut self, away: bool) {
        self.away = away;
    }

    fn blocked(&self, window: &Window, cx: &App) -> bool {
        let yoru = nav::yoru(cx);
        let yoru = yoru.read(cx);
        self.still
            || self.hand.swipe.is_some()
            || self.over
            || self.away
            || self.list.len() < 2
            || cx.reduce_motion()
            || !window.is_window_active()
            || (window.last_input_was_keyboard() && self.whole.contains_focused(window, cx))
            || layers::any(window, cx)
            || yoru.desk.video().is_some()
            || yoru.tabs(self.spot.window).entry().id != self.spot.entry
    }

    fn tick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let yoru = nav::yoru(cx).read(cx);
        if yoru.desk.video().is_some() || yoru.tabs(self.spot.window).entry().id != self.spot.entry {
            self.over = false;
        }
        let (left, turns) = after_tick(self.left, self.blocked(window, cx));
        self.left = left;
        if turns {
            self.go(self.at + 1, cx);
        }
    }

    fn go(&mut self, to: usize, cx: &mut Context<Self>) {
        let to = if to >= self.list.len() { 0 } else { to };
        if to == self.at {
            return;
        }
        self.hand.let_go();
        self.before = self.list.get(self.at).cloned();
        self.at = to;
        self.since = Instant::now();
        self.left = SLIDE_TIME;
        cx.notify();
    }

    fn back(&mut self, cx: &mut Context<Self>) {
        self.go(next_to(self.at, false, self.list.len()), cx);
    }

    fn swiped(&mut self, event: &ScrollEvent, by: Point<Pixels>, wide: f32, cx: &mut Context<Self>) {
        let (x, y) = (f32::from(by.x), f32::from(by.y));
        let sideways = x != 0. && y == 0.;
        self.hand.wide = wide;
        if sideways || self.hand.swipe.is_some() {
            cx.stop_propagation();
        }
        match event.touch_phase {
            TouchPhase::Started if sideways && self.list.len() > 1 => self.hand.begin(x),
            TouchPhase::Started => self.hand.caught = x == 0. && y == 0.,
            TouchPhase::Moved => match &mut self.hand.swipe {
                Some(swipe) => swipe.moved += x,
                None if self.hand.caught && sideways && self.list.len() > 1 => self.hand.begin(x),
                None => {
                    self.hand.caught &= y == 0.;
                    return;
                }
            },
            TouchPhase::Ended => self.released(x, cx),
            TouchPhase::Cancelled => self.rest(None, cx),
        }
        cx.notify();
    }

    fn released(&mut self, by: f32, cx: &mut Context<Self>) {
        let wide = self.hand.wide;
        let turns = self.hand.swipe.as_mut().and_then(|swipe| {
            swipe.moved += by;
            turns(swipe.moved, swipe.since.elapsed(), wide)
        });
        self.rest(turns, cx);
    }

    fn rest(&mut self, turns: Option<bool>, cx: &mut Context<Self>) {
        self.hand.caught = false;
        if self.hand.swipe.is_none() {
            return;
        }
        let mut from = self.hand.offset();
        if let Some(on) = turns {
            let to = next_to(self.at, on, self.list.len());
            self.stand_beside(to, cx);
            std::mem::swap(&mut self.scene, &mut self.beside);
            self.beside_at = Some(self.at);
            self.at = to;
            self.before = None;
            self.left = SLIDE_TIME;
            from += if on { self.hand.wide } else { -self.hand.wide };
        }
        self.hand.let_go();
        self.hand.rests = (!cx.reduce_motion()).then(|| (from, Instant::now()));
    }

    fn stand_beside(&mut self, at: usize, cx: &mut Context<Self>) {
        if self.beside_at != Some(at) {
            self.beside = cx.new(|_| Scene::new());
            self.beside_at = Some(at);
        }
    }

    fn touches(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let view = cx.weak_entity();
        canvas(
            |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
            move |bounds, hitbox, window, _| {
                window.on_mouse_event(move |event: &ScrollEvent, phase, window, cx| {
                    let ScrollDelta::Pixels(by) = event.delta else { return };
                    if phase != DispatchPhase::Bubble || event.source != ScrollSource::Touch {
                        return;
                    }
                    let over = hitbox.should_handle_scroll(window);
                    view.update(cx, |slides, cx| {
                        if over || slides.hand.swipe.is_some() {
                            slides.swiped(event, by, f32::from(bounds.size.width), cx);
                        }
                    })
                    .ok();
                });
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full()
    }

    fn keep_still(&mut self, cx: &mut Context<Self>) {
        self.still = !self.still;
        self.left = SLIDE_TIME;
        kept::keep_still(self.still, cx);
        cx.notify();
    }

    fn words_shown(&mut self, window: &mut Window, cx: &App) -> (bool, f32) {
        if self.before.is_none() || cx.reduce_motion() {
            self.before = None;
            return (false, 1.);
        }
        let passed = self.since.elapsed().as_secs_f32();
        if passed >= OUT + IN {
            self.before = None;
            return (false, 1.);
        }
        window.request_animation_frame();
        if passed < OUT { (true, 1. - passed / OUT) } else { (false, (passed - OUT) / IN) }
    }

    fn get_ready(&mut self, room: Room, window: &Window, cx: &mut App) {
        let now = self.list.get(self.at).map(|slide| (slide.show, room));
        if now.is_none() || self.ready_for == now {
            return;
        }
        self.ready_for = now;
        let count = self.list.len();
        for step in [1, 2, count.saturating_sub(1)] {
            if let Some(art) = self.list.get((self.at + step) % count).and_then(|slide| slide.art.as_ref()) {
                art.ahead(room::faded(room, Some(art.kind)), window, cx);
            }
        }
    }

    fn words(&self, slide: &Slide, space: Space, room: Room, window: &Window, cx: &App) -> Div {
        let look = look::of(cx);
        let small = space.class <= Class::M;
        let wraps = |size: f32| Letters::title(size).lines(&slide.title, room.words, window) > 1;
        let long = slide.title.chars().count() > LONG || (small && wraps(32.));
        let most = room::title_lines(space);
        let close = small && most > 1 && long && wraps(28.);
        let letters = Letters::title(look::stage_size(space.class, long).0);
        let cut = letters.lines(&slide.title, room.words, window) > most;
        let title_width = match cut {
            true => room.words,
            false => letters.balanced(&slide.title, room.words, window),
        };
        let facts = div().min_w_0().truncate().body_words().text_color(look.body);
        let lines = match space.class {
            _ if space.height < 640. => 0,
            Class::S | Class::M => 0,
            Class::L => 2,
            Class::XL => 3,
        };
        let wide = if space.class == Class::XL { 560. } else { 480. };
        words_box(space, room).child(
            div()
                .pb(u(if close { 12. } else { 16. }))
                .flex()
                .flex_col()
                .items_start()
                .gap(u(if space.class == Class::XL { 12. } else { 8. }))
                .child(chip(slide.badge.clone(), look.accent_text, cx))
                .child(
                    div()
                        .id("slide-title")
                        .role(Role::Heading)
                        .aria_label(slide.title.clone())
                        .w(u(title_width))
                        .max_w_full()
                        .stage_words(space.class, long)
                        .text_color(look.text)
                        .when(cut, |it| it.line_clamp(most).text_ellipsis())
                        .child(slide.title.clone()),
                )
                .child(
                    div()
                        .max_w_full()
                        .flex()
                        .items_center()
                        .gap(u(8.))
                        .children(slide.score.clone().map(|score| chip(score, look.wait, cx)))
                        .child(facts.child(slide.facts.clone())),
                )
                .when(lines > 0 && !slide.synopsis.is_empty(), |it| {
                    let words = div().max_w(u(wide)).body_words().text_color(look.body);
                    it.child(words.line_clamp(lines).text_ellipsis().child(slide.synopsis.clone()))
                }),
        )
    }

    fn buttons(&self, slide: &Slide, here: bool, space: Space, room: Room, cx: &App) -> Div {
        let show = slide.show;
        let focused = |it: Button| if here { it.focus(&self.main) } else { it };
        let details = |main: bool| {
            let it = button("details", "Details").tall().on_click(move |event, window, cx| {
                nav::open_as(Place::Show(show), nav::how(event, cx), window, cx);
            });
            if main { focused(it.main().icon("info")) } else { it }
        };
        let row = buttons_box(space, room);
        let row = match slide.play.clone() {
            None => row.child(details(true)),
            Some((episode, words)) => row
                .child(focused(button("play-slide", words).main().tall().icon("play")).on_click(
                    move |_, window, cx| {
                        nav::play(Watch::new(show, episode), window, cx);
                    },
                ))
                .child(details(false)),
        };
        let play = slide.play.as_ref().map_or(0, |(_, words)| words.chars().count());
        row.child(self.list_status(slide, here, space.page - BUTTONS_BESIDE - LETTER * play as f32, cx))
    }

    fn neighbour(
        &mut self,
        offset: f32,
        space: Space,
        room: Room,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        if offset == 0. || self.list.len() < 2 {
            return None;
        }
        let on = offset < 0.;
        let at = next_to(self.at, on, self.list.len());
        let slide = self.list.get(at).cloned()?;
        self.stand_beside(at, cx);
        let behind = room::faded(room, slide.art.as_ref().map(|art| art.kind));
        self.beside.update(cx, |scene, cx| scene.show(slide.art.clone(), behind, cx));
        let left = offset + if on { self.hand.wide } else { -self.hand.wide };
        Some(
            div()
                .id("slide-beside")
                .absolute()
                .top_0()
                .left(px(left))
                .size_full()
                .child(self.beside.clone())
                .child(self.words(&slide, space, room, window, cx))
                .child(self.buttons(&slide, false, space, room, cx)),
        )
    }

    fn list_status(&self, slide: &Slide, here: bool, left: f32, cx: &App) -> impl IntoElement + use<> {
        let own = slide.own.clone();
        let status = own.now(cx).status;
        let words = if status.is_some() { status_label(status) } else { "Add to list" };
        let name = match status {
            Some(_) => format!("Listed as {words}: {}", own.title),
            None => format!("Add to list: {}", own.title),
        };
        let place = if here { self.list_button.clone() } else { Rc::default() };
        let measured = place.clone();
        let sign = if status.is_some() { "bookmark-fill" } else { "bookmark" };
        let click = move |_: &gpui::ClickEvent, window: &mut Window, cx: &mut App| {
            actions::list_panel(&own, At::Under(place.get()), Focus::Status, window, cx);
        };
        div()
            .relative()
            .child(canvas(move |bounds, _, _| measured.set(bounds), |_, _, _, _| {}).absolute().inset_0())
            .child(
                match LETTER * words.chars().count() as f32 <= left {
                    true => button("list-status", words).icon(sign).name(name),
                    false => icon_button("list-status", sign, name).usual(),
                }
                .tall()
                .on_click(click),
            )
    }

    fn dots(&self, space: Space, cx: &mut Context<Self>) -> Div {
        let look = look::of(cx).clone();
        let count = self.list.len();
        if space.class <= Class::M {
            let words = SharedString::from(format!("{} of {count}", self.at + 1));
            return div().px(u(8.)).label_words().text_color(look.body).child(words);
        }
        let ring = ring(&look);
        let dots: Vec<_> = self
            .list
            .iter()
            .enumerate()
            .map(|(at, slide)| {
                let here = at == self.at;
                let fill = if here { look.accent } else { look.muted };
                div()
                    .id(("slide", at))
                    .role(Role::Tab)
                    .aria_label(slide.title.clone())
                    .aria_selected(here)
                    .size(u(TARGET))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .on_click(cx.listener(move |slides, _, _, cx| slides.go(at, cx)))
                    .child(div().h(u(8.)).w(u(if here { 24. } else { 8. })).rounded_full().bg(fill))
                    .test_support()
            })
            .collect();
        div().child(
            div()
                .id("slides")
                .role(Role::TabList)
                .aria_label("Trending shows")
                .tab_index(0)
                .flex()
                .rounded_full()
                .focus_visible(move |it| it.shadow(ring))
                .on_key_down(cx.listener(|slides, event: &KeyDownEvent, _, cx| {
                    if event.keystroke.modifiers.modified() {
                        return;
                    }
                    match event.keystroke.key.as_str() {
                        "left" => slides.back(cx),
                        "right" => slides.go(slides.at + 1, cx),
                        "home" => slides.go(0, cx),
                        "end" => slides.go(slides.list.len().saturating_sub(1), cx),
                        _ => return,
                    }
                    cx.stop_propagation();
                }))
                .children(dots)
                .test_support(),
        )
    }

    fn controls(&self, space: Space, room: Room, cx: &mut Context<Self>) -> Div {
        let look = look::of(cx);
        let page = look.page.opacity(if look.plain { 1. } else { 0.7 });
        let small = |it: Button| it.plain();
        let turn = (!cx.reduce_motion()).then(|| {
            let turn = if self.still {
                icon_button("still", "play", "Play slideshow")
            } else {
                icon_button("still", "pause", "Pause slideshow")
            };
            small(turn).on_click(cx.listener(|slides, _, _, cx| slides.keep_still(cx)))
        });
        div()
            .absolute()
            .map(|it| match room::turns_under(space) {
                true => it.left(u(space.left())),
                false => it.right(u(space.class.side())),
            })
            .top(u(room::turns_top(space, room)))
            .h(u(TARGET))
            .flex()
            .items_center()
            .rounded_full()
            .bg(page)
            .child(
                small(icon_button("previous-slide", "chevron-left", "Previous"))
                    .on_click(cx.listener(|slides, _, _, cx| slides.back(cx))),
            )
            .child(self.dots(space, cx))
            .child(
                small(icon_button("next-slide", "chevron-right", "Next"))
                    .on_click(cx.listener(|slides, _, _, cx| slides.go(slides.at + 1, cx))),
            )
            .children(turn)
    }

    fn grey(&self, space: Space, room: Room, cx: &App) -> Div {
        let fill = look::of(cx).card;
        let block = move |wide: f32, tall: f32| div().w(u(wide)).h(u(tall)).rounded(u(8.)).bg(fill);
        div()
            .absolute()
            .inset_0()
            .child(
                words_box(space, room)
                    .pb(u(16.))
                    .gap(u(12.))
                    .child(block(120., 24.))
                    .child(block(room.words * 0.8, 44.))
                    .child(block(260., 20.)),
            )
            .child(buttons_box(space, room).child(block(160., 48.)).child(block(120., 48.)))
    }
}

impl Render for Slides {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let space = Space::of(window);
        let room = room::of(space);
        let whole = div()
            .id("stage")
            .role(Role::Region)
            .aria_label("Trending")
            .track_focus(&self.whole)
            .relative()
            .w_full()
            .h(u(room.after))
            .when(!on_phone(), |all| all.on_hover(cx.listener(|slides, over: &bool, _, _| slides.over = *over)));
        self.get_ready(room, window, cx);
        let Some(slide) = self.list.get(self.at).cloned() else {
            return whole.when(self.waiting, |whole| whole.child(self.grey(space, room, cx))).test_support();
        };
        let behind = room::faded(room, slide.art.as_ref().map(|art| art.kind));
        self.scene.update(cx, |scene, cx| scene.show(slide.art.clone(), behind, cx));
        let (old, shown) = self.words_shown(window, cx);
        let offset = self.hand.offset();
        if self.hand.rests.is_some() {
            if offset.abs() < 0.5 {
                self.hand.rests = None;
            } else {
                window.request_animation_frame();
            }
        }
        let beside = self.neighbour(offset, space, room, window, cx);
        let words = if old { self.before.as_ref().unwrap_or(&slide) } else { &slide };
        let here = div()
            .absolute()
            .top_0()
            .left(px(offset))
            .size_full()
            .child(self.scene.clone())
            .child(self.words(words, space, room, window, cx).opacity(shown))
            .child(self.buttons(&slide, true, space, room, cx));
        whole
            .child(self.touches(cx))
            .children(beside)
            .child(here)
            .when(self.list.len() > 1, |whole| whole.child(self.controls(space, room, cx)))
            .test_support()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_drag_or_a_quick_flick_turns_the_slide() {
        let (slow, quick) = (Duration::from_millis(900), Duration::from_millis(120));
        assert_eq!(turns(-80., slow, 360.), Some(true));
        assert_eq!(turns(80., slow, 360.), Some(false));
        assert_eq!(turns(-80., slow, 1700.), None);
        assert_eq!(turns(-100., slow, 1700.), Some(true));
        assert_eq!(turns(40., quick, 360.), Some(false));
        assert_eq!(turns(40., slow, 360.), None);
        assert_eq!(turns(-20., quick, 360.), None);
    }

    #[test]
    fn the_slides_go_round_both_ways() {
        assert_eq!((next_to(0, false, 5), next_to(4, true, 5), next_to(2, true, 5)), (4, 0, 3));
        assert_eq!((next_to(0, true, 1), next_to(0, false, 0)), (0, 0));
    }

    #[test]
    fn the_picture_follows_the_finger_but_never_past_the_next_one() {
        let mut hand = Hand { wide: 360., ..Hand::default() };
        hand.begin(-12.);
        assert_eq!(hand.offset(), -12.);
        hand.begin(-900.);
        assert_eq!(hand.offset(), -360.);
        hand.let_go();
        assert_eq!(hand.offset(), 0.);
    }

    #[test]
    fn it_turns_after_its_time_and_waits_while_held() {
        let mut left = SLIDE_TIME;
        for second in 1..=9 {
            let (next, turns) = after_tick(left, false);
            assert_eq!(turns, second == 9);
            left = next;
        }
        assert_eq!(left, SLIDE_TIME);
        assert_eq!(after_tick(Duration::from_secs(1), true), (SLIDE_TIME, false));
    }
}
