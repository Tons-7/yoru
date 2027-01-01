use std::rc::Rc;

use gpui::prelude::*;
use gpui::{
    Context, Entity, EventEmitter, FocusHandle, Focusable, KeyDownEvent, Keystroke, Role, SharedString, Window, div,
};
use gpui_kit::TestSupportExt as _;
use gpui_kit::component::input::{InputEvent, InputState};

use super::ClosePanel;
use super::chat::wide_chat;
use super::faces::{TRAY, Took, across, cells, tray, tray_across, walked};
use super::room::{self, Session};
use crate::look::{self, u};
use crate::parts::button::icon_button;
use crate::parts::controls::field;
use crate::parts::settle::settle;
use crate::parts::{on_phone, tip};
use crate::rules::room::{EMOJI, LONGEST_MESSAGE, REACTIONS};
use crate::server::room_board::Status;

const BACK_SOON: &str = "You can send once you're back";
const LEAST_FIELD: f32 = 240.;
const IN_CHAT: usize = 8;
const IN_A_ROW: usize = 12;

pub enum Told {
    Sent,
    Reacted { more: bool },
}

pub struct Composer {
    session: Entity<Session>,
    input: Entity<InputState>,
    hint: &'static str,
    wide: Option<fn(&Window) -> f32>,
    quick: FocusHandle,
    quick_at: usize,
    grid: FocusHandle,
    grid_at: usize,
    emoji: bool,
}

impl EventEmitter<Told> for Composer {}

fn cut(text: &str) -> String {
    let mut left = LONGEST_MESSAGE;
    let fits = |letter: &char| match left.checked_sub(letter.len_utf16()) {
        Some(rest) => {
            left = rest;
            true
        }
        None => false,
    };
    text.chars().take_while(fits).collect()
}

pub fn presses(press: &Keystroke) -> bool {
    matches!(press.key.as_str(), "enter" | "space")
}

pub fn walks(press: &Keystroke) -> bool {
    let held = press.modifiers;
    !held.control && !held.alt && !held.platform
}

impl Composer {
    pub fn new(hint: &'static str, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let session = room::session(cx);
        let draft = session.read(cx).draft.clone();
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(hint).default_value(draft));
        cx.subscribe_in(&input, window, |composer, input, event: &InputEvent, window, cx| match event {
            InputEvent::Change => {
                let typed = input.read(cx).value().to_string();
                let fits = cut(&typed);
                if fits != typed {
                    input.update(cx, |input, cx| input.set_value(fits.clone(), window, cx));
                }
                composer.session.update(cx, |session, _| session.draft = fits);
                cx.notify();
            }
            InputEvent::PressEnter { .. } => composer.send(cx),
            _ => {}
        })
        .detach();
        cx.observe_in(&session, window, |composer, session, window, cx| {
            let draft = session.read(cx).draft.clone();
            if composer.input.read(cx).value().as_ref() != draft {
                composer.input.update(cx, |input, cx| input.set_value(draft, window, cx));
            }
            cx.notify();
        })
        .detach();
        Self {
            session,
            input,
            hint,
            wide: None,
            quick: cx.focus_handle().tab_stop(true),
            quick_at: 0,
            grid: cx.focus_handle().tab_stop(true),
            grid_at: 0,
            emoji: false,
        }
    }

    pub fn in_a_row(self, wide: fn(&Window) -> f32) -> Self {
        Self { wide: Some(wide), ..self }
    }

    pub fn focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.input.update(cx, |input, cx| input.focus(window, cx));
    }

    pub fn typing(&self, window: &Window, cx: &gpui::App) -> bool {
        self.input.focus_handle(cx).is_focused(window)
    }

    pub fn field(&self, cx: &gpui::App) -> FocusHandle {
        self.input.focus_handle(cx)
    }

    fn away(&self, cx: &gpui::App) -> bool {
        self.session.read(cx).board().is_none_or(|board| board.status != Status::In)
    }

    fn send(&mut self, cx: &mut Context<Self>) {
        if self.away(cx) || self.session.read(cx).draft.trim().is_empty() {
            return;
        }
        let text = self.session.read(cx).draft.clone();
        self.session.update(cx, |session, cx| session.say(&text, cx));
        cx.emit(Told::Sent);
    }

    fn react(&mut self, emoji: &str, more: bool, cx: &mut Context<Self>) {
        if !self.away(cx) {
            self.session.update(cx, |session, cx| session.react(emoji, cx));
            cx.emit(Told::Reacted { more });
        }
    }

    fn put(&mut self, emoji: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.input.update(cx, |input, cx| input.insert(emoji, window, cx));
        if !on_phone() && !window.last_input_was_keyboard() {
            self.focus(window, cx);
        }
    }

    fn turn_emoji(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.fold_emoji(window, cx) {
            return;
        }
        (self.emoji, self.grid_at) = (true, 0);
        if window.last_input_was_keyboard() {
            self.grid.focus(window, cx);
        }
        cx.notify();
    }

    pub fn fold_emoji(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !std::mem::take(&mut self.emoji) {
            return false;
        }
        if self.grid.is_focused(window) {
            self.focus(window, cx);
        }
        cx.notify();
        true
    }

    fn room_for(&self, window: &Window) -> f32 {
        self.wide.map_or_else(|| wide_chat(window), |wide| wide(window))
    }

    fn grid_across(&self, window: &Window) -> usize {
        across(self.room_for(window), if self.wide.is_some() { IN_A_ROW } else { IN_CHAT })
    }

    fn quick_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let press = &event.keystroke;
        if !walks(press) || !self.quick.is_focused(window) {
            return;
        }
        if presses(press) {
            self.react(REACTIONS[self.quick_at], press.modifiers.shift, cx);
        } else {
            let across = tray_across(self.room_for(window));
            let Some(to) = walked(self.quick_at, &press.key, REACTIONS.len(), across) else { return };
            self.quick_at = to;
        }
        cx.stop_propagation();
        cx.notify();
    }

    fn grid_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let press = &event.keystroke;
        if !walks(press) || !self.grid.is_focused(window) {
            return;
        }
        if presses(press) {
            self.put(EMOJI[self.grid_at], window, cx);
        } else {
            let Some(to) = walked(self.grid_at, &press.key, EMOJI.len(), self.grid_across(window)) else { return };
            self.grid_at = to;
        }
        cx.stop_propagation();
        cx.notify();
    }
}

