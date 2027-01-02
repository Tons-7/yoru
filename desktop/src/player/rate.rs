use gpui::prelude::*;
use gpui::{AnyElement, App, Context, Entity, FocusHandle, Focusable, SharedString, Window, div};
use gpui_kit::TestSupportExt as _;

use super::core::Core;
use super::ending::ask_score_off;
use crate::images::picture;
use crate::look::{self, Look, Words, u};
use crate::parts::button::button;
use crate::parts::controls::{stars, switch};
use crate::parts::{Space, layers};
use crate::rules::show::score_note;
use crate::server::live::{Stale, Topic};
use crate::state::fetching::AccountList;
use crate::state::store::{Change, Watch, watch};

const WIDTH: f32 = 640.;
const SMALL: f32 = 304.;
const AROUND: f32 = 96.;

#[derive(Default, PartialEq)]
enum Told {
    #[default]
    Nothing,
    Saving,
    Saved,
    Failed(SharedString),
}

pub struct Rate {
    small: Option<Entity<Core>>,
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

fn asked(title: &str) -> String {
    format!("How was {title}?")
}

pub fn small(core: &Entity<Core>, cx: &mut App) -> Entity<Rate> {
    make(core, Some(core.clone()), cx)
}

fn make(core: &Entity<Core>, small: Option<Entity<Core>>, cx: &mut App) -> Entity<Rate> {
    let read = core.read(cx);
    let facts = read.facts().clone();
    let what = read.with_ahead(cx, |ahead| ahead.finished_words()).unwrap_or_default();
    cx.new(|cx| Rate {
        small,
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
    })
}

pub fn open(core: &Entity<Core>, window: &mut Window, cx: &mut App) -> u64 {
    let rate = make(core, None, cx);
    let title = asked(&rate.read(cx).title);
    let id = layers::dialog(title, rate, WIDTH, window, cx);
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

impl Rate {
    fn card(&self, core: Entity<Core>, note: SharedString, look: &Look, cx: &Context<Self>) -> AnyElement {
        let view = cx.entity();
        let words = if self.score > 0 { "Done" } else { "Not now" };
        let close = button("own-rated", words).on_click(move |_, _, cx| core.update(cx, |core, cx| core.rated(cx)));
        let shown = if note.is_empty() { self.what.clone() } else { note };
        div()
            .id("own-rate")
            .occlude()
            .on_any_mouse_down(|_, _, cx| cx.stop_propagation())
            .on_click(|_, _, cx| cx.stop_propagation())
            .track_focus(&self.focus)
            .w(u(SMALL))
            .p(u(12.))
            .rounded(u(12.))
            .bg(look.float)
            .text_color(look.text)
            .flex()
            .flex_col()
            .gap(u(8.))
            .child(div().label_words().truncate().child(asked(&self.title)))
            .child(stars("own-score", self.score).centred().on_change(move |score, _, cx| {
                view.update(cx, |rate, cx| rate.save(score, cx));
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(u(8.))
                    .child(div().flex_1().min_w_0().small_words().text_color(look.muted).truncate().child(shown))
                    .child(close),
            )
            .test_support()
            .into_any_element()
    }
}

impl Render for Rate {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = look::of(cx).clone();
        let room = Space::of(window).page - AROUND;
        let (view, quiet) = (cx.entity(), cx.entity());
        let accounts = self.accounts.data(cx);
        let accounts = accounts.as_deref().map(Vec::as_slice).unwrap_or_default();
        let note = match &self.told {
            Told::Nothing => SharedString::default(),
            Told::Saving => "Saving…".into(),
            Told::Saved => score_note(self.score, true, accounts).into(),
            Told::Failed(words) => words.clone(),
        };
        if let Some(core) = self.small.clone() {
            return self.card(core, note, &look, cx);
        }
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
            .child(stars("score", self.score).filling(room).centred().note(note).on_change(move |score, _, cx| {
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
            .into_any_element()
    }
}
