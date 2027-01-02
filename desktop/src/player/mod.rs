use std::time::{Duration, Instant};

use gpui::prelude::*;
use gpui::{
    AnyElement, AnyWindowHandle, App, Context, Entity, EventEmitter, FocusHandle, Focusable, Global, KeyBinding,
    MouseButton, NavigationDirection, Pixels, Point, ScrollEvent, ScrollSource, SharedString, Subscription, Task,
    WeakEntity, Window, actions, black, canvas, deferred, div, point, white,
};

pub mod core;
pub mod device;
pub mod facts;
pub mod panels;

#[cfg(target_os = "macos")]
mod airplay;
mod bars;
mod bits;
mod ending;
mod errands;
mod float;
mod hands;
pub(crate) mod link;
pub mod media;
mod over;
mod own;
mod parts;
mod peeks;
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
pub mod phone;
mod rate;
mod seek;
pub mod small;
mod televisions;
pub mod trailer;
mod when_out;
mod wires;

use self::bars::{Fit, Room};
use self::bits::{Spot, quiet};
use self::core::{Core, Said, Step, What};
use self::ending::Answers;
use self::hands::Hands;
use self::media::Media;
use self::own::Own;
use self::panels::{Desk, Did, Do, Panels, Playing, Which, keymap};
use self::seek::{Moved, Seek};
use self::small::Small;
use self::wires::Keeping;
use crate::look::{Words as _, u};
use crate::nav;
use crate::parts::caption::show_lights;
use crate::parts::layers::{self, At};
use crate::parts::{motion, on_phone};
use crate::rules::keys::Action;
use crate::rules::skipping::Mark;
use crate::state::fetching::{FirewallNow, LikeThis, SetupNow};
use crate::state::places::{Place, Watch};
use crate::state::store;
use crate::state::tabs::Shape;
use crate::system::shell::{self, Scene, Turn};
use crate::video::{Pointer, Source};

const TICK: Duration = Duration::from_millis(250);
const HIDE_AFTER: Duration = Duration::from_millis(2600);
const NOTICE: Duration = Duration::from_millis(1200);
const KEPT_DELAY: Duration = Duration::from_millis(2500);
const LONG_NOTICE: Duration = Duration::from_secs(6);
const DIM: f32 = 0.7;
const EDGE: f32 = 24.;
const RISE: f32 = 16.;
const RISES: Duration = Duration::from_millis(260);
const UNDER_TITLE: f32 = 80.;
const FIRST: &str = "This is the first episode";

actions!(player, [Back, StopAll, PlayAny]);

pub struct Closed;

const ALMOST: f32 = 4.;

fn covers((wide, tall): (f32, f32), (screen_wide, screen_tall): (f32, f32)) -> bool {
    wide >= screen_wide - ALMOST && tall >= screen_tall - ALMOST
}

