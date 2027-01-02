use std::f32::consts::TAU;

use gpui::prelude::*;
use gpui::{AnyElement, Context, Hsla, PathBuilder, Role, SharedString, Window, black, canvas, div, point, px, white};
use gpui_kit::TestSupportExt as _;
use jiff::tz::TimeZone;

use super::Player;
use super::bits::{glass, quiet};
use super::panels::keymap;
use super::small::End;
use crate::images::picture;
use crate::look::{self, Words, u};
use crate::nav;
use crate::pages::episodes::is_revealed;
use crate::parts::button::button;
use crate::parts::icon;
use crate::rules::alerts::why_no_alerts;
use crate::rules::keys::Action;
use crate::rules::schedule::Clock;
use crate::rules::show::new_to_you;
use crate::rules::watching::{Ahead, Follows, LOOK_AGAIN, Over, STILL_WATCHING, Spoilers, close_words};
use crate::server::live::{Stale, Topic};
use crate::server::shows::ListStatus;
use crate::state::fetching::{LikeThis, PrefsOf};
use crate::state::places::{Place, Settings, Tab};
use crate::state::store::{self, Change};
use crate::state::tabs::Shape;

const COUNT_FROM: f32 = 5.;
const NEAR_THE_END: f64 = 120.;
const ALIKE: i64 = 18;
const RING_STEPS: usize = 48;
const LOW: f32 = 440.;
pub const STAYED: &str = "still-watching";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Sent {
    #[default]
    No,
    Going,
    Done,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Answers {
    pub plan: Sent,
    pub alert: Sent,
    pub want: Sent,
    pub instead: i64,
    pub unmark: Sent,
    pub words: Option<SharedString>,
}

struct Shown {
    title: SharedString,
    line: Option<SharedString>,
    then: Option<SharedString>,
    notes: Vec<&'static str>,
    picture: Option<(SharedString, bool)>,
    play: Option<&'static str>,
}

pub fn arc(share: f32, middle: (f32, f32), radius: f32) -> Vec<(f32, f32)> {
    let steps = (RING_STEPS as f32 * share.clamp(0., 1.)).ceil() as usize;
    let at = |step: usize| {
        let turn = TAU * share.clamp(0., 1.) * step as f32 / steps.max(1) as f32;
        (middle.0 + radius * turn.sin(), middle.1 - radius * turn.cos())
    };
    if steps == 0 { Vec::new() } else { (0..=steps).map(at).collect() }
}

pub fn count_ring(left: i64, size: f32, colour: Hsla) -> impl IntoElement {
    let share = left as f32 / COUNT_FROM;
    let line = canvas(
        |_, _, _| {},
        move |bounds, (), window, _| {
            let wide = f32::from(bounds.size.width);
            let middle = bounds.center();
            let thick = wide / 14.;
            let mut draw = |share: f32, colour: Hsla| {
                let mut path = PathBuilder::stroke(px(thick));
                let spots = arc(share, (middle.x.into(), middle.y.into()), wide / 2. - thick);
                let mut spots = spots.into_iter().map(|(x, y)| point(px(x), px(y)));
                let Some(first) = spots.next() else { return };
                path.move_to(first);
                spots.for_each(|spot| path.line_to(spot));
                if let Ok(path) = path.build() {
                    window.paint_path(path, colour);
                }
            };
            draw(1., glass(0.25));
            draw(share, colour);
        },
    )
    .absolute()
    .inset_0();
    div()
        .relative()
        .size(u(size))
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .bg(black().opacity(0.65))
        .child(line)
        .child(
            div()
                .text_size(u(size * 0.4))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(white())
                .child(left.to_string()),
        )
}

fn only_what(title: &str) -> &str {
    ["Next: ", "Up next: "].iter().find_map(|start| title.strip_prefix(start)).unwrap_or(title)
}

pub fn airs(ahead: &Ahead) -> Option<String> {
    let clock = Clock { now_millis: crate::server::now_millis(), zone: TimeZone::UTC, hour24: true };
    match ahead.follows {
        Follows::Upcoming(next) => next.air_date.filter(|at| *at != 0).map(|at| clock.relative(at)),
        _ => None,
    }
}

fn sent(told: Sent, before: &'static str, after: &'static str) -> &'static str {
    if told == Sent::Done { after } else { before }
}

