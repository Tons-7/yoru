use std::time::Duration;

use gpui::prelude::*;
use gpui::{Context, Div, Entity, Role, Task, Window, div};
use gpui_kit::TestSupportExt as _;

use super::faces::avatar;
use super::kept;
use super::room::{self, OVERLAY, Session};
use crate::look::{self, Look, Words as _, u};
use crate::parts::{icon, motion};
use crate::rules::room::{Popup, Popups, only_emoji, waiting_short};
use crate::server::now_millis;
use crate::server::room_board::LineKind;

const EVERY: Duration = Duration::from_millis(250);
const COMES: Duration = Duration::from_millis(180);
const SLIDES: f32 = 16.;
pub const BIG: f32 = 1.3;
pub const ALL: usize = usize::MAX;

pub struct Over {
    session: Entity<Session>,
    popups: Popups,
    sits: u64,
    quiet: bool,
    size: f32,
    most: usize,
    ticking: Option<Task<()>>,
}

impl Over {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let session = room::session(cx);
        let seen = session.read(cx).board().and_then(|board| board.lines.back()).map_or(0, |line| line.id);
        cx.observe(&session, |over, _, cx| over.look(cx)).detach();
        let sits = session.read(cx).sits();
        Self { session, popups: Popups::new(seen), sits, quiet: false, size: 1., most: ALL, ticking: None }
    }

    pub fn quiet(&mut self, quiet: bool, cx: &mut Context<Self>) {
        if self.quiet != quiet {
            self.quiet = quiet;
            cx.notify();
        }
    }

    pub fn fit(&mut self, size: f32, most: usize, cx: &mut Context<Self>) {
        if (self.size, self.most) != (size, most) {
            (self.size, self.most) = (size, most);
            cx.notify();
        }
    }

    fn look(&mut self, cx: &mut Context<Self>) {
        let on = !self.quiet && kept::on(OVERLAY, true, cx);
        let session = self.session.read(cx);
        if self.sits != session.sits() {
            (self.sits, self.popups) = (session.sits(), Popups::new(0));
        }
        match session.board() {
            Some(board) => self.popups.update(&board.lines, on, now_millis()),
            None => self.popups = Popups::new(0),
        }
        let busy = !self.popups.shown().is_empty() || self.popups.more_words().is_some();
        self.ticking = busy.then(|| {
            cx.spawn(async move |over, cx| {
                cx.background_executor().timer(EVERY).await;
                over.update(cx, |over, cx| over.look(cx)).ok();
            })
        });
        cx.notify();
    }

    fn popup(&self, popup: &Popup, look: &Look, cx: &Context<Self>) -> Div {
        let (line, size) = (&popup.line, self.size);
        let face = avatar(&line.from, self.session.read(cx).picture_of(line), 28. * size, look);
        let bubble = bubble(size, look);
        match line.kind {
            LineKind::Event => {
                bubble.child(sized(div().min_w_0().small_words(), (13., 18.), size).child(line.text.clone()))
            }
            LineKind::React => {
                let times = (popup.count > 1).then(|| format!("×{}", popup.count));
                bubble
                    .child(face)
                    .child(sized(div(), (28., 32.), size).child(line.text.clone()))
                    .children(times.map(|times| sized(div().strong_words(), (15., 20.), size).child(times)))
            }
            LineKind::Chat => {
                let words = div().min_w_0().line_clamp(3);
                let words = match only_emoji(&line.text) {
                    true => sized(words, (26., 32.), size),
                    false => sized(words.body_words(), (14., 20.), size),
                };
                let from = sized(div().tiny_words(), (12., 16.), size).opacity(0.75).truncate();
                let board = self.session.read(cx).board();
                let quote = board.zip(line.reply.as_ref()).map(|(board, quote)| {
                    sized(div().tiny_words(), (12., 16.), size)
                        .flex()
                        .items_center()
                        .gap(u(4. * size))
                        .opacity(0.65)
                        .child(icon("reply").flex_none().size(u(12. * size)).text_color(gpui::white()))
                        .child(div().min_w_0().truncate().child(format!("{}: {}", board.quoted(quote), quote.text)))
                });
                let words = div()
                    .min_w_0()
                    .children(quote)
                    .child(from.child(line.from.clone()))
                    .child(words.child(line.text.clone()));
                bubble.child(face).child(words)
            }
        }
    }
}

fn sized(words: Div, (tall, line): (f32, f32), size: f32) -> Div {
    words.text_size(u(tall * size)).line_height(u(line * size))
}

fn bubble(size: f32, look: &Look) -> Div {
    div()
        .flex()
        .items_center()
        .gap(u(8. * size))
        .max_w(u(340. * size))
        .px(u(12. * size))
        .py(u(8. * size))
        .rounded(u(12. * size))
        .bg(gpui::black().opacity(if look.plain { 1. } else { 0.72 }))
        .text_color(gpui::white())
}

impl Render for Over {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = look::of(cx).clone();
        let size = self.size;
        let session = self.session.read(cx);
        let waiting = session
            .board()
            .and_then(|board| {
                let mine = board.me().map_or("", |me| me.name.as_str());
                waiting_short(&board.room.as_ref()?.state, &board.waiting_for, mine)
            })
            .filter(|_| !self.quiet);
        let all = if self.quiet { &[] } else { self.popups.shown() };
        let last = &all[all.len().saturating_sub(self.most)..];
        let made: Vec<_> = last.iter().map(|popup| (popup.line.id, self.popup(popup, &look, cx))).collect();
        let shown: Vec<Div> = made
            .into_iter()
            .map(|(id, popup)| {
                let come = motion::come(("popup-here", id as usize), COMES, window, cx);
                popup.relative().left(u(SLIDES * (1. - come))).opacity(come)
            })
            .collect();
        let more = self.popups.more_words().filter(|_| !self.quiet && self.most == ALL);
        let small = |words: String| sized(div().small_words(), (13., 18.), size).child(words);
        let pill = waiting.map(|words| {
            bubble(size, &look)
                .child(icon("hourglass").size(u(16. * size)).text_color(gpui::white()))
                .child(small(words.clone()))
                .id("room-waiting")
                .role(Role::Status)
                .aria_label(words)
                .test_support()
        });
        div()
            .max_w_full()
            .flex()
            .flex_col()
            .items_end()
            .gap(u(8.))
            .children(shown)
            .children(more.map(|words| bubble(size, &look).child(small(words))))
            .children(pill)
    }
}
