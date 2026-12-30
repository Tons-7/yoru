use std::collections::HashMap;
use std::rc::Rc;

use gpui::prelude::*;
use gpui::{App, Bounds, ClickEvent, Context, FocusHandle, Focusable, Pixels, SharedString, Window, div};
use gpui_kit::TestSupportExt as _;

use super::acts;
use super::order::{MoveTo, Rung, lets_go, stay, told};
use crate::images::picture;
use crate::look::{self, Words, u};
use crate::parts::button::{button, icon_button};
use crate::parts::controls::skeleton;
use crate::parts::layers::{self, At, Question};
use crate::parts::menu::Item;
use crate::parts::{TARGET, icon};
use crate::rules::home::{clear_words, filled_words, queue_moved, queue_show_line, queue_shows, up_next_summary};
use crate::server::library::Next;
use crate::server::live::Stale;
use crate::state::fetching::UpNext;
use crate::state::store::{Change, Look, Watch, watch};
use crate::state::undo;

const LINE: &str = "up next";
const ABOUT: &str = "Plays top to bottom after the episode you're on. Watched episodes leave the list by themselves.";
const EMPTY: &str = "Nothing up next. Add an episode from its ⋯ menu, or the next episodes of what you're watching.";

pub struct QueueSheet {
    list: Watch<UpNext>,
    grips: HashMap<i64, FocusHandle>,
    focus: FocusHandle,
    filling: bool,
}

impl Focusable for QueueSheet {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

fn move_show(show: i64, to: usize, cx: &mut App) {
    Change::new(move |yoru| yoru.move_up_next(show, to as i64))
        .show::<UpNext>(move |_, items| *items = queue_moved(items, show, to))
        .in_line(LINE)
        .makes_old(Stale::after_up_next())
        .failing("Couldn't move it")
        .send(cx);
}

fn clear(cx: &mut App) {
    Change::new(|yoru| yoru.clear_up_next())
        .show::<UpNext>(|_, items| items.clear())
        .in_line(LINE)
        .makes_old(Stale::after_up_next())
        .failing("Couldn't clear the list")
        .send(cx);
}

fn ask_to_clear(count: usize, focus: FocusHandle, window: &mut Window, cx: &mut App) {
    let question = Question {
        title: "Clear list?".into(),
        words: clear_words(count).into(),
        yes: "Clear list".into(),
        no: "Cancel".into(),
        red: true,
    };
    let sure = move |window: &mut Window, cx: &mut App| {
        clear(cx);
        stay(&focus, window, cx);
    };
    layers::ask(question, sure, window, cx);
}

impl QueueSheet {
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self { list: watch(UpNext, cx), grips: HashMap::new(), focus: cx.focus_handle(), filling: false }
    }

    fn fill(&mut self, cx: &mut Context<Self>) {
        self.filling = true;
        cx.notify();
        let (done, failed) = (cx.weak_entity(), cx.weak_entity());
        let stop = |sheet: &gpui::WeakEntity<Self>, cx: &mut App| {
            let _ = sheet.update(cx, |sheet, cx| {
                sheet.filling = false;
                cx.notify();
            });
        };
        Change::new(|yoru| yoru.fill_up_next())
            .in_line(LINE)
            .makes_old(Stale::after_up_next())
            .then(move |added, cx| {
                stop(&done, cx);
                undo::say(filled_words(*added), cx);
            })
            .otherwise(move |fault, cx| {
                stop(&failed, cx);
                undo::warn(format!("Couldn't add the next episodes: {}", fault.words), None, cx);
            })
            .send(cx);
    }

