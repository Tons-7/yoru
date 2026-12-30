use gpui::prelude::*;
use gpui::{App, Context, Entity, FocusHandle, Focusable, SharedString, Window, div};

use super::core::Core;
use super::ending::ask_score_off;
use crate::images::picture;
use crate::look::{self, Words, u};
use crate::parts::button::button;
use crate::parts::controls::{stars, switch};
use crate::parts::layers;
use crate::rules::show::score_note;
use crate::server::live::{Stale, Topic};
use crate::state::fetching::AccountList;
use crate::state::store::{Change, Watch, watch};

const WIDTH: f32 = 640.;

#[derive(Default, PartialEq)]
enum Told {
    #[default]
    Nothing,
    Saving,
    Saved,
    Failed(SharedString),
}

struct Rate {
    show: i64,
    title: SharedString,
    cover: SharedString,
    what: SharedString,
    score: i64,
    kept: i64,
    told: Told,
    quiet: bool,
    accounts: Watch<AccountList>,
    focus: FocusHandle,
}

impl Focusable for Rate {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

pub fn open(core: &Entity<Core>, window: &mut Window, cx: &mut App) -> u64 {
    let read = core.read(cx);
    let facts = read.facts().clone();
    let what = read.with_ahead(cx, |ahead| ahead.finished_words()).unwrap_or_default();
    let rate = cx.new(|cx| Rate {
        show: facts.show,
        title: facts.title.clone(),
        cover: facts.cover.clone(),
        what: what.into(),
        score: 0,
        kept: 0,
        told: Told::Nothing,
        quiet: false,
        accounts: watch(AccountList, cx),
        focus: cx.focus_handle(),
    });
    let id = layers::dialog(format!("How was {}?", facts.title), rate, WIDTH, window, cx);
    let core = core.clone();
    if id == 0 {
        core.update(cx, |core, cx| core.rated(cx));
        return id;
    }
    layers::when_closed(id, move |_, cx| core.update(cx, |core, cx| core.rated(cx)), window, cx);
    id
}

impl Rate {
    fn save(&mut self, score: i64, cx: &mut Context<Self>) {
        self.score = score;
        self.told = Told::Saving;
        let show = self.show;
        let (good, bad) = (cx.weak_entity(), cx.weak_entity());
        let title = self.title.clone();
        Change::new(move |yoru| yoru.set_score(show, score).map(|told| told.score))
            .in_line("score")
            .makes_old(Stale::after_list_change().and(Stale::show(show, &[Topic::Show])))
            .then(move |score, cx| {
                let score = *score;
                good.update(cx, |rate, cx| {
                    rate.kept = score;
                    if rate.score == score {
                        rate.told = Told::Saved;
                    }
                    cx.notify();
                })
                .ok();
            })
            .otherwise(move |fault, cx| {
                let words: SharedString = fault.words.clone().into();
                let still_open = bad.update(cx, |rate, cx| {
                    if rate.score == score {
                        (rate.score, rate.told) = (rate.kept, Told::Failed(words));
                    }
                    cx.notify();
                });
                if still_open.is_err() {
                    let words = format!("Couldn't save your score for {title}: {}", fault.words);
                    crate::state::undo::warn(words, None, cx);
                }
            })
            .send(cx);
        cx.notify();
    }
}

impl Render for Rate {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = look::of(cx).clone();
        let (view, quiet) = (cx.entity(), cx.entity());
        let accounts = self.accounts.data(cx);
        let accounts = accounts.as_deref().map(Vec::as_slice).unwrap_or_default();
        let note = match &self.told {
            Told::Nothing => SharedString::default(),
            Told::Saving => "Saving…".into(),
            Told::Saved => score_note(self.score, true, accounts).into(),
            Told::Failed(words) => words.clone(),
        };
        div()
            .track_focus(&self.focus)
            .flex()
            .flex_col()
            .items_center()
            .gap(u(16.))
            .child(
                div()
                    .w(u(120.))
                    .h(u(176.))
                    .rounded(u(12.))
                    .overflow_hidden()
                    .child(picture(self.cover.clone()).size_full()),
            )
            .child(div().body_words().text_color(look.muted).child(self.what.clone()))
            .child(stars("score", self.score).large().centred().note(note).on_change(move |score, _, cx| {
                view.update(cx, |rate, cx| rate.save(score, cx));
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(u(12.))
                    .child(div().body_words().text_color(look.body).child("Don't ask again"))
                    .child(switch("quiet", "Don't ask again", self.quiet).on_change(move |on, _, cx| {
                        ask_score_off(cx, on);
                        quiet.update(cx, |rate, cx| {
                            rate.quiet = on;
                            cx.notify();
                        });
                    })),
            )
            .children(
                self.quiet
                    .then(|| div().small_words().text_color(look.muted).child("Settings › Playback turns it back on.")),
            )
            .child(div().w_full().child(
                button("done", if self.score > 0 { "Done" } else { "Not now" }).tall().wide().on_click(
                    |_, window, cx| {
                        layers::close(window, cx);
                    },
                ),
            ))
    }
}