fn card_sizes(wide: f32, tall: f32) -> (f32, bool, [f32; 3]) {
    let grown = if wide > 1800. { 1.25 } else { 1. };
    let roomy = wide >= 820. && tall >= 340.;
    let sizes = match (roomy, wide >= 560.) {
        (true, _) => [720., 320., 180.],
        (_, true) => [560., 240., 135.],
        _ => [400., 0., 0.],
    };
    (grown, roomy, sizes.map(|size| size * grown))
}

fn art_size(poster: bool, wide: f32, tall: f32) -> (f32, f32) {
    if poster { (tall * 0.8, tall * 1.2) } else { (wide, tall) }
}

impl Player {
    pub fn next_picture(&mut self, window: &Window, cx: &mut Context<Self>) {
        let core = self.core.read(cx);
        let status = core.status();
        let near = status.length > 0. && status.length - status.seconds < NEAR_THE_END;
        let place = self.plays.as_ref().map_or((0, 0), |place| (place.show, place.episode));
        if !near || self.pictured == Some(place) {
            return;
        }
        let around = core.around(false, false, cx);
        let next = |ahead: &Ahead| {
            let art = ahead.card(Spoilers::default(), &around, false)?.picture?;
            Some((SharedString::from(art.link.to_string()), art.poster))
        };
        let Some((link, poster)) = core.with_ahead(cx, next).flatten() else { return };
        self.pictured = Some(place);
        let one = window.rem_size() / 16.;
        let (whole, one_size) = (window.viewport_size(), f32::from(one));
        let (_, _, [_, wide, tall]) = card_sizes(whole.width / one, f32::from(whole.height) / one_size - 160.);
        if wide > 0. {
            let (across, down) = art_size(poster, wide, tall);
            picture(link).made_for(one * across, one * down).ahead(window, cx);
        }
    }

    pub fn ending(&self, wide: f32, tall: f32, cx: &mut Context<Self>) -> Option<AnyElement> {
        let core = self.core.read(cx);
        let run = core.end().filter(|ended| !ended.rating)?.asked.clone();
        let hide_until_watched = core.prefs(cx).is_some_and(|prefs| prefs.word("display.spoilers") == "unwatched");
        let around = core.around(false, false, cx);
        let guest = core.room().guest();
        let (asks, card, over) = core.with_ahead(cx, |ahead| {
            let still = ahead.asks(&run).then(|| ahead.still_watching(&run));
            let revealed = ahead.goal().is_some_and(|goal| is_revealed(goal.anime_id, goal.episode, cx));
            let spoilers = Spoilers { hide_until_watched, revealed };
            let card = ahead.card(spoilers, &around, guest).map(|card| Shown {
                title: only_what(&card.title).to_string().into(),
                line: card.line.map(Into::into),
                then: card.then.map(Into::into),
                notes: card.notes,
                picture: card.picture.map(|art| (art.link.to_string().into(), art.poster)),
                play: card.play,
            });
            (still, card, ahead.over(airs(ahead).as_deref()))
        })?;
        let card = match (asks, card, over) {
            (Some(still), ..) => self.still_watching(still.line.into(), still.unmark.map(Into::into), cx),
            (_, Some(card), _) => self.next_card(card, core.counting(), wide, tall, cx),
            (.., Some(over)) => self.over_card(over, tall, cx),
            _ => return None,
        };
        Some(card.into_any_element())
    }

    fn end_box(&self, name: SharedString, width: f32, cx: &Context<Self>) -> gpui::Stateful<gpui::Div> {
        let look = look::of(cx);
        quiet("end-card")
            .role(Role::Dialog)
            .aria_label(name)
            .w(u(width))
            .max_w_full()
            .rounded(u(16.))
            .bg(look.float)
            .border_1()
            .border_color(look.line)
            .shadow(look.lifted())
            .text_color(look.text)
            .overflow_hidden()
    }

