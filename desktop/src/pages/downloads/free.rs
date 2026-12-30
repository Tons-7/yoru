use gpui::prelude::*;
use gpui::{App, Context, Entity, FocusHandle, Focusable, SharedString, Window, div};

use super::acts;
use super::room::{Room, bar, more_in_settings};
use crate::actions::remove_downloads;
use crate::look::{self, Words, u};
use crate::parts::button::button;
use crate::parts::layers;
use crate::rules::storage::{FreeKind, FreeRow, free_rows};

struct FreeUp {
    room: Entity<Room>,
    focus: FocusHandle,
}

pub fn open(window: &mut Window, cx: &mut App) {
    let view = cx.new(|cx| {
        let room = cx.new(Room::new);
        cx.observe(&room, |_, _, cx| cx.notify()).detach();
        FreeUp { room, focus: cx.focus_handle() }
    });
    layers::sheet("Free up space", view, window, cx);
}

impl Focusable for FreeUp {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

fn free(row: &FreeRow, window: &mut Window, cx: &mut App) {
    match row.kind {
        FreeKind::NotKept => {
            layers::close(window, cx);
            remove_downloads(&row.rows, cx);
        }
        FreeKind::Unfinished => {
            let question = layers::Question {
                title: row.asks.clone().into(),
                words: "What has arrived so far goes. What is kept or playing stays.".into(),
                yes: "Clear".into(),
                no: "Cancel".into(),
                red: true,
            };
            layers::ask(question, |_, cx| acts::clear_all(cx), window, cx);
        }
        FreeKind::Show => remove_downloads(&row.rows, cx),
    }
}

impl FreeUp {
    fn row(&self, at: usize, row: FreeRow, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let look = look::of(cx);
        let words = if row.kind == FreeKind::Show { "Remove" } else { "Clear" };
        let (title, details) = (row.title.clone(), row.details.clone());
        let name = format!("{words} {title}, {details}");
        let off = (!row.enabled()).then(|| SharedString::from("Nothing to clear"));
        div()
            .min_h(u(64.))
            .py(u(8.))
            .flex()
            .items_center()
            .gap(u(12.))
            .border_b_1()
            .border_color(look.line)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(div().strong_words().text_color(look.text).truncate().child(title))
                    .child(div().small_words().text_color(look.muted).child(details)),
            )
            .child(
                button(("free", at), words).name(name).off(off).on_click(move |_, window, cx| free(&row, window, cx)),
            )
    }
}

impl Render for FreeUp {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = look::of(cx).clone();
        let room = self.room.read(cx);
        let sections = room.sections(cx);
        let storage = room.storage(&sections, cx);
        let rows: Vec<_> =
            free_rows(&sections).into_iter().enumerate().map(|(at, row)| self.row(at, row, cx)).collect();
        div()
            .id("free-up-space")
            .track_focus(&self.focus)
            .flex()
            .flex_col()
            .gap(u(12.))
            .children(storage.map(|storage| {
                div()
                    .flex()
                    .flex_col()
                    .gap(u(12.))
                    .child(
                        div()
                            .body_words()
                            .text_color(if storage.low { look.wait } else { look.body })
                            .child(storage.line.clone()),
                    )
                    .children(storage.bar.map(|shares| bar(shares, storage.low, cx)))
            }))
            .child(
                div()
                    .small_words()
                    .text_color(look.muted)
                    .child("What you remove here is gone from the PC. Your progress stays."),
            )
            .child(div().flex().flex_col().children(rows))
            .child(div().ml(u(-16.)).flex().child(more_in_settings()))
    }
}
