use std::cell::Cell;

use gpui::prelude::*;
use gpui::{AnyElement, App, Context, Role, SharedString, Window, black, canvas, deferred, div, relative, white};
use gpui_kit::TestSupportExt as _;

use super::Player;
use super::bars::Room;
use super::bits::{control, glass, measure};
use super::core::Step;
use super::small::{End, viewport};
use crate::look::{self, Words, u};
use crate::parts::button::{button, icon_button, spinner};
use crate::parts::{DOCK_ROOM, docked, keyboard_open, rail, toast};
use crate::player::panels::{Did, Which};
use crate::rules::watching::By;
use crate::state::tabs::Shape;
use crate::system::shell::{self, Scene, Turn};

pub const BARS: f32 = 88.;
pub const BESIDE_FULL: f32 = 56.;
pub const OVER_SEEK: f32 = 40.;
pub const CLOSE: f32 = 12.;
pub const UNDER_BUTTONS: f32 = 48.;
pub const SMALL_ROOM: f32 = SMALL + 8.;
const SMALL: f32 = 64.;
const INSET: f32 = 6.;
const SIDE: f32 = 8.;
const WIDEST: f32 = 520.;
const ANSWERS: f32 = 52.;
const CARD: f32 = 340.;
const MOST: f32 = 0.6;
const CARD_ON_TV: f32 = 480.;
const MOST_ON_TV: f32 = 0.72;
const ROW: f32 = 44.;
const LAYER: usize = 5;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Held {
    wide: f32,
    sideways: bool,
}

impl Held {
    fn now(self, wide: f32, tall: f32, keyboard: bool) -> Self {
        let same = keyboard && self.wide == wide;
        Self { wide, sideways: if same { self.sideways } else { wide > tall } }
    }
}