    fn next_card(
        &self,
        card: Shown,
        left: Option<i64>,
        wide: f32,
        tall: f32,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let look = look::of(cx).clone();
        let (grown, roomy, [width, art_wide, art_tall]) = card_sizes(wide, tall);
        let pictured = art_wide > 0.;
        let ring = |size: f32| left.map(|left| count_ring(left, size, look.accent_text));
        let art = pictured.then(|| {
            let poster = card.picture.as_ref().is_some_and(|(_, poster)| *poster);
            let (across, down) = art_size(poster, art_wide, art_tall);
            let sign = || div().absolute().inset_0().flex().items_center().justify_center();
            let bare = card.picture.is_none() && left.is_none();
            div()
                .relative()
                .flex_none()
                .w(u(across))
                .h(u(down))
                .rounded(u(12.))
                .overflow_hidden()
                .bg(look.control)
                .children(card.picture.map(|(link, _)| picture(link).size_full().missing(|_, _| div().size_full())))
                .children(bare.then(|| sign().child(icon("play").size(u(32.)).text_color(look.quiet))))
                .children(ring(56. * grown).map(|ring| sign().bg(black().opacity(0.4)).child(ring)))
        });
        let spoken = left.map(|left| format!("Plays in {left} seconds"));
        let small_ring = if pictured { None } else { ring(44.) };
        let heading = div()
            .flex()
            .items_center()
            .justify_between()
            .child(div().small_words().text_color(look.accent_text).child("Up next"))
            .children(small_ring);
        let words = div()
            .flex()
            .flex_col()
            .gap(u(4.))
            .child(heading)
            .child(div().section_words().line_clamp(2).text_ellipsis().child(card.title))
            .children(card.line.map(|line| div().body_words().text_color(look.body).truncate().child(line)))
            .children(card.then.map(|then| div().small_words().text_color(look.muted).truncate().child(then)))
            .children(card.notes.into_iter().map(|note| div().small_words().text_color(look.wait).child(note)));
        let next_key: SharedString = keymap(cx).hint(Action::Next).into();
        let next_key = Some(next_key).filter(|key| roomy && !key.is_empty());
        let play = card.play.map(|words| {
            button("play-now", words)
                .main()
                .icon(if words == LOOK_AGAIN { "refresh-cw" } else { "play" })
                .key(next_key)
                .tall()
                .wide()
                .focus(&self.keep)
                .on_click(cx.listener(|player, _, _, cx| player.play_next(cx)))
        });
        let close = button("dismiss", close_words(left.is_some()))
            .key(roomy.then(|| "Esc".into()))
            .tall()
            .wide()
            .on_click(cx.listener(|player, _, window, cx| player.dismiss("button", window, cx)));
        let close = if card.play.is_some() { close } else { close.focus(&self.keep) };
        let buttons = div()
            .flex()
            .gap(u(8.))
            .children(play.map(|play| div().flex_1().child(play)))
            .child(div().flex_1().child(close));
        let around = self.end_box("Next episode".into(), width, cx);
        around.when_some(spoken, |it, spoken| it.aria_description(spoken)).child(
            div().flex().items_center().gap(u(20.)).p(u(20.)).children(art).child(
                div().flex_1().min_w_0().flex().flex_col().justify_between().gap(u(16.)).child(words).child(buttons),
            ),
        )
    }

