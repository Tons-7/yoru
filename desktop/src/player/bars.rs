use gpui::prelude::*;
use gpui::{AnyElement, App, Context, Role, SharedString, Window, black, div, px, white};
use gpui_kit::TestSupportExt as _;

use super::Player;
use super::bits::{control, glass, left_words, shade, volume_icon};
use super::filled;
use super::hands::JUMP;
use super::seek::Seek;
use crate::look::{self, Words, u};
use crate::nav;
use crate::parts::caption::{lights_room, moves_window, window_buttons};
use crate::parts::controls::slider;
use crate::parts::layers::{self, At};
use crate::parts::menu::Item;
use crate::parts::{BAR, motion, on_phone, ring, tip};
use crate::player::panels::{self, Which, keymap};
use crate::rules::keys::Action;
use crate::rules::library::clock_time;
use crate::rules::skipping::{part_at, part_name};
use crate::rules::watching::{By, Sleep};
use crate::state::places::{Place, Settings, Tab};
use crate::system::afloat;

const TOP: f32 = 96.;
const BOTTOM: f32 = 180.;
const WORDS_FROM: f32 = 1200.;
const VOLUME: f32 = 96.;
const SAY: &str = "Say something";
const SAYS_FROM: f32 = 520.;
const SAY_BESIDE_FROM: f32 = 736.;
const SAY_WORDS_FROM: f32 = 1300.;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Says {
    Nothing,
    Sign,
    Words,
}

