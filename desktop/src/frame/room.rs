use gpui::prelude::*;
use gpui::{ClickEvent, Context, Div, Window, deferred, div};
use gpui_kit::TestSupportExt as _;

use super::Frame;
use crate::look::{self, Words, u};
use crate::nav;
use crate::parts::layers::{self, At};
use crate::parts::menu::Item;
use crate::parts::{BAR, DOCK_ROOM, RAIL, docked, tip};
use crate::player::panels::chat::{copy, leave_item};
use crate::player::panels::start;
use crate::rules::room::{badge, rail_words};
use crate::server::room_board::Status;
use crate::state::tabs::Shape;
use crate::state::undo;

const ITEM: f32 = 64.;
const ABOVE: usize = 5;
const COPIED: &str = "Link copied";

impl Frame {
    fn to_room(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let session = self.session.read(cx);
        let Some(place) = start::place(session) else { return };
        let here = nav::yoru(cx).read(cx).desk.video().is_some_and(|video| {
            let same = (video.watch.show, video.watch.episode) == (place.show, place.episode);
            same && video.window == self.id
        });
        if !here {
            nav::play(place, window, cx);
        }
        nav::shape(Shape::Full, window, cx);
    }

    fn room_menu(&mut self, at: At, window: &mut Window, cx: &mut Context<Self>) {
        let session = self.session.read(cx);
        let Some(board) = session.board() else { return };
        let asking = board.knocks.iter().take(3).map(|knock| {
            let (session, member) = (self.session.clone(), knock.member.clone());
            let let_in = move |_: &mut Window, cx: &mut gpui::App| {
                session.update(cx, |session, cx| session.answer_knock(&member, true, cx));
            };
            Item::run(format!("Let {} in", knock.name), let_in).icon("door-open")
        });
        let mut items: Vec<Item> = asking.collect();
        if !items.is_empty() {
            items.push(Item::line());
        }
        let (back, chat) = (cx.entity(), cx.entity());
        items.push(
            Item::run("Back to the room", move |window, cx| back.update(cx, |frame, cx| frame.to_room(window, cx)))
                .icon("users"),
        );
        let show_chat = move |window: &mut Window, cx: &mut gpui::App| {
            chat.update(cx, |frame, cx| {
                frame.session.update(cx, |session, cx| session.ask_chat(cx));
                frame.to_room(window, cx);
            });
        };
        items.push(Item::run("Chat", show_chat).icon("message-circle"));
        if let Some(link) = self.session.read(cx).invite() {
            let copy_it = move |_: &mut Window, cx: &mut gpui::App| {
                copy(link.clone(), cx);
                undo::copied(COPIED, cx);
            };
            items.push(Item::run("Copy link", copy_it).icon("link"));
        }
        items.push(Item::line());
        items.push(leave_item(&self.session, cx));
        layers::menu("Room", items, at, window, cx);
    }

    pub fn room_item(&self, stage: bool, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let session = self.session.read(cx);
        let (board, room) = (session.board()?, session.room()?);
        if !session.inside() {
            return None;
        }
        let live = board.status == Status::In;
        let watching = room.members.iter().filter(|member| member.connected).count();
        let unread = session.unread();
        let words = rail_words(live.then_some(watching), board.knocks.len(), unread);
        let look = look::of(cx);
        let mark = badge(unread).map(|count| {
            div()
                .min_w(u(18.))
                .h(u(18.))
                .px(u(4.))
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .bg(look.accent)
                .text_color(look.on_accent)
                .tiny_words()
                .child(count)
        });
        let press = cx.listener(|frame: &mut Self, _: &ClickEvent, window, cx| frame.to_room(window, cx));
        let more = cx.listener(|frame: &mut Self, event: &ClickEvent, window, cx| {
            if !event.is_middle_click() {
                frame.room_menu(At::Point(event.position()), window, cx);
            }
        });
        let item = self.rail_box("Room", "users", false, stage, cx);
        Some(
            item.aria_label(words.clone())
                .tooltip(tip(words))
                .when(!live, |item| item.opacity(0.5))
                .on_click(press)
                .on_aux_click(more)
                .children(mark.map(|mark| div().absolute().top(u(4.)).right(u(12.)).child(mark)))
                .test_support(),
        )
    }

    pub fn room_says(&self, covered: bool, cx: &mut Context<Self>) -> Div {
        let quiet = covered || !self.session.read(cx).inside();
        self.says.update(cx, |says, cx| says.quiet(quiet, cx));
        let place = if docked() {
            div().absolute().left_0().right_0().bottom(u(DOCK_ROOM)).flex().justify_center()
        } else {
            div().absolute().left(u(RAIL + 8.)).top(u(BAR + 8. + ITEM * ABOVE as f32))
        };
        div().when(!quiet, |all| all.child(deferred(place.child(self.says.clone()))))
    }
}