    fn show(&mut self, rung: Rung, items: &[Next], cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let look = look::of(cx).clone();
        let first = &items[0];
        let show = first.anime_id;
        let grip = self.grips.entry(show).or_insert_with(|| cx.focus_handle()).clone();
        let title = rung.title.clone();
        let line = queue_show_line(items);
        let line = if rung.at == 0 { format!("Next up · {line}") } else { line };
        let cover = first.cover.clone().map(SharedString::from);
        let chips: Vec<_> = items
            .iter()
            .filter(|_| items.len() > 1)
            .map(|it| {
                let (episode, own) = (it.episode, it.clone());
                let over = look.control_hover;
                div()
                    .id(("episode", episode as usize))
                    .role(gpui::Role::Button)
                    .aria_label(SharedString::from(format!("Remove episode {episode} of {}", it.title)))
                    .tab_index(0)
                    .h(u(TARGET))
                    .flex()
                    .items_center()
                    .cursor_pointer()
                    .focus_visible({
                        let ring = crate::parts::ring(&look);
                        move |it| it.shadow(ring).rounded(u(8.))
                    })
                    .on_click(cx.listener(move |sheet, _, window, cx| {
                        acts::remove_episode(&own, window, cx);
                        stay(&sheet.focus, window, cx);
                    }))
                    .child(
                        div()
                            .h(u(28.))
                            .px(u(10.))
                            .flex()
                            .items_center()
                            .gap(u(6.))
                            .rounded(u(8.))
                            .bg(look.control)
                            .hover(move |it| it.bg(over))
                            .tiny_words()
                            .text_color(look.control_text)
                            .child(format!("Ep {episode}"))
                            .child(icon("x").size(u(12.)).text_color(look.control_text)),
                    )
                    .test_support()
            })
            .collect();
        let menu = {
            let (rung, own, title, focus) = (rung.clone(), first.clone(), title.clone(), self.focus.clone());
            move |event: &ClickEvent, window: &mut Window, cx: &mut App| {
                let (own, focus) = (own.clone(), focus.clone());
                let mut items = rung.moves();
                items.push(Item::line());
                let remove = move |window: &mut Window, cx: &mut App| {
                    acts::remove_show(&own, window, cx);
                    stay(&focus, window, cx);
                };
                items.push(Item::run("Remove", remove).icon("trash").red());
                let place = Bounds::<Pixels> { origin: event.position(), ..Bounds::default() };
                layers::menu(title.clone(), items, At::UnderRight(place), window, cx);
            }
        };
        rung.row(("show", show as usize), cx)
            .child(rung.grip(&grip, cx))
            .child(
                div().flex_none().w(u(64.)).h(u(36.)).child(picture(cover).size_full().rounded(u(6.)).bg(look.control)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(div().label_words().text_color(look.text).truncate().child(title.clone()))
                    .child(div().small_words().text_color(look.muted).truncate().child(line))
                    .when(!chips.is_empty(), |it| it.child(div().flex().flex_wrap().gap_x(u(6.)).children(chips))),
            )
            .child(icon_button("more", "ellipsis", format!("More for {title}")).on_click(menu))
    }

    fn rows(&mut self, items: &[Next], cx: &mut Context<Self>) -> Vec<gpui::AnyElement> {
        let shows = queue_shows(items);
        let ids: Rc<Vec<i64>> = Rc::new(shows.iter().map(|show| show[0].anime_id).collect());
        self.grips.retain(|id, _| ids.contains(id));
        let count = shows.len();
        let own = ids.clone();
        let move_to: MoveTo = Rc::new(move |from, to, _, cx| {
            if let Some(show) = own.get(from) {
                move_show(*show, to, cx);
            }
        });
        shows
            .into_iter()
            .enumerate()
            .map(|(at, items)| {
                let title = items[0].title.clone().into();
                let rung = Rung { list: "up-next", title, at, count, move_to: move_to.clone() };
                self.show(rung, items, cx).into_any_element()
            })
            .collect()
    }
}

impl Render for QueueSheet {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = look::of(cx).clone();
        let told_now = self.list.look(cx);
        let items = told_now.data().cloned();
        let failed = told_now.words().is_some() || matches!(told_now, Look::Away);
        let count = items.as_ref().map_or(0, |items| items.len());
        let again = |id: &'static str, cx: &mut Context<Self>| {
            button(id, "Try again").on_click(cx.listener(|sheet, _, _, cx| sheet.list.again(cx))).into_any_element()
        };
        let mut body: Vec<gpui::AnyElement> = Vec::new();
        match &items {
            Some(items) if items.is_empty() => body.push(told(EMPTY, None, cx).into_any_element()),
            Some(items) => body = self.rows(items, cx),
            None if failed => {}
            None => body.push(skeleton("waiting").rows(60., (64., 36.), 4).into_any_element()),
        }
        if failed {
            let words =
                if items.is_some() { "Couldn't refresh, showing what was loaded." } else { "Couldn't load the list." };
            let button = again("again", cx);
            body.push(told(words, Some(button), cx).into_any_element());
        }
        let fill = button("fill", if self.filling { "Adding…" } else { "Add next episodes" })
            .main()
            .tip("One episode of each show you're watching, the next you haven't seen")
            .busy(self.filling)
            .on_click(cx.listener(|sheet, _, _, cx| sheet.fill(cx)));
        let empty = (count == 0).then(|| SharedString::from("The list is empty"));
        let focus = self.focus.clone();
        let clear = button("clear", "Clear list")
            .off(empty)
            .on_click(move |_, window, cx| ask_to_clear(count, focus.clone(), window, cx));
        lets_go(div().id("queue"))
            .track_focus(&self.focus)
            .flex()
            .flex_col()
            .gap(u(16.))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(u(4.))
                    .children(items.map(|items| {
                        div().strong_words().text_color(look.body).child(SharedString::from(up_next_summary(&items)))
                    }))
                    .child(div().small_words().text_color(look.muted).child(ABOUT)),
            )
            .child(div().flex().flex_wrap().gap(u(8.)).child(fill).child(clear))
            .child(div().flex().flex_col().gap(u(8.)).children(body))
    }
}
