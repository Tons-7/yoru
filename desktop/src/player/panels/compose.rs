use std::rc::Rc;

use gpui::prelude::*;
use gpui::{Context, Entity, EventEmitter, FocusHandle, Focusable, SharedString, Window, div};
use gpui_kit::component::input::{InputEvent, InputState};

use super::faces::{Took, grid, quick};
use super::room::{self, Session};
use crate::look::{self, u};
use crate::parts::button::icon_button;
use crate::parts::controls::field;
use crate::rules::room::LONGEST_MESSAGE;
use crate::server::room_board::Status;

const BACK_SOON: &str = "You can send once you're back";

pub enum Told {
    Sent,
    Reacted { more: bool },
}

pub struct Composer {
    session: Entity<Session>,
    input: Entity<InputState>,
    hint: &'static str,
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
        Self { session, input, hint, emoji: false }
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
}

impl Render for Composer {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = look::of(cx).clone();
        let away = self.away(cx);
        let empty = self.session.read(cx).draft.trim().is_empty();
        let view = cx.weak_entity();
        let react: Took = Rc::new(move |emoji, more, _, cx| {
            view.update(cx, |composer, cx| {
                if !composer.away(cx) {
                    composer.session.update(cx, |session, cx| session.react(emoji, cx));
                    cx.emit(Told::Reacted { more });
                }
            })
            .ok();
        });
        let view = cx.weak_entity();
        let put: Took = Rc::new(move |emoji, _, window, cx| {
            view.update(cx, |composer, cx| composer.input.update(cx, |input, cx| input.insert(emoji, window, cx))).ok();
        });
        let send = cx.listener(|composer, _: &gpui::ClickEvent, _, cx| composer.send(cx));
        let open = cx.listener(|composer, _: &gpui::ClickEvent, _, cx| {
            composer.emoji = !composer.emoji;
            cx.notify();
        });
        let why = away.then(|| SharedString::from(BACK_SOON));
        div()
            .flex()
            .flex_col()
            .gap(u(4.))
            .when(self.emoji, |all| all.child(grid("emoji", true, |_| false, &look, &put)))
            .child(div().when(away, |row| row.opacity(0.4)).child(quick("react", |_| false, &look, &react)))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(u(4.))
                    .child(
                        icon_button("emoji", "face-slightly-smiling", "Emoji").plain().opens(self.emoji).on_click(open),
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
                    ),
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
}