    fn over_card(&self, over: Over, tall: f32, cx: &mut Context<Self>) -> gpui::Stateful<gpui::Div> {
        let look = look::of(cx).clone();
        let covers = if tall >= 760. { 243. } else { 160. };
        let answers = self.answers.clone();
        let core = self.core.read(cx);
        let alerting = over.more_known_alert(core.facts().alerting);
        let alerts_off = core.prefs(cx).is_some_and(|prefs| prefs.word("notify.enabled") == "false");
        let plan = over.plan.map(|id| {
            button("plan", sent(answers.plan, "Add to Plan to watch", "In Plan to watch"))
                .main()
                .tall()
                .busy(answers.plan == Sent::Going)
                .off((answers.plan == Sent::Done).then(SharedString::default))
                .on_click(cx.listener(move |player, _, _, cx| player.plan(id, cx)))
        });
        let alert: Option<AnyElement> = over.alert.map(|id| {
            if alerts_off {
                return button("alerts-off", "Alerts are off: turn them on")
                    .tall()
                    .on_click(|_, window, cx| {
                        let settings = Settings { tab: Some(Tab::Notifications), ..Settings::default() };
                        nav::open(Place::Settings(settings), window, cx);
                    })
                    .into_any_element();
            }
            if alerting {
                let words = "Alerts are on for this show.";
                return div().small_words().text_color(look.muted).child(words).into_any_element();
            }
            let told = if over.alerted { Sent::Done } else { answers.alert };
            button("alert", sent(told, over.alert_words, "You'll get an alert"))
                .icon("bell")
                .tall()
                .busy(told == Sent::Going)
                .off((told == Sent::Done).then(SharedString::default))
                .on_click(cx.listener(move |player, _, _, cx| player.alert(id, cx)))
                .into_any_element()
        });
        let alike = self.alike.as_ref().filter(|_| over.more_like_this && tall >= LOW).and_then(|alike| alike.data(cx));
        let shows: Vec<_> = alike.map_or_else(Vec::new, |like| {
            new_to_you(&like.items).into_iter().take(3).map(|card| self.alike_card(card, covers, &look)).collect()
        });
        let close = button("dismiss", "Dismiss")
            .key(SharedString::from("Esc"))
            .tall()
            .focus(&self.keep)
            .on_click(cx.listener(|player, _, window, cx| player.dismiss("button", window, cx)));
        let words = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(u(6.))
            .child(div().small_words().text_color(look.muted).child(over.heading))
            .child(div().section_words().child(over.title))
            .children(over.note.map(|note| div().small_words().text_color(look.body).child(note)));
        let again = core.tv().map(|tv| {
            button("tv-again", format!("Play on {} again", tv.name))
                .icon("tv")
                .tall()
                .on_click(self.on_core(|core, cx| core.again_on_tv(cx)))
        });
        let choices = plan.is_some() || alert.is_some() || again.is_some();
        self.end_box(over.heading.into(), 560., cx).child(
            div()
                .p(u(24.))
                .flex()
                .flex_col()
                .gap(u(6.))
                .child(div().flex().items_start().gap(u(16.)).child(words).child(close))
                .children(answers.words.map(|words| div().small_words().text_color(look.wait).child(words)))
                .when(choices, |it| {
                    let row = div().pt(u(12.)).flex().flex_wrap().items_center().gap(u(8.));
                    it.child(row.children(plan).children(alert).children(again))
                })
                .when(!shows.is_empty(), |it| {
                    it.child(div().pt(u(12.)).label_words().text_color(look.body).child("More like this"))
                        .child(div().flex().gap(u(12.)).children(shows))
                }),
        )
    }

    fn alike_card(&self, card: &crate::server::browse::Card, tall: f32, look: &look::Look) -> impl IntoElement + use<> {
        let id = card.id;
        let cover: Option<SharedString> = card.cover.clone().or_else(|| card.thumb.clone()).map(Into::into);
        let ring = crate::parts::ring(look);
        div()
            .id(("alike", id as usize))
            .role(Role::Link)
            .aria_label(card.title.clone())
            .tab_index(0)
            .cursor_pointer()
            .flex_1()
            .min_w_0()
            .rounded(u(10.))
            .focus_visible(move |it| it.shadow(ring))
            .on_click(move |_, window, cx| {
                nav::open(Place::Show(id), window, cx);
            })
            .child(div().w_full().h(u(tall)).rounded(u(10.)).overflow_hidden().child(picture(cover).size_full()))
            .child(div().pt(u(6.)).small_words().text_color(look.body).truncate().child(card.title.clone()))
            .test_support()
    }