impl Render for Composer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = look::of(cx).clone();
        let away = self.away(cx);
        let empty = self.session.read(cx).draft.trim().is_empty();
        let by_keys = window.last_input_was_keyboard();
        let quick_at = Some(self.quick_at).filter(|_| by_keys && self.quick.is_focused(window));
        let grid_at = Some(self.grid_at).filter(|_| by_keys && self.grid.is_focused(window));
        let view = cx.weak_entity();
        let react: Took = Rc::new(move |emoji, more, _, cx| {
            view.update(cx, |composer, cx| composer.react(emoji, more, cx)).ok();
        });
        let view = cx.weak_entity();
        let put: Took = Rc::new(move |emoji, _, window, cx| {
            view.update(cx, |composer, cx| composer.put(emoji, window, cx)).ok();
        });
        let send = cx.listener(|composer, _: &gpui::ClickEvent, _, cx| composer.send(cx));
        let open = cx.listener(|composer, _: &gpui::ClickEvent, window, cx| composer.turn_emoji(window, cx));
        let why = away.then(|| SharedString::from(BACK_SOON));
        let in_a_row = self.wide.is_some();
        let grid = self.emoji.then(|| {
            div()
                .id("emoji-grid")
                .role(Role::Group)
                .aria_label("Emoji")
                .track_focus(&self.grid)
                .on_key_down(cx.listener(Self::grid_key))
                .pb(u(8.))
                .child(cells("emoji", &EMOJI, self.grid_across(window), grid_at, |_| false, &look, &put))
                .test_support()
        });
        let quick = div()
            .id("quick-reactions")
            .role(Role::Group)
            .aria_label("Reactions")
            .track_focus(&self.quick)
            .on_key_down(cx.listener(Self::quick_key))
            .map(|quick| if in_a_row { quick.flex_none().w(u(TRAY)).max_w_full() } else { quick.w_full() })
            .when(away, |quick| quick.opacity(0.4))
            .when(in_a_row && !on_phone(), |quick| quick.tooltip(tip("Hold Shift to send more")))
            .child(tray("react", self.room_for(window), quick_at, |_| false, &look, &react))
            .test_support();
        let write = div()
            .flex()
            .items_center()
            .gap(u(4.))
            .map(|write| if in_a_row { write.flex_1().min_w(u(LEAST_FIELD)) } else { write.w_full() })
            .child(
                icon_button("emoji", "face-slightly-smiling", "Emoji")
                    .plain()
                    .on(self.emoji)
                    .opens(self.emoji)
                    .off(why.clone())
                    .on_click(open),
            )
            .child(
                div().flex_1().min_w_0().child(
                    field("message", &self.input, if away { BACK_SOON } else { self.hint })
                        .off(why.clone().map(|_| SharedString::default())),
                ),
            )
            .child(
                icon_button("send", "send", "Send")
                    .main()
                    .off(why.or_else(|| empty.then(|| "Write something first".into())))
                    .on_click(send),
            );
        div()
            .w_full()
            .when(self.emoji, |all| {
                all.on_action(cx.listener(|composer, _: &ClosePanel, window, cx| {
                    if !composer.fold_emoji(window, cx) {
                        cx.propagate();
                    }
                }))
            })
            .child(settle("emoji-slot", self.emoji, div().children(grid)))
            .child(
                div()
                    .flex()
                    .gap(u(8.))
                    .map(|all| if in_a_row { all.flex_wrap().items_center() } else { all.flex_col() })
                    .child(quick)
                    .child(write),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_messages_are_cut_between_letters() {
        assert_eq!(cut("short"), "short");
        assert_eq!(cut(&"a".repeat(600)).len(), 500);
        assert_eq!(cut(&"😂".repeat(300)).chars().count(), 250);
    }

    #[test]
    fn plain_keys_walk_and_press() {
        let key = |text: &'static str| Keystroke::parse(text).unwrap();
        assert!(presses(&key("enter")) && presses(&key("shift-space")) && !presses(&key("a")));
        assert!(walks(&key("shift-enter")) && !walks(&key("ctrl-left")) && !walks(&key("alt-left")));
    }
}