fn filled(window: &Window, cx: &App) -> bool {
    let size = |size: gpui::Size<Pixels>| (f32::from(size.width), f32::from(size.height));
    let screen = window.display(cx).map(|display| size(display.bounds().size));
    window.is_fullscreen() || screen.is_some_and(|screen| covers(size(window.viewport_size()), screen))
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Turned {
    #[default]
    Not,
    Asked,
    Full,
}

impl Turned {
    fn now(self, full: bool, covers: bool) -> Self {
        match self {
            _ if !covers => Turned::Not,
            Turned::Full if !full => Turned::Not,
            Turned::Asked if full => Turned::Full,
            turned => turned,
        }
    }
}

struct Here(WeakEntity<Player>);

impl Global for Here {}

pub struct Player {
    turned: Turned,
    asked: Option<phone::Asked>,
    core: Entity<Core>,
    desk: Entity<Desk>,
    panels: Entity<Panels>,
    seek: Entity<Seek>,
    focus: FocusHandle,
    first: FocusHandle,
    keep: FocusHandle,
    bars: FocusHandle,
    more: Spot,
    volume_open: bool,
    show_length: bool,
    notice: Option<SharedString>,
    noticing: Task<()>,
    jumping: bool,
    jumped: Task<()>,
    answers: Answers,
    pictured: Option<(i64, i64)>,
    alike: Option<store::Watch<LikeThis>>,
    controls: bool,
    woke: Instant,
    pointer: Pointer,
    stands: bool,
    troubled: bool,
    parts: Option<store::Watch<SetupNow>>,
    wall: Option<store::Watch<FirewallNow>>,
    walled: bool,
    upright: bool,
    plays: Option<Watch>,
    was: Shape,
    hands: Hands,
    small: Small,
    own: Own,
    media: Media,
    keeping: Keeping,
    had_link: bool,
    rating: u64,
    behind_trailer: bool,
    pointers: [Option<Point<Pixels>>; 2],
    window: AnyWindowHandle,
    _seen: Vec<Subscription>,
    _tick: Task<()>,
}

impl EventEmitter<Closed> for Player {}

impl Focusable for Player {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

pub fn bind_keys(cx: &mut App) {
    device::start(cx);
    cx.bind_keys([
        KeyBinding::new("escape", Back, Some("Player")),
        KeyBinding::new("shift-escape", StopAll, None),
        KeyBinding::new("ctrl-space", PlayAny, None),
    ]);
    cx.on_action(|_: &PlayAny, cx| {
        if let Some(player) = here(cx) {
            player.update(cx, |player, cx| player.play_pause(cx));
        }
    });
    cx.on_action(|_: &StopAll, cx| {
        let Some(player) = here(cx) else { return };
        let window = player.read(cx).window;
        cx.defer(move |cx| {
            window.update(cx, |_, window, cx| player.update(cx, |player, cx| player.stop(window, cx))).ok();
        });
    });
}

fn pointer_moved(was: [Option<Point<Pixels>>; 2], now: [Option<Point<Pixels>>; 2]) -> bool {
    was.into_iter().zip(now).any(|(was, now)| was.zip(now).is_some_and(|(was, now)| was != now))
}

fn here(cx: &App) -> Option<Entity<Player>> {
    cx.try_global::<Here>()?.0.upgrade()
}

pub fn pause(cx: &mut App) {
    let Some(player) = here(cx) else { return };
    let core = player.read(cx).core.read(cx);
    if core.plays() && !core.room().on {
        player.update(cx, |player, cx| {
            player.set_playing(false, cx);
            player.behind_trailer = true;
        });
    }
}

pub fn plays(cx: &App) -> bool {
    here(cx).is_some_and(|player| player.read(cx).core.read(cx).place().is_some())
}

pub fn choose_sleep(window: &mut Window, cx: &mut App) {
    let Some(player) = here(cx) else { return };
    let items = player.read(cx).sleeps(cx);
    let size = window.viewport_size();
    let at = At::Point(point(size.width * 0.4, size.height * 0.2));
    window.defer(cx, move |window, cx| layers::menu("Sleep timer", items, at, window, cx));
}

pub fn watch_together(cx: &mut App) {
    let Some(player) = here(cx) else { return };
    let window = player.read(cx).window;
    cx.defer(move |cx| {
        let shown = window.update(cx, |_, window, cx| {
            player.update(cx, |player, cx| {
                if nav::yoru(cx).read(cx).desk.video().is_some_and(|video| video.shape == Shape::Small) {
                    player.enlarge(window, cx);
                }
                player.watch_together(window, cx);
            });
        });
        if let Err(error) = shown {
            eprintln!("watch together: {error}");
        }
    });
}

impl Player {
    pub fn new(title: SharedString, from: Source, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let player = Self::build(What::Address { title, url: from.url }, window, cx);
        player.core.update(cx, |core, cx| core.set_playing(true, cx));
        player
    }

    pub fn watch(place: Watch, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let player = Self::build(What::Episode(place.clone()), window, cx);
        player.arrive(&place, window, cx);
        player
    }

    fn build(what: What, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let core = cx.new(|cx| Core::new(what, cx));
        let place = core.read(cx).place().cloned();
        let (show, episode) = place.as_ref().map_or((0, 0), |place| (place.show, place.episode));
        let desk = cx.new(|cx| Desk::new(Playing { show, episode, ..Playing::default() }, cx));
        let panels = cx.new(|cx| Panels::new(desk.clone(), window, cx));
        let seek = cx.new(|cx| Seek::new(core.clone(), cx));
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        let typed = core.downgrade();
        let seen = vec![
            cx.intercept_keystrokes(move |_, _, cx| {
                typed.update(cx, |core, cx| core.touched(cx)).ok();
            }),
            cx.observe(&core, |player, _, cx| {
                player.settle_place(cx);
                cx.notify();
            }),
            cx.observe(&panels, |_, _, cx| cx.notify()),
            cx.observe(&nav::yoru(cx), |player, yoru, cx| {
                if player.behind_trailer && yoru.read(cx).trailer.is_none() {
                    player.behind_trailer = false;
                    if !player.core.read(cx).plays() {
                        player.set_playing(true, cx);
                    }
                }
                if player.was != player.shape(cx) {
                    player.at_home(Self::settle_shape, cx);
                }
            }),
            cx.subscribe(&core, |player, _, said: &Said, cx| match said {
                Said::Opened => player.at_home(Self::has_opened, cx),
                Said::Ended => player.at_home(Self::has_ended, cx),
                Said::Notice(words) => player.say_for(words.clone(), LONG_NOTICE, cx),
                Said::Sought(to) => {
                    player.hands.steps.forget();
                    player.jumping = false;
                    player.did(Did::Sought(*to), cx);
                }
                Said::Paused => player.did(Did::Paused, cx),
                Said::SteppedOut => player.did(Did::SteppedOut, cx),
                Said::SteppedIn => player.did(Did::SteppedIn, cx),
            }),
            cx.subscribe(&desk, |player, _, order: &Do, cx| {
                let order = order.clone();
                player.at_home(move |player, window, cx| player.obey(&order, window, cx), cx);
            }),
            cx.subscribe(&seek, |player, _, moved: &Moved, cx| match moved {
                Moved::To(to) => player.seek_to(*to, cx),
                Moved::Drag => player.wake(cx),
                Moved::Mark { at, ending } => player.mark_from(*at, *ending, cx),
            }),
        ];
        let tick = cx.spawn(async move |player, cx| {
            loop {
                cx.background_executor().timer(TICK).await;
                let Ok(shown_in) = player.read_with(cx, |player, _| player.own.handle.unwrap_or(player.window)) else {
                    return;
                };
                shown_in.update(cx, |_, window, cx| player.update(cx, |player, cx| player.tick(window, cx)).ok()).ok();
            }
        });
        cx.set_global(Here(cx.weak_entity()));
        cx.on_release(|player, cx| {
            player.close_own(cx);
            if player.turned != Turned::Not && !on_phone() {
                let main = player.window;
                cx.defer(move |cx| {
                    let ends = |window: &mut Window| window.is_fullscreen().then(|| window.toggle_fullscreen());
                    main.update(cx, |_, window, _| ends(window)).ok();
                });
            }
            shell::scene(Scene::Page);
            shell::turn(Turn::Free);
        })
        .detach();
        let opens_full = !on_phone() && device::of(cx).opens_full() && !window.is_fullscreen();
        if opens_full {
            crate::turn_full_screen(window);
        }
        Self {
            turned: if opens_full { Turned::Asked } else { Turned::Not },
            asked: None,
            core,
            desk,
            panels,
            seek,
            focus,
            first: cx.focus_handle(),
            keep: cx.focus_handle(),
            bars: cx.focus_handle(),
            more: Spot::default(),
            volume_open: false,
            show_length: false,
            notice: None,
            noticing: Task::ready(()),
            jumping: false,
            jumped: Task::ready(()),
            answers: Answers::default(),
            pictured: None,
            alike: None,
            controls: true,
            woke: Instant::now(),
            pointer: Pointer::default(),
            stands: false,
            troubled: false,
            parts: None,
            wall: None,
            walled: false,
            upright: false,
            plays: place,
            was: Shape::Full,
            hands: Hands::default(),
            small: Small::default(),
            own: Own::new(),
            media: Media::new(window, cx),
            keeping: Keeping::default(),
            had_link: false,
            rating: 0,
            behind_trailer: false,
            pointers: [None; 2],
            window: window.window_handle(),
            _seen: seen,
            _tick: tick,
        }
    }

    pub fn open(&mut self, place: Watch, window: &mut Window, cx: &mut Context<Self>) {
        if self.plays.as_ref() != Some(&place) {
            self.arrive(&place, window, cx);
            self.core.update(cx, |core, cx| core.open(place, cx));
        }
    }

    fn arrive(&self, place: &Watch, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(link) = place.room.clone() {
            self.panels.update(cx, |panels, cx| panels.arrive(&link, window, cx));
        }
    }

    fn at_home(&self, act: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>) + 'static, cx: &mut Context<Self>) {
        let (player, home) = (cx.weak_entity(), self.window);
        cx.defer(move |cx| {
            home.update(cx, |_, window, cx| player.update(cx, |player, cx| act(player, window, cx)).ok()).ok();
        });
    }

    pub fn shape(&self, cx: &App) -> Shape {
        nav::yoru(cx).read(cx).desk.video().map_or(Shape::Full, |video| video.shape)
    }

    fn settle_place(&mut self, cx: &mut Context<Self>) {
        let place = self.core.read(cx).place().cloned();
        if self.plays == place {
            return;
        }
        self.plays = place;
        (self.stands, self.troubled, self.alike) = (false, false, None);
        self.answers = Answers::default();
        self.hands.steps.forget();
        self.behind_trailer = false;
        let rating = std::mem::take(&mut self.rating);
        if rating != 0 {
            let close = move |player: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
                if layers::close_one(rating, window, cx) && player.shape(cx) == Shape::Full {
                    player.focus.focus(window, cx);
                }
            };
            self.at_home(close, cx);
        }
        self.wake(cx);
    }

    fn settle_shape(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let shape = self.shape(cx);
        if self.was == shape {
            return;
        }
        let was = std::mem::replace(&mut self.was, shape);
        if was == Shape::Full {
            self.end_full_screen(window);
            self.volume_open = false;
            self.leaves_picture(cx);
            self.seek.update(cx, |seek, _| seek.jump = seek::Jump::default());
            self.panels.update(cx, |panels, cx| {
                panels.close(window, cx);
                panels.set_alone(false, cx);
            });
        }
        match shape {
            Shape::Own => self.open_own(cx),
            _ => self.close_own(cx),
        }
        if shape == Shape::Full {
            self.fill_again(window, cx);
            self.focus.focus(window, cx);
            self.ask_rating(window, cx);
        }
        self.wake(cx);
        cx.notify();
    }

    fn has_opened(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.stands = !self.core.read(cx).wants_play();
        if self.stands {
            self.focus_card(window, cx);
        }
        if let Some(delay) = self.core.update(cx, |core, _| core.told_delay()) {
            let words = format!("Subtitle delay {} (kept for this show)", panels::desk::delay_words(delay));
            self.say_for(words, KEPT_DELAY, cx);
        }
        self.wake(cx);
    }

    fn focus_card(&self, window: &mut Window, cx: &mut Context<Self>) {
        let busy = self.panels.read(cx).typing(window, cx) || layers::any(window, cx);
        let elsewhere = window.focused(cx).is_some() && !self.focus.is_focused(window);
        if self.shape(cx) == Shape::Full && !busy && !elsewhere {
            self.keep.focus(window, cx);
        }
    }

    pub fn touched(&self, cx: &mut Context<Self>) {
        self.core.update(cx, |core, cx| core.touched(cx));
    }

    fn follow_pointer(&mut self, window: &Window, cx: &mut Context<Self>) {
        let main = self.window;
        let home = match window.window_handle() == main {
            true => None,
            false => main.update(cx, |_, window, _| window.mouse_position()).ok(),
        };
        let now = [Some(window.mouse_position()), home];
        if pointer_moved(std::mem::replace(&mut self.pointers, now), now) {
            self.touched(cx);
        }
        let on_picture = f32::from(window.mouse_position().x) <= self.hands.clear;
        self.hands.on_picture = on_picture && (window.is_window_active() || crate::hidden());
        if !self.hands.on_picture {
            self.pointer.set_hidden(false);
        }
    }

    fn tick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.follow_pointer(window, cx);
        let shape = self.shape(cx);
        self.turned = self.turned.now(window.is_fullscreen(), shape == Shape::Full);
        let layer = layers::any(window, cx);
        let waits = on_phone() && self.controls && shape == Shape::Full && !self.fills(window);
        let mine = (shape == Shape::Own) == (self.own.handle == Some(window.window_handle()));
        if mine && !on_phone() && !self.core.read(cx).attached(window) {
            self.media.shows_in(window);
        }
        self.core.update(cx, |core, cx| {
            if waits {
                core.hold_resumed();
            }
            core.tick(layer, shape == Shape::Small, cx);
            if mine && !on_phone() && !core.attached(window) {
                core.attach(window, cx);
            }
        });
        self.feed(window, cx);
        self.next_picture(window, cx);
        if !window.is_window_active() && !crate::hidden() {
            self.lets_go(cx);
        }
        self.follow_parts(cx);
        self.follow_wall(cx);
        let cover = self.core.read(cx).facts().cover.clone();
        self.media.follow_cover(cover, cx);
        let core = self.core.read(cx);
        self.media.beat(core);
        let (status, moving) = (core.status(), core.goes_on());
        let troubled = core.step().has_card();
        nav::yoru(cx).update(cx, |yoru, _| yoru.desk.goes_on(moving));
        if self.stands && status.playing {
            self.stands = false;
            cx.notify();
        }
        if std::mem::replace(&mut self.troubled, troubled) != troubled {
            if troubled {
                self.focus_card(window, cx);
            }
            cx.notify();
        }
        if self.controls && self.woke.elapsed() >= HIDE_AFTER && !self.keeps_controls(window, cx) {
            self.hide_controls(cx);
        }
    }

    fn keeps_controls(&self, window: &Window, cx: &Context<Self>) -> bool {
        let core = self.core.read(cx);
        let panels = self.panels.read(cx);
        let by_keys = window.last_input_was_keyboard() && self.bars.contains_focused(window, cx);
        !core.seen().playing
            || core.ended()
            || self.seek.read(cx).holding()
            || self.volume_open
            || panels.holds_controls()
            || panels.typing(window, cx)
            || layers::any(window, cx)
            || by_keys
    }

    fn hide_controls(&mut self, cx: &mut Context<Self>) {
        self.controls = false;
        let shape = self.shape(cx);
        self.pointer.set_hidden(shape == Shape::Full && self.hands.on_picture);
        self.seek.update(cx, |seek, _| seek.leave());
        #[cfg(target_os = "linux")]
        self.pointer.hide_until_it_moves(cx);
        if shape != Shape::Own {
            self.core.update(cx, |core, _| core.set_lively(false));
        }
        cx.notify();
    }

    pub fn wake(&mut self, cx: &mut Context<Self>) {
        self.woke = Instant::now();
        self.pointer.set_hidden(false);
        if !self.controls {
            self.controls = true;
            cx.notify();
        }
        let shape = self.shape(cx);
        if shape != Shape::Own {
            self.core.update(cx, |core, _| core.set_lively(shape == Shape::Full));
        }
    }

    fn turn_controls(&mut self, cx: &mut Context<Self>) {
        if self.controls && self.core.read(cx).status().playing {
            self.hide_controls(cx);
        } else {
            self.wake(cx);
        }
    }

    pub fn say(&mut self, words: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.say_for(words, NOTICE, cx);
    }

    pub fn say_for(&mut self, words: impl Into<SharedString>, lasts: Duration, cx: &mut Context<Self>) {
        self.notice = Some(words.into());
        self.noticing = cx.spawn(async move |player, cx| {
            cx.background_executor().timer(lasts).await;
            player
                .update(cx, |player, cx| {
                    player.notice = None;
                    cx.notify();
                })
                .ok();
        });
        cx.notify();
    }

    pub fn set_playing(&mut self, playing: bool, cx: &mut Context<Self>) {
        self.core.update(cx, |core, cx| core.set_playing(playing, cx));
        self.wake(cx);
    }

    pub fn press_play(&mut self, playing: bool, cx: &mut Context<Self>) {
        if self.core.read(cx).plays() != playing {
            self.play_pause(cx);
        }
    }

    pub fn play_pause(&mut self, cx: &mut Context<Self>) {
        self.core.update(cx, |core, cx| core.play_pause(cx));
        let plays = self.core.read(cx).wants_play();
        self.did(if plays { Did::Played } else { Did::Paused }, cx);
        self.wake(cx);
    }

    pub fn set_volume(&mut self, volume: f32, muted: bool, cx: &mut Context<Self>) {
        self.core.update(cx, |core, cx| core.set_volume(volume, muted, cx));
    }

    pub fn previous(&mut self, cx: &mut Context<Self>) {
        if self.core.read(cx).room().guest() {
            return self.say(wires::HOST_CHANGES, cx);
        }
        if !self.core.update(cx, |core, cx| core.previous(cx)) {
            self.say(FIRST, cx);
        }
    }

    pub fn toggle(&mut self, which: Which, window: &mut Window, cx: &mut Context<Self>) {
        self.volume_open = false;
        self.panels.update(cx, |panels, cx| panels.toggle(which, window, cx));
        self.wake(cx);
    }

    pub fn toggle_dock(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.panels.update(cx, |panels, cx| panels.toggle_dock(window, cx));
        self.wake(cx);
    }

    pub fn focus_only(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.panels.update(cx, |panels, cx| panels.set_alone(!panels.alone(), cx));
        self.wake(cx);
    }

    pub fn full_screen(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if on_phone() {
            return self.turn_phone(window, cx);
        }
        if window.is_fullscreen() {
            device::keep_full(false, cx);
            self.turned = Turned::Not;
            window.toggle_fullscreen();
            return self.wake(cx);
        }
        let filled = filled(window, cx);
        device::keep_full(!filled, cx);
        if filled {
            return self.step_out(true, window, cx);
        }
        self.turn_full(window);
        self.say("Full screen", cx);
        self.wake(cx);
    }

    fn turn_full(&mut self, window: &Window) {
        crate::turn_full_screen(window);
        self.turned = Turned::Asked;
    }

    fn end_full_screen(&mut self, window: &Window) {
        if on_phone() {
            self.asked = None;
            return shell::turn(Turn::Free);
        }
        if std::mem::take(&mut self.turned) != Turned::Not && window.is_fullscreen() {
            window.toggle_fullscreen();
        }
    }

    pub fn fill_again(&mut self, window: &Window, cx: &App) {
        self.turned = Turned::Not;
        if !on_phone() && device::of(cx).opens_full() && !window.is_fullscreen() {
            self.turn_full(window);
        }
    }

    pub fn keep_going(&self, cx: &mut Context<Self>) {
        nav::yoru(cx).update(cx, |yoru, _| yoru.desk.goes_on(true));
    }

    pub fn go_to(&mut self, place: Place, window: &mut Window, cx: &mut Context<Self>) {
        self.end_full_screen(window);
        nav::open(place, window, cx);
    }

    pub fn leave(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let moving = self.core.read(cx).goes_on();
        self.step_out(moving, window, cx);
    }

    fn step_out(&mut self, moving: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.end_full_screen(window);
        nav::yoru(cx).update(cx, |yoru, cx| {
            let id = yoru.window_of(window);
            yoru.desk.goes_on(moving);
            yoru.desk.leave(id);
            cx.notify();
        });
    }

    pub fn stop(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.end_full_screen(window);
        cx.emit(Closed);
    }

    fn back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if layers::close(window, cx) || self.seek.update(cx, |seek, cx| seek.give_up(cx)) {
            return;
        }
        if std::mem::take(&mut self.volume_open) {
            return cx.notify();
        }
        if self.panels.update(cx, |panels, cx| panels.escape(window, cx)) {
            return self.wake(cx);
        }
        if self.core.read(cx).ended() {
            return self.dismiss("key", window, cx);
        }
        if on_phone() && self.goes_back(window) {
            return self.full_screen(window, cx);
        }
        if self.panels.read(cx).alone() {
            return self.focus_only(window, cx);
        }
        self.leave(window, cx);
    }

    fn answer_end(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.end_words(cx).map(|end| end.kind).filter(|kind| kind.yes().is_some()) {
            Some(kind) => self.go_on(kind, cx),
            None => self.dismiss("key", window, cx),
        }
    }

    fn mark_from(&mut self, at: f64, ending: bool, cx: &mut Context<Self>) {
        let mark = Mark { ending, at };
        self.desk.update(cx, |desk, cx| {
            desk.mark = Some(mark);
            cx.notify();
        });
        self.say(mark.started(&keymap(cx).hint(Action::MarkEnd)), cx);
    }

    fn middle(&self, room: Room, cx: &mut Context<Self>) -> Option<(&'static str, AnyElement)> {
        if let Some(card) = self.ending(room.wide, room.tall, cx) {
            return Some(("end-place", card));
        }
        if let Some(card) = self.troubled(room.tall, cx) {
            return Some(("trouble-place", card));
        }
        if let Some(steps) = self.starts(cx) {
            return Some(("start-place", steps));
        }
        let ready = *self.core.read(cx).step() == Step::Ready;
        (ready && self.stands && !on_phone()).then(|| ("play-place", self.big_play(cx)))
    }

    fn glass(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        div()
            .id("glass")
            .absolute()
            .inset_0()
            .occlude()
            .on_mouse_move(cx.listener(|player, event, _, cx| player.glass_hover(event, cx)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|player, event: &gpui::MouseDownEvent, window, cx| {
                    window.prevent_default();
                    player.glass_down(event.position, false, window, cx);
                }),
            )
            .capture_any_mouse_up(cx.listener(|player, _, window, cx| {
                if !player.hands.held_by_finger() {
                    player.glass_up(window, cx);
                }
            }))
            .on_mouse_up_out(MouseButton::Left, cx.listener(|player, _, window, cx| player.glass_up(window, cx)))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|player, event: &gpui::MouseDownEvent, window, cx| {
                    if player.hands.held_by_finger() {
                        return;
                    }
                    cx.stop_propagation();
                    let at = event.position;
                    player.panels.update(cx, |panels, cx| panels.picture_menu(at, window, cx));
                }),
            )
            .on_scroll(cx.listener(|player, event: &ScrollEvent, window, cx| {
                if event.source == ScrollSource::Touch {
                    return player.slid(event, window, cx);
                }
                player.wheel(event.delta, window, cx);
            }))
            .on_pinch(cx.listener(|player, event, _, cx| player.pinch(event, cx)))
            .on_click(cx.listener(|player, event, window, cx| player.glass_click(event, window, cx)))
            .child(self.hands.toucher.area({
                let player = cx.weak_entity();
                move |touch, window, cx| {
                    player.update(cx, |player, cx| player.by_finger(touch, window, cx)).ok();
                }
            }))
    }

    fn over_picture(&mut self, room: Room, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let core = self.core.read(cx);
        let (ready, ended) = (*core.step() == Step::Ready, core.ended());
        let last = !ready && core.keeps_last();
        let barred = ready || core.switching();
        let shown = self.controls || !ready && !last;
        show_lights(shown, window);
        let alone = self.panels.read(cx).alone();
        let taken = self.panels.read(cx).takes_the_bar();
        let poster = if ready || last { None } else { self.poster(cx) };
        let middle = self.middle(room, cx);
        let risen = motion::here("end-rise", ended && middle.is_some(), RISES, window, cx);
        let risen = if ended { risen } else { 1. };
        let ring = if (ready || last) && middle.is_none() { self.waiting(cx) } else { None };
        let corner = if ended || !ready { None } else { self.corner(cx) };
        let upright = on_phone() && !self.fills(window);
        let on_tv = upright && !ended && self.core.read(cx).tv().is_some();
        let resumed = if ready && !(upright && shown) { self.resumed_line(cx) } else { None };
        let notice = self.notice_line(cx);
        let jumped = self.jumped_line(room, window, cx);
        let (aside, above) = match (shown && barred, upright) {
            (true, true) => (phone::BESIDE_FULL, phone::OVER_SEEK),
            (false, true) => (phone::CLOSE, phone::CLOSE),
            (false, false) if on_phone() => (EDGE, EDGE),
            (_, false) => (EDGE, EDGE + self.bar_height(room)),
        };
        let under_title = match upright {
            true if shown => phone::UNDER_BUTTONS,
            true => phone::CLOSE,
            false => UNDER_TITLE,
        };
        let bars = div().absolute().inset_0().track_focus(&self.bars.clone().tab_stop(false));
        let bars = if on_phone() {
            bars.child(self.phone_bars(room, ring.is_none() && middle.is_none(), window, cx))
        } else {
            bars.when(!alone || !ready, |it| it.child(self.top_bar(room, window, cx)))
                .when(barred && !taken, |it| it.child(self.bottom_bar(room, window, cx)))
        };
        let bars = shown.then_some(bars);
        let (under, over) = if on_phone() { (bars, None) } else { (None, bars) };
        let padded = if upright { phone::CLOSE } else { EDGE };
        let centre = || div().absolute().inset_0().flex().items_center().justify_center();
        div()
            .absolute()
            .inset_0()
            .child(self.glass(cx))
            .children(poster)
            .when(ended, |it| it.child(div().absolute().inset_0().bg(black().opacity(DIM))))
            .children(under)
            .children(ring.map(|ring| centre().child(ring)))
            .children(middle.map(|(id, card)| {
                let place = quiet(id).max_w_full().relative().top(u((1. - risen) * RISE)).opacity(risen);
                let under = if on_tv { phone::UNDER_BUTTONS } else { padded };
                centre().p(u(padded)).pt(u(under)).child(place.child(card))
            }))
            .children(corner.map(|box_| div().absolute().right(u(aside)).bottom(u(above)).child(box_)))
            .children(jumped)
            .child(
                div()
                    .absolute()
                    .top(u(under_title))
                    .left_0()
                    .right_0()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(u(8.))
                    .children(notice)
                    .children(resumed),
            )
            .children(over)
    }

    fn bar_height(&self, room: Room) -> f32 {
        if on_phone() { phone::BARS } else { room.bar() }
    }

    fn full(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let one = f32::from(window.rem_size()) / 16.;
        let (beside, slides) = self.panels.update(cx, |panels, cx| panels.slide(window, cx));
        let size = window.viewport_size();
        let whole = Room { wide: f32::from(size.width) / one - beside, tall: f32::from(size.height) / one };
        let small = on_phone() && shell::is_small();
        let upright = on_phone() && !small && !self.fills(window);
        self.upright = upright;
        let room = match upright {
            true => Room { tall: phone::picture_tall(whole.wide, whole.tall, self.card_kind(cx)), ..whole },
            false => whole,
        };
        self.hands.room = (room.wide * one, room.tall * one);
        let hidden = self.panels.read(cx).over_picture(window);
        let clear = Room { wide: room.wide - hidden, ..room };
        self.hands.clear = clear.wide * one;
        self.volume_open &= clear.fit() != Fit::Large;
        let core = self.core.read(cx);
        let barred = *core.step() == Step::Ready || core.switching();
        let covered = if self.controls && barred && !small { self.bar_height(clear) } else { 0. };
        self.panels.update(cx, |panels, cx| {
            panels.set_under(upright.then_some(room.tall), window, cx);
            panels.set_below(if upright { 0. } else { covered }, cx);
        });
        let steps = self.hands.steps;
        let jump = seek::Jump {
            on: self.jumping && !self.hands.aside,
            back: steps.back(),
            count: steps.count().into(),
            since: self.hands.stepped,
        };
        self.seek.update(cx, |seek, _| {
            seek.scale = clear.scale();
            seek.jump = jump;
        });
        let core = self.core.clone();
        let over = self.over_picture(clear, window, cx);
        let ([left, top, wide, tall], landed) = self.fly(Shape::Full, [0., 0., room.wide, room.tall], window, cx);
        let moving = landed < 1.;
        let resizing = moving || slides;
        div()
            .key_context("Player")
            .track_focus(&self.focus)
            .on_action(cx.listener(|player, _: &Back, window, cx| player.back(window, cx)))
            .on_key_down(cx.listener(Self::key_down))
            .on_key_up(cx.listener(|player, event, _, cx| player.key_up(event, cx)))
            .on_mouse_down(
                MouseButton::Navigate(NavigationDirection::Back),
                cx.listener(|player, _, window, cx| {
                    cx.stop_propagation();
                    player.leave(window, cx);
                }),
            )
            .absolute()
            .inset_0()
            .bg(black().opacity(landed))
            .when(moving, |it| it.occlude())
            .text_color(white())
            .text_face()
            .child(
                div()
                    .absolute()
                    .left(u(left))
                    .top(u(top))
                    .w(u(wide))
                    .h(u(tall))
                    .when(wide < room.wide, |it| it.bg(black()))
                    .child(
                        canvas(
                            move |bounds, window, cx| {
                                core.update(cx, |core, cx| {
                                    if core.attached(window) {
                                        core.lay(bounds, covered * one, resizing, window, cx);
                                    }
                                });
                            },
                            |_, _, _, _| {},
                        )
                        .absolute()
                        .inset_0(),
                    ),
            )
            .when(small, |it| {
                let message = self.panels.update(cx, |panels, cx| panels.last_message(cx));
                let place = div().absolute().top(u(8.)).left(u(8.)).right(u(8.)).flex().justify_end();
                it.child(deferred(place.child(message)))
            })
            .when(!small, |it| {
                let over = div().absolute().top_0().left_0().right(u(beside + hidden)).h(u(room.tall)).child(over);
                it.child(deferred(over.opacity(landed))).child(self.panels.clone())
            })
            .into_any_element()
    }
}