    fn still_watching(
        &self,
        line: SharedString,
        unmark: Option<SharedString>,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let look = look::of(cx).clone();
        let told = self.answers.unmark;
        let tracked = store::known(&crate::state::fetching::AccountList, cx).is_some_and(|all| !all.is_empty());
        let done = if tracked { "Unmarked, and your tracker is told." } else { "Unmarked." };
        let below: Option<AnyElement> = match (told, unmark) {
            (Sent::Done, _) => Some(div().small_words().text_color(look.muted).child(done).into_any_element()),
            (_, Some(words)) => Some(
                button("unmark", if told == Sent::Going { "Unmarking…".into() } else { words })
                    .plain()
                    .busy(told == Sent::Going)
                    .on_click(cx.listener(|player, _, _, cx| player.unmark(cx)))
                    .into_any_element(),
            ),
            _ => None,
        };
        let trouble = self.answers.words.clone();
        self.end_box(STILL_WATCHING.into(), 480., cx).child(
            div()
                .p(u(24.))
                .flex()
                .flex_col()
                .gap(u(6.))
                .child(div().section_words().child(STILL_WATCHING))
                .child(div().body_words().text_color(look.body).child(line))
                .child(
                    div()
                        .pt(u(12.))
                        .flex()
                        .gap(u(8.))
                        .child(
                            div().flex_1().child(
                                button("keep-watching", "Keep watching")
                                    .main()
                                    .tall()
                                    .wide()
                                    .focus(&self.keep)
                                    .on_click(cx.listener(|player, _, _, cx| player.keep_watching(cx))),
                            ),
                        )
                        .child(
                            div().flex_1().child(
                                button("stop-here", "Stop here")
                                    .tall()
                                    .wide()
                                    .on_click(cx.listener(|player, _, window, cx| player.dismiss(STAYED, window, cx))),
                            ),
                        ),
                )
                .children(below)
                .children(trouble.map(|words| div().small_words().text_color(look.bad).child(words))),
        )
    }

    pub fn play_next(&mut self, cx: &mut Context<Self>) {
        self.core.update(cx, |core, cx| core.next(crate::rules::watching::By::Card, cx));
    }

    pub fn no_next(&self, cx: &Context<Self>) -> SharedString {
        let words = self.core.read(cx).with_ahead(cx, |ahead| ahead.no_next(airs(ahead).as_deref()));
        words.flatten().map_or_else(|| "No next episode yet".into(), SharedString::from)
    }

    pub fn keep_watching(&mut self, cx: &mut Context<Self>) {
        self.core.update(cx, |core, cx| core.keep_watching(cx));
    }

    pub fn go_on(&mut self, end: End, cx: &mut Context<Self>) {
        if end == End::Asked { self.keep_watching(cx) } else { self.play_next(cx) }
    }

    pub fn dismiss(&mut self, by: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.core.update(cx, |core, cx| core.dismiss(by, cx));
        let full = self.shape(cx) == crate::state::tabs::Shape::Full;
        if full || self.focus.contains_focused(window, cx) {
            self.focus.focus(window, cx);
        }
        self.wake(cx);
    }

    pub fn has_ended(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.answers = Answers::default();
        self.wake(cx);
        let core = self.core.read(cx);
        let show = core.place().map(|place| place.show);
        let over = core.with_ahead(cx, |ahead| ahead.over(None)).flatten();
        self.alike = show
            .filter(|_| over.is_some_and(|over| over.more_like_this))
            .map(|show| store::watch(LikeThis(show, ALIKE), cx));
        let shape = self.shape(cx);
        if shape == Shape::Full && !self.panels.read(cx).typing(window, cx) {
            self.keep.focus(window, cx);
        }
        if shape != Shape::Small {
            self.ask_rating(window, cx);
        }
    }

    pub fn ask_rating(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.core.read(cx).end().is_some_and(|ended| ended.rating) {
            return;
        }
        if self.shape(cx) == Shape::Own {
            return self.core.update(cx, |_, cx| cx.notify());
        }
        if self.rating == 0 {
            self.rating = super::rate::open(&self.core, window, cx);
        } else {
            self.core.update(cx, |core, cx| core.rated(cx));
        }
    }

    pub fn answer(&mut self, change: impl FnOnce(&mut Answers), cx: &mut Context<Self>) {
        change(&mut self.answers);
        cx.notify();
    }

    fn plan(&mut self, id: i64, cx: &mut Context<Self>) {
        self.answer(|answers| (answers.plan, answers.words) = (Sent::Going, None), cx);
        let (good, bad) = (cx.weak_entity(), cx.weak_entity());
        Change::new(move |yoru| yoru.set_status(id, ListStatus::Planning, None, false).map(|_| ()))
            .makes_old(Stale::after_list_change())
            .then(move |_, cx| {
                good.update(cx, |player, cx| player.answer(|answers| answers.plan = Sent::Done, cx)).ok();
            })
            .otherwise(move |fault, cx| {
                let words = fault.words.clone().into();
                let back = |answers: &mut Answers| (answers.plan, answers.words) = (Sent::No, Some(words));
                bad.update(cx, |player, cx| player.answer(back, cx)).ok();
            })
            .send(cx);
    }