pub fn sideways(window: &Window) -> bool {
    thread_local!(static HELD: Cell<Held> = Cell::default());
    let size = window.viewport_size();
    let held = HELD.get().now(size.width.into(), size.height.into(), keyboard_open());
    HELD.set(held);
    held.sideways
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Asked {
    pub sideways: bool,
    pub fills: bool,
}

fn fills(asked: Option<Asked>, sideways: bool) -> bool {
    asked.filter(|asked| asked.sideways == sideways).map_or(sideways, |asked| asked.fills)
}

fn goes_back(asked: Option<Asked>, sideways: bool, turns: bool) -> bool {
    fills(asked, sideways) && (turns || !sideways)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Card {
    None,
    Usual,
    Tv,
}

pub fn picture_tall(wide: f32, tall: f32, card: Card) -> f32 {
    let (least, most) = match card {
        Card::None => (0., MOST),
        Card::Usual => (CARD, MOST),
        Card::Tv => (CARD_ON_TV, MOST_ON_TV),
    };
    (wide * 9. / 16.).max(least).min(tall * most).round()
}

pub fn back(window: &mut Window, cx: &mut App) -> bool {
    let Some(player) = super::here(cx).filter(|player| player.read(cx).shape(cx) == Shape::Full) else {
        return false;
    };
    player.update(cx, |player, cx| player.back(window, cx));
    true
}

pub fn small(small: bool, window: &mut Window, cx: &mut App) {
    match super::here(cx) {
        Some(player) => player.update(cx, |player, cx| player.grow_small(small, window, cx)),
        None => shell::set_small(false),
    }
}

pub fn left(cx: &mut App) {
    if let Some(player) = super::here(cx) {
        player.update(cx, |player, cx| player.app_hides(cx));
    }
}

pub fn television(cx: &App) -> Option<(String, String)> {
    let now = super::here(cx).and_then(|player| {
        let core = player.read(cx).core.read(cx);
        core.tv().filter(|tv| tv.phase.lives()).map(|tv| (tv.id.clone(), tv.name.clone()))
    });
    now.or_else(|| super::core::still_on(cx))
}

pub fn returned(cx: &mut App) {
    let Some(player) = super::here(cx) else { return };
    player.update(cx, |player, cx| {
        if !player.core.read(cx).waits_for_wifi() {
            player.did(Did::SteppedIn, cx);
        }
    });
}

impl Player {
    pub fn app_hides(&mut self, cx: &mut Context<Self>) {
        if self.core.read(cx).tv().is_some() {
            return;
        }
        if self.core.read(cx).room().on {
            self.set_playing(false, cx);
            self.did(Did::SteppedOut, cx);
        } else {
            self.press_play(false, cx);
        }
    }

    pub fn tell_scene(&self, window: &Window, cx: &App) {
        shell::scene(match self.shape(cx) {
            Shape::Full if self.fills(window) => Scene::Sideways,
            Shape::Full => Scene::Upright,
            _ => Scene::Page,
        });
    }

    pub fn turn_phone(&mut self, window: &Window, cx: &mut Context<Self>) {
        let (sideways, fills) = (sideways(window), self.fills(window));
        if shell::turns() {
            self.asked = None;
            shell::turn(if fills { Turn::Upright } else { Turn::Sideways });
        } else {
            self.asked = Some(Asked { sideways, fills: !fills });
        }
        self.wake(cx);
    }

    pub fn fills(&self, window: &Window) -> bool {
        fills(self.asked, sideways(window))
    }

    pub fn goes_back(&self, window: &Window) -> bool {
        goes_back(self.asked, sideways(window), shell::turns())
    }

    pub fn card_kind(&self, cx: &Context<Self>) -> Card {
        let core = self.core.read(cx);
        match core.step() {
            Step::Tv(tv) if !core.ended() && !tv.phase.over() => Card::Tv,
            step if core.ended() || step.has_card() || self.shows_steps(cx) => Card::Usual,
            _ => Card::None,
        }
    }

    pub fn grow_small(&mut self, small: bool, window: &Window, cx: &mut Context<Self>) {
        shell::set_small(small);
        if small && self.shape(cx) == Shape::Small {
            self.hands.shrinks = true;
            self.enlarge(window, cx);
        } else if !small && std::mem::take(&mut self.hands.shrinks) {
            crate::nav::shape(Shape::Small, window, cx);
        }
        cx.notify();
    }

    pub fn phone_bars(
        &self,
        room: Room,
        clear: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let look = look::of(cx).clone();
        let wide = self.fills(window);
        let chat = if wide { self.chat_button(1., window, cx) } else { None };
        let side = if wide { 20. } else { 4. };
        let core = self.core.read(cx);
        let barred = *core.step() == Step::Ready || core.switching();
        let (playing, over, guest, live) =
            (core.seen().playing, core.over(), core.room().guest(), core.place().is_some());
        let facts = core.facts().clone();
        let panels = self.panels.read(cx);
        let (docked, tracks, tune) = (panels.dock_open(cx), panels.shows(Which::Tracks), panels.shows(Which::Settings));
        let back = control("back", if wide { "arrow-left" } else { "chevron-down" }, "Back")
            .on_click(cx.listener(|player, _, window, cx| player.back(window, cx)));
        let title = wide.then(|| {
            div()
                .flex()
                .flex_col()
                .min_w_0()
                .child(div().strong_words().text_color(white()).truncate().child(facts.title.clone()))
                .child(div().small_words().text_color(glass(0.75)).truncate().child(facts.line.clone()))
        });
        let sound = control("audio-subtitles", "captions", "Audio & subtitles")
            .opens(tracks)
            .on_click(cx.listener(|player, _, window, cx| player.toggle(Which::Tracks, window, cx)));
        let settings = control("player-settings", "sliders-horizontal", "Settings")
            .opens(tune)
            .on_click(cx.listener(|player, _, window, cx| player.toggle(Which::Settings, window, cx)));
        let cast = (live && self.cannot_cast(cx).is_none()).then(|| {
            control("cast", "cast", super::televisions::NAME)
                .on_click(cx.listener(|player, _, window, cx| player.cast(window, cx)))
        });
        let fit = room.fit();
        let more = div().relative().flex_none().child(measure(&self.more)).child(
            control("more", "ellipsis", "More")
                .opens(false)
                .on_click(cx.listener(move |player, _, window, cx| player.more_menu(fit, window, cx))),
        );
        let top = div()
            .absolute()
            .top_0()
            .left_0()
            .right_0()
            .px(u(side))
            .pt(u(4.))
            .flex()
            .items_center()
            .gap(u(4.))
            .child(div().flex_none().occlude().child(back))
            .child(div().flex_1().min_w_0().children(title))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(u(4.))
                    .occlude()
                    .children(cast)
                    .when(barred, |it| it.child(sound).child(settings))
                    .child(more),
            );

        let (sign, name) = match (over, playing) {
            (true, false) => ("rotate-ccw", "Play again"),
            (_, true) => ("pause", "Pause"),
            _ => ("play", "Play"),
        };
        let play = control("play", sign, name)
            .sized(72., 40.)
            .focus(&self.first)
            .on_click(cx.listener(|player, _, _, cx| player.play_pause(cx)));
        let steps = live && !guest;
        let previous = (steps && !facts.lone).then(|| {
            control("previous", "skip-back", "Previous episode")
                .sized(52., 28.)
                .off(facts.previous.is_none())
                .on_click(cx.listener(|player, _, _, cx| player.previous(cx)))
        });
        let next = (steps && (!facts.lone || facts.next.is_some())).then(|| {
            control("next", "skip-forward", "Next episode")
                .sized(52., 28.)
                .off(facts.next.is_none())
                .on_click(cx.listener(|player, _, _, cx| player.next(By::Button, cx)))
        });
        let centre = (clear && barred).then(|| {
            let row = div().flex().items_center().gap(u(if wide { 44. } else { 28. }));
            let row = if self.jumping { row.invisible() } else { row.occlude() };
            let row = row.on_scroll(cx.listener(|player, event, window, cx| player.slid(event, window, cx)));
            let row = row.children(previous).child(play).children(next);
            div().absolute().inset_0().flex().items_center().justify_center().child(row)
        });

        let (at, right) = self.times(cx);
        let ring = crate::parts::ring(&look);
        let time = div()
            .id("time")
            .role(Role::Button)
            .aria_label(if self.show_length { "Show the time left" } else { "Show the length" })
            .tab_index(0)
            .h(u(ROW))
            .px(u(8.))
            .flex()
            .flex_none()
            .items_center()
            .gap(u(5.))
            .rounded(u(8.))
            .label_words()
            .focus_visible(move |it| it.shadow(ring))
            .on_mouse_down(gpui::MouseButton::Left, |_, window, _| window.prevent_default())
            .on_click(cx.listener(|player, _, _, cx| {
                cx.stop_propagation();
                player.show_length = !player.show_length;
                cx.notify();
            }))
            .child(div().text_color(white()).child(at))
            .child(div().text_color(glass(0.7)).child(format!("/ {right}")));
        let episodes = (live && wide && !docked).then(|| {
            let (sign, name) = facts.panel();
            control("episodes", sign, name)
                .words(Some(SharedString::from(name)))
                .opens(false)
                .on_click(cx.listener(|player, _, window, cx| player.toggle_dock(window, cx)))
        });
        let (sign, name) = if wide { ("minimize", "Leave full screen") } else { ("maximize", "Full screen") };
        let full = control("full-screen", sign, name)
            .on_click(cx.listener(|player, _, window, cx| player.turn_phone(window, cx)));
        let bottom = barred.then(|| {
            div()
                .absolute()
                .bottom(u(if wide { 8. } else { 0. }))
                .left_0()
                .right_0()
                .occlude()
                .px(u(side))
                .flex()
                .flex_col()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .h(u(ROW))
                        .child(time)
                        .child(div().flex_1())
                        .children(chat)
                        .children(episodes)
                        .child(full),
                )
                .child(div().px(u(8.)).flex().items_center().child(self.seek.clone()))
        });
        div()
            .absolute()
            .inset_0()
            .child(div().absolute().inset_0().bg(black().opacity(if look.plain { 0.7 } else { 0.45 })))
            .children(centre)
            .child(top)
            .children(bottom)
    }

    pub fn phone_small(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let look = look::of(cx).clone();
        let (whole_wide, whole_tall) = viewport(window);
        let end = self.end_words(cx);
        let asks = end.as_ref().map(|end| end.kind).filter(|kind| *kind != End::Over);
        let under = if asks.is_some() { ANSWERS } else { 0. };
        let room = if docked() { DOCK_ROOM } else { SIDE };
        let top = whole_tall - room.max(toast::raised(cx)) - SMALL - under;
        let (tall, wide) = (SMALL - 2. * INSET, ((SMALL - 2. * INSET) * 16. / 9.).round());
        let bar = (whole_wide - rail() - 2. * SIDE).min(WIDEST);
        let left = ((whole_wide + rail() - bar) / 2.).round();
        let to = [left + INSET, top + INSET, wide, tall];
        let (spot, landed) = self.fly(Shape::Small, to, window, cx);
        let moving = landed < 1.;
        let core = self.core.read(cx);
        let status = core.status();
        let waits = core.waits(cx).is_some_and(|(passed, _)| passed >= super::core::RING_AFTER);
        let waits = waits || core.starting(cx).is_some();
        let part = if status.length > 0. { (status.seconds / status.length).clamp(0., 1.) as f32 } else { 0. };
        let (title, line, wrong) = self.small_lines(end.as_ref(), cx);
        let player = cx.entity();
        let opens = div()
            .id("small-picture")
            .absolute()
            .inset_0()
            .on_click(cx.listener(|player, _, window, cx| player.enlarge(window, cx)));
        let picture = div()
            .absolute()
            .left(u(spot[0]))
            .top(u(spot[1]))
            .w(u(spot[2]))
            .h(u(spot[3]))
            .bg(black())
            .child(deferred(opens).with_priority(LAYER))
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
            .when(waits, |it| {
                let ring = div().absolute().inset_0().flex().items_center().justify_center();
                it.child(deferred(ring.child(spinner("small-ring", 24., white()))).with_priority(LAYER))
            });
        let (sign, name) = if status.playing { ("pause", "Pause") } else { ("play", "Play") };
        let words = div()
            .id("small-title")
            .role(Role::Button)
            .aria_label(format!("Back to {title}"))
            .tab_index(0)
            .flex_1()
            .min_w_0()
            .h_full()
            .pl(u(wide + INSET + 10.))
            .flex()
            .flex_col()
            .justify_center()
            .on_click(cx.listener(|player, _, window, cx| player.enlarge(window, cx)))
            .child(div().label_words().text_color(look.text).truncate().child(title))
            .child(div().small_words().text_color(if wrong { look.wait } else { look.muted }).truncate().child(line))
            .test_support();
        let row = div()
            .relative()
            .h(u(SMALL))
            .pr(u(4.))
            .flex()
            .items_center()
            .child(words)
            .child(icon_button("small-play", sign, name).on_click(cx.listener(|player, _, window, cx| {
                match player.core.read(cx).tv().is_some_and(|tv| tv.phase.over()) {
                    true => player.enlarge(window, cx),
                    false => player.play_pause(cx),
                }
            })))
            .child(
                icon_button("small-close", "x", "Stop the episode")
                    .on_click(cx.listener(|player, _, window, cx| player.stop(window, cx))),
            );
        let answers = asks.map(|kind| {
            let play = kind.yes().map(|words| {
                let play = cx.listener(move |player, _, _, cx| player.go_on(kind, cx));
                div().flex_1().child(button("small-next", words).main().wide().on_click(play))
            });
            let by = if kind == End::Asked { super::ending::STAYED } else { "small" };
            let close = button("small-dismiss", kind.no())
                .wide()
                .on_click(cx.listener(move |player, _, window, cx| player.dismiss(by, window, cx)));
            div().h(u(ANSWERS)).px(u(8.)).flex().gap(u(8.)).children(play).child(div().flex_1().child(close))
        });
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
                    .w(u(bar))
                    .h(u(SMALL + under))
                    .track_focus(&self.focus)
                    .occlude()
                    .opacity(landed)
                    .rounded(u(14.))
                    .overflow_hidden()
                    .bg(look.float)
                    .border_1()
                    .border_color(look.line)
                    .shadow(look.floating())
                    .text_color(look.text)
                    .child(row)
                    .children(answers)
                    .child(div().absolute().left_0().bottom_0().h(u(2.)).w(relative(part)).bg(look.accent))
                    .test_support(),
            )
            .child(picture)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_keyboard_never_counts_as_turning_the_phone() {
        let upright = Held::default().now(480., 1000., false);
        let typing = upright.now(480., 470., true);
        assert!(!upright.sideways && !typing.sideways && !typing.now(480., 490., true).sideways);
        assert!(typing.now(1000., 200., true).sideways);
        assert!(upright.now(480., 400., false).sideways);
    }

    #[test]
    fn full_screen_works_on_a_screen_that_does_not_turn() {
        let asked = |sideways, fills| Some(Asked { sideways, fills });
        assert_eq!((fills(None, true), fills(None, false)), (true, false));
        assert!(fills(asked(false, true), false));
        assert!(!fills(asked(true, false), true));
        assert!(fills(asked(false, true), true));
        assert!(!fills(asked(true, false), false));
        assert!(goes_back(None, true, true));
        assert!(!goes_back(None, true, false));
        assert!(goes_back(asked(false, true), false, false));
        assert!(!goes_back(asked(true, false), true, false));
    }

    #[test]
    fn the_picture_leaves_room_for_the_episodes() {
        assert_eq!(picture_tall(393., 805., Card::None), 221.);
        assert_eq!(picture_tall(393., 805., Card::Usual), 340.);
        assert_eq!(picture_tall(393., 805., Card::Tv), 480.);
        assert_eq!(picture_tall(700., 500., Card::None), 300.);
    }
}