impl Render for Player {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let shape = self.shape(cx);
        if shape != Shape::Own && !self.core.read(cx).attached(window) {
            self.at_home(
                |player, window, cx| {
                    if player.shape(cx) != Shape::Own {
                        player.core.update(cx, |core, cx| core.attach(window, cx));
                    }
                },
                cx,
            );
        }
        if on_phone() {
            self.tell_scene(window, cx);
        }
        match shape {
            Shape::Full => self.full(window, cx),
            Shape::Small if on_phone() => self.phone_small(window, cx),
            Shape::Small => self.small_player(window, cx),
            Shape::Own => {
                self.forget_place();
                div().into_any_element()
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use gpui::px;

    use super::*;

    #[test]
    fn a_window_over_the_whole_screen_is_already_full() {
        assert!(covers((1707., 1067.), (1706.7, 1066.7)) && covers((2560., 1438.), (2560., 1440.)));
        assert!(!covers((1707., 1019.), (1706.7, 1066.7)) && !covers((1360., 860.), (1706.7, 1066.7)));
    }

    #[test]
    fn a_full_screen_the_player_did_not_make_stays() {
        assert_eq!(Turned::Not.now(true, true), Turned::Not);
        assert_eq!(Turned::Asked.now(false, true), Turned::Asked);
        let full = Turned::Asked.now(true, true);
        assert_eq!(full, Turned::Full);
        assert_eq!(full.now(true, true), Turned::Full);
        assert_eq!(full.now(false, true), Turned::Not);
        assert_eq!(full.now(true, false), Turned::Not);
        assert_eq!(Turned::Asked.now(false, false), Turned::Not);
    }

    #[test]
    fn only_a_pointer_that_moved_counts_as_someone_there() {
        let at = |x: f32| Some(point(px(x), px(5.)));
        assert!(!pointer_moved([None, None], [at(1.), None]));
        assert!(!pointer_moved([at(1.), at(2.)], [at(1.), at(2.)]));
        assert!(!pointer_moved([at(1.), at(2.)], [at(1.), None]));
        assert!(pointer_moved([at(1.), at(2.)], [at(1.), at(3.)]));
    }
}
