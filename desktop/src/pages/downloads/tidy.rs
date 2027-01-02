use std::rc::Rc;
use std::time::Duration;

use gpui::prelude::*;
use gpui::{App, Context, FocusHandle, Focusable, SharedString, Window, div};

use super::acts::set_pref;
use crate::look::{self, Words, u};
use crate::parts::button::button;
use crate::parts::layers;
use crate::rules::storage::{
    LOOK_AGAIN_AFTER_CLEANING, LOOK_AGAIN_AFTER_WATCHED, asks_before_budget, asks_before_tidy, over_budget_words,
    watched_already_words,
};
use crate::server::downloads::Remove;
use crate::server::live::Stale;
use crate::state::store::{self, Change};
use crate::state::undo;

pub const BUDGET: &str = "cache.budget_bytes";
pub const AUTO: &str = "cache.autodelete";

type Run = Rc<dyn Fn(&mut Window, &mut App)>;

struct Answer {
    words: SharedString,
    red: bool,
    run: Run,
}

struct Asked {
    words: SharedString,
    answers: Vec<Answer>,
    safe: FocusHandle,
}

impl Focusable for Asked {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.safe.clone()
    }
}

impl Render for Asked {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = look::of(cx);
        let answers = self.answers.iter().enumerate().map(|(at, answer)| {
            let run = answer.run.clone();
            let made = button(("answer", at), answer.words.clone()).on_click(move |_, window, cx| {
                layers::close(window, cx);
                run(window, cx);
            });
            if answer.red { made.full_red() } else { made }
        });
        div()
            .flex()
            .flex_col()
            .gap(u(20.))
            .child(div().body_words().text_color(look.body).child(self.words.clone()))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .justify_end()
                    .gap(u(8.))
                    .child(button("cancel", "Cancel").plain().focus(&self.safe).on_click(|_, window, cx| {
                        layers::close(window, cx);
                    }))
                    .children(answers),
            )
    }
}

fn ask(title: &'static str, words: String, answers: Vec<Answer>, window: &mut Window, cx: &mut App) {
    let view = cx.new(|cx| Asked { words: words.into(), answers, safe: cx.focus_handle() });
    layers::dialog(title, view, 480., window, cx);
}

fn look_again(after: i64, cx: &mut App) {
    let wait = cx.background_executor().timer(Duration::from_millis(after.unsigned_abs()));
    cx.spawn(async move |cx| {
        wait.await;
        cx.update(|cx| store::make_old(Stale::after_download_change(), cx));
    })
    .detach();
}

fn save(key: &'static str, value: String, after: i64) -> Run {
    Rc::new(move |_, cx| {
        set_pref(key, value.clone(), cx);
        look_again(after, cx);
    })
}

pub fn set_budget(from: i64, to: i64, window: &mut Window, cx: &mut App) {
    if from == to {
        return;
    }
    let save = save(BUDGET, to.to_string(), LOOK_AGAIN_AFTER_CLEANING);
    if !asks_before_budget(from, to) {
        return save(window, cx);
    }
    let handle = window.window_handle();
    Change::new(move |yoru| yoru.over_budget(to))
        .then(move |going, cx| {
            let (going, save) = (going.clone(), save.clone());
            handle
                .update(cx, |_, window, cx| {
                    if going.episodes == 0 {
                        return save(window, cx);
                    }
                    let (words, yes) = over_budget_words(to, going.episodes, going.bytes);
                    let answers = vec![Answer { words: yes.into(), red: true, run: save }];
                    ask("Less room for watched episodes", words, answers, window, cx);
                })
                .ok();
        })
        .otherwise(|_, cx| {
            undo::warn("Couldn't check what that would delete, so nothing changed", None, cx);
        })
        .send(cx);
}

fn keep_then(mode: Remove, save: Run, window: &mut Window, cx: &mut App) {
    let handle = window.window_handle();
    Change::new(move |yoru| yoru.keep_watched(mode))
        .makes_old(Stale::after_download_change())
        .then(move |stay, cx| {
            let save = save.clone();
            handle.update(cx, |_, window, cx| save(window, cx)).ok();
            if stay.kept_stay {
                undo::say("Kept episodes stay too now", cx);
            }
        })
        .failing("Couldn't keep them, so nothing changed")
        .send(cx);
}

pub fn set_auto(from: Remove, to: Remove, window: &mut Window, cx: &mut App) {
    if from == to {
        return;
    }
    let save = save(AUTO, to.word().into(), LOOK_AGAIN_AFTER_WATCHED);
    if !asks_before_tidy(from, to) {
        return save(window, cx);
    }
    let handle = window.window_handle();
    Change::new(move |yoru| yoru.watched_to_go(to))
        .then(move |going, cx| {
            let (going, save) = (going.clone(), save.clone());
            handle
                .update(cx, |_, window, cx| {
                    if going.episodes == 0 {
                        return save(window, cx);
                    }
                    let words = format!("{}.", watched_already_words(going.episodes, going.bytes));
                    let kept = save.clone();
                    let keep: Run = Rc::new(move |window, cx| keep_then(to, kept.clone(), window, cx));
                    let answers = vec![
                        Answer { words: "Delete them".into(), red: true, run: save },
                        Answer { words: "Keep them".into(), red: false, run: keep },
                    ];
                    ask("Already watched episodes", words, answers, window, cx);
                })
                .ok();
        })
        .otherwise(|_, cx| {
            undo::warn("Couldn't check what's already watched, so nothing changed", None, cx);
        })
        .send(cx);
}