impl Says {
    fn of(wide: f32, docked: bool) -> Self {
        match wide {
            wide if wide < if docked { SAY_BESIDE_FROM } else { SAYS_FROM } => Self::Nothing,
            wide if wide < SAY_WORDS_FROM => Self::Sign,
            _ => Self::Words,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Room {
    pub wide: f32,
    pub tall: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fit {
    Small,
    Middle,
    Large,
}

impl Room {
    pub fn fit(self) -> Fit {
        match self.wide {
            wide if wide < 760. => Fit::Small,
            wide if wide < 1100. => Fit::Middle,
            _ => Fit::Large,
        }
    }

    pub fn scale(self) -> f32 {
        if self.wide > 1800. { 1.25 } else { 1. }
    }

    pub fn side(self) -> f32 {
        match self.wide {
            wide if wide < 1100. => 12.,
            wide if wide > 1800. => 40.,
            _ => 24.,
        }
    }

    pub fn bar(self) -> f32 {
        Seek::row_height() + 56. * self.scale() + 12.
    }
}

fn with_key(words: &str, key: String) -> SharedString {
    if key.is_empty() { words.to_string().into() } else { format!("{words} ({key})").into() }
}

impl Player {
    fn window_buttons(&self, window: &Window, cx: &Context<Self>) -> impl IntoElement + use<> {
        let player = cx.weak_entity();
        let leave = move |window: &mut Window, cx: &mut App| {
            player.update(cx, |player, cx| player.full_screen(window, cx)).ok();
        };
        window_buttons(white(), glass(0.16), leave, window, cx)
    }

    pub fn top_bar(&self, room: Room, window: &Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let strip = self.panels.read(cx).holds_buttons(cx) && !window.is_fullscreen();
        let core = self.core.read(cx);
        let facts = core.facts().clone();
        let show = core.place().map(|place| place.show);
        let look = look::of(cx).clone();
        let ring = ring(&look);
        let scale = room.scale();
        let title = div()
            .id("show-title")
            .min_w_0()
            .rounded(u(8.))
            .px(u(8.))
            .strong_words()
            .text_size(u(18. * scale))
            .line_height(u(24. * scale))
            .text_color(white())
            .truncate()
            .child(facts.title.clone())
            .when(show.is_some() && !facts.title.is_empty(), |it| {
                it.role(Role::Link)
                    .aria_label(format!("Open {}", facts.title))
                    .tab_index(0)
                    .cursor_pointer()
                    .min_h(u(44.))
                    .flex()
                    .items_center()
                    .hover(|it| it.text_decoration_1().underline())
                    .focus_visible(move |it| it.shadow(ring))
                    .tooltip(tip("Open the show, the episode goes on in the corner"))
                    .on_mouse_down(gpui::MouseButton::Left, |_, window, _| window.prevent_default())
                    .on_click(cx.listener(|player, _, window, cx| {
                        cx.stop_propagation();
                        player.to_show(window, cx);
                    }))
            });
        let title = if show.is_some() { title.test_support().into_any_element() } else { title.into_any_element() };
        let line = match facts.beside.is_empty() {
            true => facts.line.clone(),
            false => format!("{} · {}", facts.line, facts.beside).into(),
        };
        let back = control("back", "arrow-left", "Back")
            .tip(with_key("Back", "Esc".into()))
            .on_click(cx.listener(|player, _, window, cx| player.leave(window, cx)));
        div()
            .id("top-bar")
            .absolute()
            .top_0()
            .left_0()
            .right_0()
            .h(u(TOP))
            .when(!look.plain, |it| it.bg(shade(180., 0.7)))
            .when(look.plain, |it| it.bg(look.page))
            .flex()
            .items_start()
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .items_center()
                    .ml(lights_room(window))
                    .pl(u(room.side()))
                    .pt(u(8.))
                    .gap(u(4.))
                    .child(back)
                    .child(
                        div().flex_1().min_w_0().flex().flex_col().child(div().flex().min_w_0().child(title)).child(
                            div()
                                .px(u(8.))
                                .mt(u(-8.))
                                .body_words()
                                .text_size(u(14. * scale))
                                .text_color(glass(0.75))
                                .truncate()
                                .child(line),
                        ),
                    ),
            )
            .child(moves_window(div().id("drag").h(u(BAR)).w(u(120.)).flex_none()))
            .when(!strip && !window.is_fullscreen(), |it| it.child(self.window_buttons(window, cx)))
    }

    pub fn times(&self, cx: &Context<Self>) -> (String, String) {
        let status = self.core.read(cx).seen();
        let at = self.seek.read(cx).shown_part().map_or(status.seconds, |part| part * status.length);
        let right = match status.length {
            length if length <= 0. => "0:00".into(),
            length if self.show_length => clock_time(length),
            length => left_words(at, length),
        };
        (clock_time(at), right)
    }

    fn part_here(&self, cx: &Context<Self>) -> Option<String> {
        let core = self.core.read(cx);
        let status = core.seen();
        let at = self.seek.read(cx).shown_part().map_or(status.seconds, |part| part * status.length);
        part_at(&core.skips(cx)?.ranges, at).map(|skip| part_name(&skip.kind))
    }

    fn time_button(&self, words: String, scale: f32, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let look = look::of(cx);
        let ring = ring(look);
        let name = if self.show_length { "Show the time left" } else { "Show the length" };
        div()
            .id("time")
            .role(Role::Button)
            .aria_label(name)
            .aria_value(words.clone())
            .tab_index(0)
            .flex_none()
            .h(u(44.))
            .min_w(u(56. * scale))
            .px(u(6.))
            .flex()
            .items_center()
            .justify_end()
            .rounded(u(8.))
            .cursor_pointer()
            .label_words()
            .text_size(u(14. * scale))
            .text_color(white())
            .focus_visible(move |it| it.shadow(ring))
            .tooltip(tip(name))
            .on_mouse_down(gpui::MouseButton::Left, |_, window, _| window.prevent_default())
            .on_click(cx.listener(|player, _, _, cx| {
                cx.stop_propagation();
                player.show_length = !player.show_length;
                cx.notify();
            }))
            .child(words)
            .test_support()
    }

    fn loud(&self, width: f32, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let (volume, muted) = self.core.read(cx).volume();
        let shown = if muted { 0. } else { volume * 100. };
        let view = cx.weak_entity();
        slider("volume", "Volume", shown, 0. ..=100.)
            .step(5.)
            .keeps_focus()
            .bare()
            .over_picture()
            .width(width)
            .words(|value| format!("{}%", value.round()).into())
            .on_change(move |value, _, cx| {
                view.update(cx, |player, cx| player.set_volume(value / 100., false, cx)).ok();
            })
    }

    fn volume(&self, fit: Fit, scale: f32, cx: &mut Context<Self>) -> AnyElement {
        let (volume, muted) = self.core.read(cx).volume();
        let key = keymap(cx).hint(Action::Mute);
        let sign = volume_icon(volume, muted);
        let mute = |id: &'static str| {
            control(id, sign, if muted { "Unmute" } else { "Mute" })
                .tip(with_key(if muted { "Unmute" } else { "Mute" }, key.clone()))
                .scale(scale)
        };
        if fit == Fit::Large {
            return div()
                .flex()
                .flex_none()
                .items_center()
                .gap(u(4.))
                .child(mute("mute").on_click(cx.listener(|player, _, _, cx| player.mute(cx))))
                .child(self.loud(VOLUME * scale, cx))
                .into_any_element();
        }
        let look = look::of(cx).clone();
        let open = self.volume_open;
        div()
            .relative()
            .flex_none()
            .child(control("volume-button", sign, "Volume").opens(open).scale(scale).on_click(cx.listener(
                |player, _, _, cx| {
                    player.volume_open = !player.volume_open;
                    cx.notify();
                },
            )))
            .when(open, |it| {
                it.child(
                    div()
                        .id("volume-box")
                        .occlude()
                        .on_any_mouse_down(|_, _, cx| cx.stop_propagation())
                        .on_click(|_, _, cx| cx.stop_propagation())
                        .absolute()
                        .bottom(u(56.))
                        .left(u(-8.))
                        .flex()
                        .items_center()
                        .gap(u(4.))
                        .pl(u(4.))
                        .pr(u(16.))
                        .h(u(56.))
                        .rounded(u(12.))
                        .bg(look.float)
                        .border_1()
                        .border_color(look.line)
                        .child(mute("mute").on_click(cx.listener(|player, _, _, cx| player.mute(cx))))
                        .child(self.loud(140., cx)),
                )
            })
            .into_any_element()
    }

    fn room_buttons(&self, room: Room, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let says = Says::of(room.wide, self.panels.read(cx).dock_open(cx));
        if room.wide < SAYS_FROM {
            return Vec::new();
        }
        let scale = room.scale();
        let Some(chat) = self.chat_button(scale, window, cx) else { return Vec::new() };
        let say = (says != Says::Nothing).then(|| {
            control("say-something", "pencil", SAY)
                .tip(with_key(SAY, keymap(cx).hint(Action::Say)))
                .words((says == Says::Words).then(|| SAY.into()))
                .scale(scale)
                .on_click(cx.listener(|player, _, window, cx| player.act(Action::Say, window, cx)))
                .into_any_element()
        });
        say.into_iter().chain([chat]).collect()
    }

    pub fn chat_button(&self, scale: f32, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (docked, inside) = (self.panels.read(cx).dock_open(cx), self.panels.read(cx).in_room(cx));
        if !inside {
            return None;
        }
        let look = look::of(cx).clone();
        let session = panels::room::session(cx);
        let unread = panels::chat::unread_words(session.read(cx));
        let risen = motion::here("unread-here", unread.is_some(), motion::QUICK, window, cx);
        let shown = docked && session.read(cx).seeing();
        let name = match &unread {
            _ if shown => "Hide chat".to_string(),
            Some(new) => format!("Show chat, {new} new"),
            None => "Show chat".to_string(),
        };
        let chat = control("room-chat", "message-circle", name.clone())
            .tip(with_key(&name, keymap(cx).hint(Action::Chat)))
            .on(shown)
            .scale(scale)
            .on_click(cx.listener(|player, _, window, cx| player.act(Action::Chat, window, cx)));
        let badge = unread.map(|new| {
            div()
                .absolute()
                .top(u(2. * scale))
                .right(u(0.))
                .h(u(18. * scale))
                .min_w(u(18. * scale))
                .px(u(4. * scale))
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .bg(look.accent)
                .text_color(look.on_accent)
                .text_size(u(11. * scale))
                .line_height(u(14. * scale))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .opacity(risen)
                .child(new)
        });
        Some(div().relative().flex_none().child(chat).children(badge).into_any_element())
    }

    pub fn bottom_bar(&self, room: Room, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let look = look::of(cx).clone();
        let in_room = self.panels.read(cx).in_room(cx);
        let room_buttons = self.room_buttons(room, window, cx);
        let solid = look.plain.then_some(look.page).or((!afloat::blends()).then(black));
        let (fit, scale) = (room.fit(), room.scale());
        let core = self.core.read(cx);
        let playing = core.seen().playing;
        let facts = core.facts().clone();
        let guest = core.room().guest();
        let live = core.place().is_some();
        let over = core.over();
        let (at, right) = self.times(cx);
        let part = self.part_here(cx).filter(|_| fit != Fit::Small);
        let keys = keymap(cx);
        let hint = |words: &str, action| with_key(words, keys.hint(action));
        let (sign, name) = match (over, playing) {
            (true, false) => ("rotate-ccw", "Play again"),
            (_, true) => ("pause", "Pause"),
            _ => ("play", "Play"),
        };
        let play = control("play", sign, name)
            .tip(hint(name, Action::Play))
            .sized(56., 28.)
            .scale(scale)
            .focus(&self.first)
            .on_click(cx.listener(|player, _, _, cx| player.play_pause(cx)));
        let jump = |id: &'static str, sign: &'static str, name: &'static str, action, by: f64| {
            control(id, sign, name)
                .inside("5")
                .tip(hint(name, action))
                .scale(scale)
                .on_click(cx.listener(move |player, _, _, cx| player.step(by, cx)))
        };
        let previous = (live && !guest && !facts.lone).then(|| {
            let known = facts.previous.is_some();
            let words = if known { facts.previous_words.clone() } else { "This is the first episode".into() };
            control("previous", "skip-back", "Previous episode")
                .tip(with_key(&words, if known { keys.hint(Action::Previous) } else { String::new() }))
                .off(!known)
                .scale(scale)
                .on_click(cx.listener(|player, _, _, cx| player.previous(cx)))
        });
        let next = (live && !guest && (!facts.lone || facts.next.is_some())).then(|| {
            let known = facts.next.is_some();
            let words = if known { facts.next_words.clone() } else { self.no_next(cx) };
            control("next", "skip-forward", "Next episode")
                .tip(with_key(&words, if known { keys.hint(Action::Next) } else { String::new() }))
                .off(!known)
                .scale(scale)
                .on_click(cx.listener(|player, _, _, cx| player.next(By::Button, cx)))
        });
        let panels = self.panels.read(cx);
        let (listed, tracks, tune) = (panels.lists(cx), panels.shows(Which::Tracks), panels.shows(Which::Settings));
        let words = |words: &'static str| (room.wide >= WORDS_FROM).then(|| SharedString::from(words));
        let episodes = (live && fit != Fit::Small).then(|| {
            let (sign, name) = facts.panel();
            control("episodes", sign, name)
                .tip(with_key(name, "E".into()))
                .words(words(name))
                .opens(listed)
                .scale(scale)
                .on_click(cx.listener(|player, _, window, cx| player.toggle_dock(window, cx)))
        });
        let sound = control("audio-subtitles", "captions", "Audio & subtitles")
            .tip(with_key("Audio & subtitles", "A".into()))
            .words(words("Audio & subtitles"))
            .opens(tracks)
            .scale(scale)
            .on_click(cx.listener(|player, _, window, cx| player.toggle(Which::Tracks, window, cx)));
        let left = self.core.read(cx).sleep(cx).minutes_left(crate::server::now_millis());
        let named = left.map_or("Settings".into(), |left| format!("Settings, sleep timer {left} min left"));
        let settings = control("player-settings", "sliders-horizontal", named.clone())
            .tip(with_key(&named, "O".into()))
            .words(left.map(|left| format!("{left}m").into()).or_else(|| words("Settings")))
            .opens(tune)
            .scale(scale)
            .on_click(cx.listener(|player, _, window, cx| player.toggle(Which::Settings, window, cx)));
        let together = (live && fit == Fit::Large && !in_room).then(|| {
            control("together", "users", "Watch together")
                .scale(scale)
                .on_click(cx.listener(|player, _, window, cx| player.watch_together(window, cx)))
        });
        let own = (live && fit != Fit::Small).then(|| {
            control("own-window", "picture-in-picture-2", "Picture in picture")
                .tip(with_key("Picture in picture", "W".into()))
                .scale(scale)
                .on_click(cx.listener(|player, _, window, cx| player.own_window(window, cx)))
        });
        let (sign, words) = match (window.is_fullscreen(), filled(window, cx)) {
            (true, _) => ("minimize", "Leave full screen"),
            (_, false) => ("maximize", "Full screen"),
            (_, true) => ("minimize", "Back to the page, the episode goes on in the corner"),
        };
        let full = control("full-screen", sign, words)
            .tip(hint(words, Action::FullScreen))
            .scale(scale)
            .on_click(cx.listener(|player, _, window, cx| player.full_screen(window, cx)));
        let more = div().relative().flex_none().child(super::bits::measure(&self.more)).child(
            control("more", "ellipsis", "More")
                .opens(false)
                .scale(scale)
                .on_click(cx.listener(move |player, _, window, cx| player.more_menu(fit, window, cx))),
        );
        let small = fit == Fit::Small;
        let jumps = (!small).then(|| {
            [
                jump("jump-back", "rotate-ccw", "Back 5 seconds", Action::Back5, -JUMP),
                jump("jump-forward", "rotate-cw", "Forward 5 seconds", Action::Forward5, JUMP),
            ]
        });
        let left_time = div()
            .flex_none()
            .min_w(u(48. * scale))
            .label_words()
            .text_size(u(14. * scale))
            .text_color(white())
            .relative()
            .children(part.map(|part| {
                div().absolute().left_0().bottom(u(28. * scale)).whitespace_nowrap().text_color(glass(0.75)).child(part)
            }))
            .child(at);
        div()
            .id("bottom-bar")
            .absolute()
            .bottom_0()
            .left_0()
            .right_0()
            .h(u(BOTTOM))
            .when(solid.is_none(), |it| it.bg(shade(0., 0.8)))
            .flex()
            .flex_col()
            .justify_end()
            .child(
                div()
                    .occlude()
                    .on_mouse_move(cx.listener(|player, event, _, cx| player.moved(event, cx)))
                    .on_click_quiet()
                    .when_some(solid, |it, solid| it.bg(solid))
                    .px(u(room.side()))
                    .pb(u(12.))
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(u(8.))
                            .child(left_time)
                            .child(self.seek.clone())
                            .child(self.time_button(right, scale, cx)),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(u(4.))
                            .child(play)
                            .children(jumps.into_iter().flatten())
                            .children(previous.filter(|_| fit == Fit::Large))
                            .children(next)
                            .child(self.volume(fit, scale, cx))
                            .child(div().flex_1())
                            .children(room_buttons)
                            .children(episodes)
                            .child(sound)
                            .child(settings)
                            .children(together)
                            .children(own)
                            .child(full)
                            .child(more),
                    ),
            )
    }

