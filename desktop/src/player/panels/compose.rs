use std::rc::Rc;

use gpui::prelude::*;
use gpui::{
    Context, Div, Entity, EventEmitter, FocusHandle, Focusable, KeyDownEvent, Keystroke, Role, SharedString, Window,
    div, relative,
};
use gpui_kit::TestSupportExt as _;
use gpui_kit::component::input::{InputEvent, InputState};

use super::ClosePanel;
use super::chat::wide_chat;
use super::emoji::{self, Seat};
use super::faces::{TRAY, Took, tray, tray_across, walked};
use super::room::{self, Session};
use crate::look::{self, Look, Words as _, u};
use crate::parts::button::icon_button;
use crate::parts::controls::field;
use crate::parts::settle::settle;
use crate::parts::{TARGET, icon, layers, on_phone, tip};
use crate::rules::room::{LONGEST_MESSAGE, REACTIONS};
use crate::server::room_board::Status;

const BACK_SOON: &str = "You can send once you're back";
const LEAST_FIELD: f32 = 240.;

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
    seat: Seat,
    emoji: Option<u64>,
    last: String,
    low: bool,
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
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(hint).default_value(draft.clone()));
        cx.subscribe_in(&input, window, |composer, input, event: &InputEvent, window, cx| match event {
            InputEvent::Change => {
                let typed = input.read(cx).value().to_string();
                let fits = cut(&typed);
                composer.last.clone_from(&fits);
                if fits != typed {
                    input.update(cx, |input, cx| input.set_value(fits.clone(), window, cx));
                }
                let shows = composer.emoji.is_some();
                composer.session.update(cx, |session, cx| {
                    session.draft = fits;
                    if shows {
                        cx.notify();
                    }
                });
                cx.notify();
            }
            InputEvent::PressEnter { .. } => composer.send(cx),
            _ => {}
        })
        .detach();
        cx.observe_in(&session, window, |composer, session, window, cx| {
            let draft = session.read(cx).draft.clone();
            if composer.last != draft {
                composer.last.clone_from(&draft);
                composer.input.update(cx, |input, cx| input.set_value(draft, window, cx));
            }
            if composer.away(cx) {
                composer.close_emoji(window, cx);
            }
            cx.notify();
        })
        .detach();
        cx.on_release_in(window, |composer, window, cx| composer.close_emoji(window, cx)).detach();
        Self {
            session,
            input,
            hint,
            wide: None,
            quick: cx.focus_handle().tab_stop(true),
            quick_at: 0,
            seat: Seat::default(),
            emoji: None,
            last: draft,
            low: false,
        }
    }

    pub fn fits(&mut self, low: bool, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.low, low) != low {
            cx.notify();
        }
    }

    fn close_emoji(&mut self, window: &mut Window, cx: &mut gpui::App) {
        if let Some(id) = self.emoji.take() {
            window.defer(cx, move |window, cx| {
                layers::close_one(id, window, cx);
            });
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

    fn open_emoji(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let view = cx.weak_entity();
        let put: Took = Rc::new(move |emoji, _, window, cx| {
            view.update(cx, |composer, cx| composer.input.update(cx, |input, cx| input.insert(emoji, window, cx))).ok();
        });
        let id = emoji::write(put, self.seat.place(), window, cx);
        let view = cx.weak_entity();
        let closed = move |window: &mut Window, cx: &mut gpui::App| {
            view.update(cx, |composer, cx| {
                composer.emoji = None;
                if !on_phone() {
                    composer.focus(window, cx);
                }
                cx.notify();
            })
            .ok();
        };
        layers::when_closed(id, closed, window, cx);
        self.emoji = Some(id);
        cx.notify();
    }

    pub fn drop_reply(&self, cx: &mut Context<Self>) -> bool {
        self.session.update(cx, |session, cx| session.drop_reply(cx))
    }

    fn room_for(&self, window: &Window) -> f32 {
        self.wide.map_or_else(|| wide_chat(window), |wide| wide(window))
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

    fn replying(&self, look: &Look, cx: &mut Context<Self>) -> Option<Div> {
        let session = self.session.read(cx);
        let (quote, board) = (session.reply()?, session.board()?);
        let whose = if board.quotes_me(quote) { "yourself" } else { &quote.from };
        let words = SharedString::from(format!("Replying to {whose}"));
        let text = quote.text.clone();
        let drop_it = cx.listener(|composer, _: &gpui::ClickEvent, window, cx| {
            composer.drop_reply(cx);
            if !on_phone() {
                composer.focus(window, cx);
            }
        });
        let row = div()
            .id("replying")
            .role(Role::Status)
            .aria_label(format!("{words}: {text}"))
            .flex()
            .items_center()
            .gap(u(8.))
            .h(u(TARGET))
            .pl(u(12.))
            .rounded(u(10.))
            .bg(look.control)
            .when(look.outline > 0., |row| row.border_1().border_color(look.line))
            .child(icon("reply").flex_none().size(u(16.)).text_color(look.accent_text))
            .child(div().flex_none().max_w(relative(0.5)).truncate().small_words().text_color(look.text).child(words))
            .child(div().flex_1().min_w_0().truncate().small_words().text_color(look.muted).child(text))
            .child(icon_button("drop-reply", "x", "Don't reply").plain().on_click(drop_it))
            .test_support();
        Some(div().pb(u(8.)).child(row))
    }
}

impl Render for Composer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = look::of(cx).clone();
        let away = self.away(cx);
        let empty = self.session.read(cx).draft.trim().is_empty();
        let by_keys = window.last_input_was_keyboard();
        let quick_at = Some(self.quick_at).filter(|_| by_keys && self.quick.is_focused(window));
        let view = cx.weak_entity();
        let react: Took = Rc::new(move |emoji, more, _, cx| {
            view.update(cx, |composer, cx| composer.react(emoji, more, cx)).ok();
        });
        let send = cx.listener(|composer, _: &gpui::ClickEvent, _, cx| composer.send(cx));
        let open = cx.listener(|composer, _: &gpui::ClickEvent, window, cx| composer.open_emoji(window, cx));
        let why = away.then(|| SharedString::from(BACK_SOON));
        let in_a_row = self.wide.is_some();
        let reply = self.replying(&look, cx);
        let replies = reply.is_some();
        let reply = settle("reply-slot", replies, div().children(reply));
        let quick = div()
            .id("quick-reactions")
            .role(Role::Group)
            .aria_label("Reactions")
            .track_focus(&self.quick)
            .on_key_down(cx.listener(Self::quick_key))
            .map(|quick| if in_a_row { quick.flex_none().w(u(TRAY)).max_w_full() } else { quick.w_full().mb(u(8.)) })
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
                self.seat.around(
                    icon_button("emoji", "face-slightly-smiling", "Emoji")
                        .plain()
                        .on(self.emoji.is_some())
                        .opens(self.emoji.is_some())
                        .off(why.clone())
                        .on_click(open),
                ),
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
            .when(replies, |all| {
                all.on_action(cx.listener(|composer, _: &ClosePanel, _, cx| {
                    if !composer.drop_reply(cx) {
                        cx.propagate();
                    }
                }))
            })
            .map(|all| match in_a_row {
                true => {
                    all.child(reply).child(div().flex().flex_wrap().items_center().gap(u(8.)).child(quick).child(write))
                }
                false => all.children((!self.low).then_some(quick)).child(reply).child(write),
            })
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
