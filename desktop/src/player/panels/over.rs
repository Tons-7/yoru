use std::time::Duration;

use gpui::prelude::*;
use gpui::{Context, Div, Entity, Role, Task, Window, div};
use gpui_kit::TestSupportExt as _;

use super::faces::avatar;
use super::kept;
use super::room::{self, OVERLAY, Session};
use crate::look::{self, Look, Words as _, u};
use crate::parts::icon;
use crate::rules::room::{Popup, Popups, only_emoji, waiting_short};
use crate::server::now_millis;
use crate::server::room_board::LineKind;

const EVERY: Duration = Duration::from_millis(250);

pub struct Over {
    session: Entity<Session>,
    popups: Popups,
    quiet: bool,
    ticking: Option<Task<()>>,
}

impl Over {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let session = room::session(cx);
        let seen = session.read(cx).board().and_then(|board| board.lines.back()).map_or(0, |line| line.id);
        cx.observe(&session, |over, _, cx| over.look(cx)).detach();
        Self { session, popups: Popups::new(seen), quiet: false, ticking: None }
    }

    pub fn quiet(&mut self, quiet: bool, cx: &mut Context<Self>) {
        if self.quiet != quiet {
            self.quiet = quiet;
            cx.notify();
        }
    }

    fn look(&mut self, cx: &mut Context<Self>) {
        let on = !self.quiet && kept::on(OVERLAY, true, cx);
        let session = self.session.read(cx);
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
        let line = &popup.line;
        let face = avatar(&line.from, self.session.read(cx).picture_of(line), 28., look);
        let bubble = bubble(look);
        match line.kind {
            LineKind::Event => bubble.child(div().small_words().child(line.text.clone())),
            LineKind::React => {
                let times = (popup.count > 1).then(|| format!("×{}", popup.count));
                bubble
                    .child(face)
                    .child(div().text_size(u(28.)).line_height(u(32.)).child(line.text.clone()))
                    .children(times.map(|times| div().strong_words().child(times)))
            }
            LineKind::Chat => {
                let big = only_emoji(&line.text);
                let words = div().min_w_0().line_clamp(3).child(line.text.clone());
                let words = if big { words.text_size(u(26.)).line_height(u(32.)) } else { words.body_words() };
                bubble.child(face).child(
                    div().min_w_0().child(div().tiny_words().opacity(0.75).child(line.from.clone())).child(words),
                )
            }
        }
    }
}

fn bubble(look: &Look) -> Div {
    div()
        .flex()
        .items_center()
        .gap(u(8.))
        .max_w(u(360.))
        .px(u(12.))
        .py(u(8.))
        .rounded(u(12.))
        .bg(gpui::black().opacity(if look.plain { 1. } else { 0.72 }))
        .text_color(gpui::white())
}

impl Render for Over {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = look::of(cx).clone();
        let session = self.session.read(cx);
        let waiting = session
            .board()
            .and_then(|board| {
                let mine = board.me().map_or("", |me| me.name.as_str());
                waiting_short(&board.room.as_ref()?.state, &board.waiting_for, mine)
            })
            .filter(|_| !self.quiet);
        let shown: Vec<Div> = match self.quiet {
            true => Vec::new(),
            false => self.popups.shown().iter().map(|popup| self.popup(popup, &look, cx)).collect(),
        };
        let more = self.popups.more_words().filter(|_| !self.quiet);
        let pill = waiting.map(|words| {
            bubble(&look)
                .child(icon("hourglass").size(u(16.)).text_color(gpui::white()))
                .child(div().small_words().child(words.clone()))
                .id("room-waiting")
                .role(Role::Status)
                .aria_label(words)
                .test_support()
        });
        div()
            .flex()
            .flex_col()
            .items_start()
            .gap(u(8.))
            .children(shown)
            .children(more.map(|words| bubble(&look).child(div().small_words().child(words))))
            .children(pill)
    }
}