    pub fn sleeps(&self, cx: &App) -> Vec<Item> {
        let (sleep, now) = (self.core.read(cx).sleep(cx), crate::server::now_millis());
        let times = Sleep::MINUTES.map(|minutes| (Sleep::after(minutes, now), format!("{minutes} minutes")));
        std::iter::once((Sleep::Off, "Off".to_string()))
            .chain(times)
            .chain([(Sleep::EndOfEpisode, "End of episode".to_string())])
            .map(|(to, words)| {
                let core = self.core.clone();
                let chosen = match (sleep, to) {
                    (Sleep::At { minutes: now, .. }, Sleep::At { minutes, .. }) => now == minutes,
                    (now, to) => now == to,
                };
                Item::run(words, move |_, cx| core.update(cx, |core, cx| core.set_sleep(to, cx))).ticked(chosen)
            })
            .collect()
    }

    pub fn more_menu(&mut self, fit: Fit, window: &mut Window, cx: &mut Context<Self>) {
        let player = cx.weak_entity();
        let act = |words: &str, run: fn(&mut Self, &mut Window, &mut Context<Self>)| {
            let player = player.clone();
            Item::run(words.to_string(), move |window, cx| {
                player.update(cx, |player, cx| run(player, window, cx)).ok();
            })
        };
        let core = self.core.read(cx);
        let (live, guest) = (core.place().is_some(), core.room().guest());
        let facts = core.facts().clone();
        let keys = keymap(cx);
        let cannot = self.desk.read(cx).cannot.clone();
        let now = crate::server::now_millis();
        let (sleep, sleeps) = (core.sleep(cx), self.sleeps(cx));
        let mut items = Vec::new();
        if live && (fit != Fit::Large || on_phone()) {
            if !guest && !facts.lone && !on_phone() {
                items.push(
                    act("Previous episode", |player, _, cx| player.previous(cx))
                        .icon("skip-back")
                        .keys(keys.hint(Action::Previous))
                        .off(facts.previous.is_none().then(|| SharedString::from("This is the first episode"))),
                );
            }
            if fit == Fit::Small || on_phone() {
                let (sign, name) = facts.panel();
                if !on_phone() {
                    items.push(act(name, |player, window, cx| player.toggle_dock(window, cx)).icon(sign));
                }
                items.push(
                    act("Picture in picture", |player, window, cx| player.own_window(window, cx))
                        .icon("picture-in-picture-2")
                        .keys("W"),
                );
            }
            let chat = act("Show chat", |player, window, cx| player.watch_together(window, cx)).icon("message-circle");
            let say = act(SAY, |player, window, cx| player.act(Action::Say, window, cx)).icon("pencil");
            match (self.panels.read(cx).in_room(cx), fit == Fit::Small || on_phone()) {
                (true, true) => items.extend([chat, say.keys(keys.hint(Action::Say))]),
                (true, false) => {}
                _ => items
                    .push(act("Watch together", |player, window, cx| player.watch_together(window, cx)).icon("users")),
            }
            items.push(Item::line());
        }
        if live {
            items.push(
                act(release_words(core.by_hand()), |player, window, cx| player.choose_release(window, cx))
                    .icon("arrow-left-right")
                    .keys("R")
                    .off(cannot.release.clone()),
            );
        }
        items.push(act("From the start", |player, _, cx| player.seek_to(0., cx)).icon("rotate-ccw"));
        if !on_phone() {
            items.push(
                act("Focus", |player, window, cx| player.focus_only(window, cx))
                    .icon("eye")
                    .note("Hides the title and the panel")
                    .keys(keys.hint(Action::Focus))
                    .ticked(self.panels.read(cx).alone()),
            );
        }
        items.push(
            act("Screenshot", |player, _, cx| player.screenshot(cx))
                .icon("camera")
                .keys(keys.hint(Action::Screenshot))
                .off(cannot.screenshot.clone()),
        );
        items.push(Item::more("Sleep timer", sleeps).icon("timer").note(sleep.words(now)));
        items.push(
            act("Playback info", |player, window, cx| player.toggle(Which::Info, window, cx))
                .icon("info")
                .keys(keys.hint(Action::Info)),
        );
        if live && (!on_phone() || self.cannot_cast(cx).is_some()) {
            items.push(Item::line());
            items.push(
                act(super::televisions::NAME, |player, window, cx| player.cast(window, cx))
                    .icon("cast")
                    .off(self.cannot_cast(cx).map(SharedString::from)),
            );
        }
        if live && !on_phone() {
            let chosen = core.prefs(cx).map(|prefs| prefs.word("playback.player").to_string()).unwrap_or_default();
            let (words, inside) = outside_words(&chosen);
            items.push(match inside {
                true => act(words, |_, window, cx| outside_settings(window, cx)).icon("external-link"),
                false => act(words, |player, _, cx| player.open_outside(cx)).icon("external-link"),
            });
        }
        if !on_phone() {
            items.push(Item::line());
            let keys = act("Keyboard shortcuts", |_, window, cx| panels::keys::open(window, cx));
            items.push(keys.icon("keyboard").keys("?"));
        }
        layers::menu("", items, At::Above(self.more.get()), window, cx);
    }

