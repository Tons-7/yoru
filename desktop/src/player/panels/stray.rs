use gpui::prelude::*;
use gpui::{App, Context, Entity, FocusHandle, Focusable, Window, div};

use super::desk::Desk;
use super::room;
use super::step::Step;
use crate::look::{self, Words as _, u};
use crate::parts::button::button;
use crate::parts::layers;
use crate::rules::room::{SUGGESTED, strayed_words};
use crate::server::rooms::Act;
use crate::state::undo;

const TITLE: &str = "You're in a room";
const WIDTH: f32 = 480.;

struct Stray {
    step: Entity<Step>,
    desk: Entity<Desk>,
    focus: FocusHandle,
    id: u64,
    sending: bool,
}

impl Focusable for Stray {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

pub fn ask(step: Entity<Step>, desk: Entity<Desk>, window: &mut Window, cx: &mut App) -> u64 {
    let own = step.clone();
    let view = cx.new(|cx| Stray { step, desk, focus: cx.focus_handle(), id: 0, sending: false });
    let id = layers::dialog(TITLE, view.clone(), WIDTH, window, cx);
    view.update(cx, |view, _| view.id = id);
    let closed = move |_: &mut Window, cx: &mut App| {
        own.update(cx, |step, cx| {
            if step.settled() {
                step.back(cx);
            }
        });
    };
    layers::when_closed(id, closed, window, cx);
    id
}

impl Stray {
    fn close(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.step.update(cx, |step, _| step.settled());
        let id = self.id;
        window.defer(cx, move |window, cx| {
            layers::close_one(id, window, cx);
        });
    }

    fn lead(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close(window, cx);
        self.step.update(cx, |step, cx| step.lead(window, cx));
    }

    fn back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close(window, cx);
        self.step.update(cx, |step, cx| step.back(cx));
    }

    fn leave(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close(window, cx);
        room::session(cx).update(cx, |session, cx| session.leave(cx));
        self.step.update(cx, |step, cx| step.go_on(cx));
    }

    fn suggest(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let playing = self.desk.read(cx).playing.clone();
        let act = Act::Suggest { anime_id: playing.show, episode: playing.episode, title: playing.title.to_string() };
        self.sending = true;
        let (view, own) = (cx.weak_entity(), window.window_handle());
        let session = room::session(cx);
        session.update(cx, |session, cx| {
            session.act_then(
                act,
                move |_, arrived, cx| {
                    if arrived {
                        undo::say(SUGGESTED, cx);
                    }
                    cx.defer(move |cx| {
                        own.update(cx, |_, window, cx| {
                            view.update(cx, |view, cx| {
                                view.sending = false;
                                if arrived {
                                    view.back(window, cx);
                                }
                                cx.notify();
                            })
                            .ok();
                        })
                        .ok();
                    });
                },
                cx,
            );
        });
        cx.notify();
    }
}

impl Render for Stray {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = look::of(cx).clone();
        let session = room::session(cx);
        let session = session.read(cx);
        let can_pick = session.can_pick();
        let words =
            session.room().map(|room| strayed_words(&room.title, room.state.episode, can_pick)).unwrap_or_default();
        let playing = &self.desk.read(cx).playing;
        let this = match playing.title.is_empty() {
            true => format!("Episode {}", playing.episode),
            false => format!("{} · Episode {}", playing.title, playing.episode),
        };
        let first = match can_pick {
            true => button("stray-lead", "Play for everyone")
                .on_click(cx.listener(|view, _, window, cx| view.lead(window, cx))),
            false => button("stray-suggest", if self.sending { "Suggesting…" } else { "Suggest this to the room" })
                .busy(self.sending)
                .on_click(cx.listener(|view, _, window, cx| view.suggest(window, cx))),
        };
        div()
            .flex()
            .flex_col()
            .gap(u(16.))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(u(4.))
                    .child(div().body_words().text_color(look.body).child(words))
                    .child(div().small_words().text_color(look.muted).child(this)),
            )
            .child(
                div().flex().flex_wrap().gap(u(8.)).child(first.main().focus(&self.focus)).child(
                    button("stray-back", "Back to the room")
                        .on_click(cx.listener(|view, _, window, cx| view.back(window, cx))),
                ),
            )
            .child(
                div().flex().child(
                    button("stray-leave", "Leave the room and watch this")
                        .red()
                        .on_click(cx.listener(|view, _, window, cx| view.leave(window, cx))),
                ),
            )
    }
}