    pub fn alert(&mut self, id: i64, cx: &mut Context<Self>) {
        self.answer(|answers| (answers.alert, answers.words) = (Sent::Going, None), cx);
        let (good, bad) = (cx.weak_entity(), cx.weak_entity());
        Change::new(move |yoru| yoru.set_alerts(id, true))
            .makes_old(Stale::after_alert_switch().and(Stale::show(id, &[Topic::Show])))
            .then(move |follow, cx| {
                store::alert_switched(cx);
                let still = || (!follow.on).then(|| "Alerts for this show are still off.".to_string());
                let words = why_no_alerts("This show", follow).or_else(still).map(SharedString::from);
                let told = if follow.on { Sent::Done } else { Sent::No };
                let keep = |answers: &mut Answers| (answers.alert, answers.words) = (told, words);
                good.update(cx, |player, cx| player.answer(keep, cx)).ok();
            })
            .otherwise(move |fault, cx| {
                let words = fault.words.clone().into();
                let back = |answers: &mut Answers| (answers.alert, answers.words) = (Sent::No, Some(words));
                bad.update(cx, |player, cx| player.answer(back, cx)).ok();
            })
            .send(cx);
    }

    fn unmark(&mut self, cx: &mut Context<Self>) {
        let core = self.core.read(cx);
        let run = core.end().map(|ended| ended.asked.clone()).unwrap_or_default();
        let Some(still) = core.with_ahead(cx, |ahead| ahead.still_watching(&run)) else { return };
        self.answer(|answers| (answers.unmark, answers.words) = (Sent::Going, None), cx);
        let (good, bad) = (cx.weak_entity(), cx.weak_entity());
        let spans = still.spans.clone();
        let shows = spans.iter().fold(Stale::after_list_change(), |stale, span| {
            stale.and(Stale::show(span.anime_id, &[Topic::Show, Topic::Episodes]))
        });
        let run = move |yoru: &crate::server::Client| {
            spans.iter().try_for_each(|span| yoru.mark_unwatched(span.anime_id, span.from, span.through).map(|_| ()))
        };
        Change::new(run)
            .makes_old(shows)
            .then(move |_, cx| {
                good.update(cx, |player, cx| player.answer(|answers| answers.unmark = Sent::Done, cx)).ok();
            })
            .otherwise(move |fault, cx| {
                let words = fault.words.clone().into();
                let back = |answers: &mut Answers| (answers.unmark, answers.words) = (Sent::No, Some(words));
                bad.update(cx, |player, cx| player.answer(back, cx)).ok();
            })
            .send(cx);
    }
}

impl Over {
    fn more_known_alert(&self, alerting: bool) -> bool {
        alerting && self.heading == "Up next"
    }
}

pub fn ask_score_off(cx: &mut gpui::App, on: bool) {
    let value = (!on).to_string();
    let shown = value.clone();
    Change::<()>::new(move |yoru| yoru.set_pref(0, "playback.ask_score", &value))
        .show::<PrefsOf>(move |_, prefs| {
            if !prefs.overridden("playback.ask_score") {
                prefs.effective.insert("playback.ask_score".into(), shown.clone());
            }
        })
        .makes_old(Stale::after_pref("playback.ask_score", 0))
        .failing("Couldn't save the setting")
        .send(cx);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_card_says_next_only_once() {
        assert_eq!(only_what("Next: Episode 3"), "Episode 3");
        assert_eq!(only_what("Up next: Show 8 · Ep 5"), "Show 8 · Ep 5");
        assert_eq!(only_what("Next season"), "Next season");
    }

    #[test]
    fn the_ring_starts_at_the_top_and_goes_clockwise() {
        let quarter = arc(0.25, (0., 0.), 10.);
        let (first, last) = (quarter[0], quarter[quarter.len() - 1]);
        assert!(first.0.abs() < 0.01 && (first.1 + 10.).abs() < 0.01, "{first:?}");
        assert!((last.0 - 10.).abs() < 0.01 && last.1.abs() < 0.01, "{last:?}");
    }

    #[test]
    fn an_empty_ring_draws_nothing() {
        assert!(arc(0., (0., 0.), 10.).is_empty());
        assert_eq!(arc(3., (0., 0.), 10.).len(), RING_STEPS + 1);
    }
}