    pub fn to_show(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(show) = self.core.read(cx).place().map(|place| place.show) else { return };
        self.end_full_screen(window);
        self.keep_going(cx);
        nav::open(Place::Show(show), window, cx);
    }
}

pub fn outside_words(player: &str) -> (&'static str, bool) {
    match player {
        "mpv" => ("Open in mpv", false),
        "vlc" => ("Open in VLC", false),
        _ => ("Use mpv or VLC instead…", true),
    }
}

pub fn outside_settings(window: &mut Window, cx: &mut App) {
    let settings = Settings { tab: Some(Tab::Playback), row: "playback.player".into(), ..Settings::default() };
    nav::open(Place::Settings(settings), window, cx);
}

pub fn release_words(by_hand: bool) -> &'static str {
    if by_hand { "Release chosen" } else { "Choose release" }
}

pub trait QuietClick {
    fn on_click_quiet(self) -> gpui::Stateful<gpui::Div>;
}

impl QuietClick for gpui::Div {
    fn on_click_quiet(self) -> gpui::Stateful<gpui::Div> {
        self.id("controls")
            .on_any_mouse_down(|_, _, cx| cx.stop_propagation())
            .on_click(|_, _, cx| cx.stop_propagation())
            .min_h(px(1.))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn room(wide: f32) -> Room {
        Room { wide, tall: 700. }
    }

    #[test]
    fn the_bar_fits_the_picture_and_not_the_window() {
        assert_eq!([700., 900., 1360., 2560.].map(|wide| room(wide).fit()), {
            [Fit::Small, Fit::Middle, Fit::Large, Fit::Large]
        });
        assert_eq!([900., 1360., 2560.].map(|wide| room(wide).side()), [12., 24., 40.]);
        assert_eq!((room(1360.).scale(), room(2560.).scale()), (1., 1.25));
    }

    #[test]
    fn say_something_gives_way_when_the_bar_is_narrow() {
        assert_eq!([500., 700., 1200., 1360.].map(|wide| Says::of(wide, false)), {
            [Says::Nothing, Says::Sign, Says::Sign, Says::Words]
        });
        assert_eq!([700., 1000., 1307.].map(|wide| Says::of(wide, true)), [Says::Nothing, Says::Sign, Says::Words]);
    }

    #[test]
    fn tips_name_their_key_when_there_is_one() {
        assert_eq!(with_key("Mute", "M".into()).as_ref(), "Mute (M)");
        assert_eq!(with_key("Mute", String::new()).as_ref(), "Mute");
    }
}
