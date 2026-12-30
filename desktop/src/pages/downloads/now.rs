use std::collections::BTreeSet;

use gpui::prelude::*;
use gpui::{AnyElement, App, Context, FocusHandle, Focusable, KeyDownEvent, Role, SharedString, Window, div, relative};
use gpui_kit::TestSupportExt as _;
use gpui_kit::component::scroll::ScrollableElement as _;

use super::board::plain_reason;
use super::{acts, clock, free, menus, now_millis, unit};
use crate::actions;
use crate::images::picture;
use crate::look::{self, Look, Words, u};
use crate::nav;
use crate::parts::button::button;
use crate::parts::layers::{self, At};
use crate::rules::activity::{SpeedUnit, capital};
use crate::rules::downloads::{
    Growth, NoticeKind, PanelLine, PanelShow, Row, Sections, all_stopped, episode_rows, episode_span, notices, panel,
    retry_note, row_progress,
};
use crate::server::downloads::{QueueState, Queued};
use crate::state::fetching::{AccessNow, DownloadsNow, PrefsOf, Traffic};
use crate::state::places::{Downloads as Asked, Place};
use crate::state::store::{Look as Got, Watch, watch};

const WIDE: f32 = 400.;
const TALLEST: f32 = 480.;
const SILENT: &str = "Found a release, but nobody has sent anything yet. Yoru tries again after 10 quiet minutes.";

pub struct Now {
    traffic: Watch<DownloadsNow>,
    prefs: Watch<PrefsOf>,
    access: Watch<AccessNow>,
    growth: Growth,
    focus: FocusHandle,
}

pub fn now(at: At, window: &mut Window, cx: &mut App) -> u64 {
    let view = cx.new(|cx| Now {
        traffic: watch(DownloadsNow, cx),
        prefs: watch(PrefsOf(0), cx),
        access: watch(AccessNow, cx),
        growth: Growth::default(),
        focus: cx.focus_handle(),
    });
    layers::panel("Downloads", view, at, WIDE, window, cx)
}

impl Focusable for Now {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

fn go(place: Place, window: &mut Window, cx: &mut App) {
    layers::close(window, cx);
    nav::open(place, window, cx);
}

fn all(window: &mut Window, cx: &mut App) {
    go(Place::Downloads(Asked::default()), window, cx);
}

pub fn wish_note(wish: &Queued, note: &str, stopped: bool) -> (String, bool) {
    let error = wish.error.as_deref().unwrap_or_default();
    let again = retry_note(Some(wish), stopped, clock());
    if !again.is_empty() {
        let why = plain_reason(error);
        let again = capital(&again);
        return (if why.is_empty() { again } else { format!("{why} {again}") }, false);
    }
    if wish.state == QueueState::Failed {
        return (if error.is_empty() { "Failed".into() } else { plain_reason(error) }, true);
    }
    if wish.state == QueueState::Active && !wish.found.is_empty() {
        return (SILENT.into(), false);
    }
    (capital(note), false)
}

fn bar(percent: f64, moving: bool, look: &Look) -> impl IntoElement + use<> {
    let share = (percent / 100.).clamp(0., 1.) as f32;
    let fill = if moving { look.accent } else { look.muted };
    div()
        .id("progress")
        .role(Role::ProgressIndicator)
        .aria_label("Downloaded")
        .aria_numeric_value(percent.floor())
        .aria_min_numeric_value(0.)
        .aria_max_numeric_value(100.)
        .w_full()
        .h(u(4.))
        .rounded_full()
        .overflow_hidden()
        .bg(look.control)
        .child(div().h_full().rounded_full().w(relative(share)).bg(fill))
}

impl Now {
    fn sections(&mut self, traffic: &Traffic) -> Sections {
        let rows = episode_rows(&traffic.downloads.items, &mut self.growth, now_millis());
        Sections::sort(rows, &traffic.queue.items, &BTreeSet::new())
    }

    fn row(row: &Row, unit: SpeedUnit, look: &Look) -> AnyElement {
        let name = if row.episode.is_empty() { row.name.clone() } else { format!("Episode {}", row.episode) };
        let warned =
            (!row.warning.is_empty()).then(|| div().small_words().text_color(look.wait).child(row.warning.clone()));
        div()
            .flex()
            .flex_col()
            .gap(u(4.))
            .child(div().small_words().text_color(look.body).truncate().child(name))
            .child(bar(row.percent, !row.paused && !row.waiting, look))
            .child(div().small_words().text_color(look.muted).child(capital(&row_progress(row, unit, clock()))))
            .children(warned)
            .into_any_element()
    }

    fn line(line: &PanelLine, unit: SpeedUnit, stopped: bool, look: &Look) -> AnyElement {
        match line {
            PanelLine::Row(row) => Self::row(row, unit, look),
            PanelLine::Waiting(words) => div()
                .flex()
                .gap(u(8.))
                .small_words()
                .child(div().text_color(look.body).child(words.clone()))
                .child(div().text_color(look.muted).child("waiting"))
                .into_any_element(),
            PanelLine::Failed { anime_id, episodes, why } => {
                let (id, numbers, span) = (*anime_id, episodes.clone(), episode_span(episodes));
                let words = if why.is_empty() { "Failed".to_string() } else { plain_reason(why) };
                let again = button(SharedString::from(format!("again-{id}-{}", numbers[0])), "Try again")
                    .name(format!("Try {span} again"))
                    .on_click(move |_, _, cx| actions::pc::try_many(id, numbers.clone(), cx));
                let told = div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(u(4.))
                    .child(div().small_words().text_color(look.body).child(span))
                    .child(div().small_words().text_color(look.bad).child(words));
                div().flex().items_center().gap(u(12.)).child(told).child(again).into_any_element()
            }
            PanelLine::Wish { wish, got, note } => {
                let (words, bad) = wish_note(wish, note, stopped);
                let again = (wish.state == QueueState::Failed).then(|| {
                    let own = wish.clone();
                    button(SharedString::from(format!("again-{}-{}", wish.anime_id, wish.ep_key)), "Try again")
                        .name(format!("Try episode {} again", wish.episode))
                        .on_click(move |_, _, cx| actions::pc::try_again(&own, cx))
                });
                let told = div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(u(4.))
                    .child(div().small_words().text_color(look.body).child(format!("Episode {}", wish.episode)))
                    .children(got.as_ref().map(|row| bar(row.percent, false, look)))
                    .child(div().small_words().text_color(if bad { look.bad } else { look.muted }).child(words));
                div().flex().items_center().gap(u(12.)).child(told).children(again).into_any_element()
            }
        }
    }

    fn show(show: &PanelShow, unit: SpeedUnit, stopped: bool, look: &Look) -> impl IntoElement + use<> {
        div()
            .w_full()
            .p(u(12.))
            .flex()
            .flex_col()
            .gap(u(10.))
            .rounded(u(12.))
            .bg(look.card)
            .when(look.outline > 0., |all| all.border_1().border_color(look.line))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(u(10.))
                    .children(
                        show.cover
                            .clone()
                            .map(|cover| picture(Some(SharedString::from(cover))).w(u(26.)).h(u(38.)).rounded(u(4.))),
                    )
                    .child(div().min_w_0().strong_words().text_color(look.text).truncate().child(show.title.clone())),
            )
            .children(show.lines.iter().map(|line| Self::line(line, unit, stopped, look)))
    }

    fn told(&self, traffic: &Traffic, sections: &Sections, look: &Look, cx: &App) -> Option<impl IntoElement + use<>> {
        let host = self.access.data(cx).is_none_or(|access| access.host);
        let all = notices(traffic.downloads.engine.as_ref(), &traffic.queue, sections, host);
        let told = all.into_iter().find(|told| told.kind != NoticeKind::Paused)?;
        let made = told.buttons.first().map(|words| {
            let words = *words;
            button("now-notice", words).on_click(move |_, window, cx| match words {
                "Network setting" => {
                    layers::close(window, cx);
                    menus::network(window, cx);
                }
                "Free space" => {
                    layers::close(window, cx);
                    free::open(window, cx);
                }
                _ => acts::download_anyway(cx),
            })
        });
        Some(
            div()
                .flex()
                .items_center()
                .gap(u(12.))
                .child(
                    div()
                        .id("now-why")
                        .role(Role::Status)
                        .aria_label(told.text.clone())
                        .flex_1()
                        .min_w_0()
                        .small_words()
                        .text_color(look.wait)
                        .child(told.text),
                )
                .children(made),
        )
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if event.keystroke.key == "enter" && self.focus.is_focused(window) && !event.keystroke.modifiers.modified() {
            cx.stop_propagation();
            all(window, cx);
        }
    }

    fn quiet(words: &'static str, look: &Look) -> AnyElement {
        div().py(u(20.)).text_center().small_words().text_color(look.muted).child(words).into_any_element()
    }

    fn body(&mut self, look: &Look, cx: &mut Context<Self>) -> (Option<(bool, bool, Sections)>, AnyElement) {
        let Some(traffic) = self.traffic.data(cx) else {
            let failed = matches!(self.traffic.look(cx), Got::Failed(_) | Got::Away);
            let body = if failed {
                div()
                    .py(u(16.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap(u(12.))
                    .small_words()
                    .text_color(look.muted)
                    .child("Couldn't load downloads.")
                    .child(
                        button("now-again", "Try again").on_click(cx.listener(|now, _, _, cx| now.traffic.again(cx))),
                    )
                    .into_any_element()
            } else {
                Self::quiet("Loading…", look)
            };
            return (None, body);
        };
        let sections = self.sections(&traffic);
        let unit = unit(self.prefs.data(cx).as_deref());
        let stopped = all_stopped(&traffic.queue);
        let shows = panel(&sections);
        let list = if shows.is_empty() {
            Self::quiet("Nothing is downloading.", look)
        } else {
            let shows = shows.iter().map(|show| Self::show(show, unit, stopped, look));
            div()
                .id("now-list")
                .max_h(u(TALLEST))
                .overflow_y_scrollbar()
                .child(div().flex().flex_col().gap(u(8.)).children(shows))
                .into_any_element()
        };
        let told = self.told(&traffic, &sections, look, cx);
        let body = div().flex().flex_col().gap(u(12.)).children(told).child(list).into_any_element();
        (Some((traffic.queue.paused, traffic.queue.paused || sections.can_pause(), sections)), body)
    }
}

impl Render for Now {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = look::of(cx).clone();
        let (known, body) = self.body(&look, cx);
        let (paused, can_pause, sections) = known.unwrap_or_default();
        let finished = sections.finished.len();
        let see = if finished > 0 {
            format!("{finished} on disk · See all downloads")
        } else {
            "See all downloads".to_string()
        };
        let (hint, name) = if paused {
            ("Start downloading again", "Resume")
        } else {
            ("Stop every download until you resume", "Pause all")
        };
        let loaded = self.traffic.data(cx);
        let prefs = self.prefs.data(cx);
        let copy = move |_: &gpui::ClickEvent, _: &mut Window, cx: &mut App| {
            if let Some(traffic) = &loaded {
                menus::copy(&sections, &traffic.queue, prefs.as_deref(), cx);
            }
        };
        div()
            .id("now-panel")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .p(u(16.))
            .flex()
            .flex_col()
            .gap(u(12.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(u(4.))
                    .child(div().flex_1().section_words().text_color(look.text).child("Downloads"))
                    .when(paused, |line| {
                        line.child(div().mr(u(4.)).label_words().text_color(look.wait).child("Paused"))
                    })
                    .when(can_pause, |line| {
                        line.child(
                            button("now-pause", name)
                                .icon(if paused { "play" } else { "pause" })
                                .tip(hint)
                                .on_click(move |_, _, cx| acts::pause_all(!paused, cx)),
                        )
                    }),
            )
            .child(body)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(u(8.))
                    .child(button("see-all", see).main().on_click(|_, window, cx| all(window, cx)))
                    .child(
                        button("now-copy", "Copy details")
                            .plain()
                            .tip("Copy this list as text, to paste into a report")
                            .on_click(copy),
                    ),
            )
            .test_support()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wish_says_what_is_wrong_or_what_it_waits_for() {
        let wish = Queued { state: QueueState::Pending, ..Queued::default() };
        assert_eq!(wish_note(&wish, "waiting", false), ("Waiting".into(), false));
        let failed = Queued { state: QueueState::Failed, error: Some("no release found".into()), ..wish.clone() };
        assert_eq!(wish_note(&failed, "no release found", false), ("No release found.".into(), true));
        let quiet = Queued { state: QueueState::Active, found: "A release".into(), ..wish.clone() };
        assert_eq!(wish_note(&quiet, "Waiting for people sharing it", false), (SILENT.into(), false));
        let later = Queued { retry_at: 1, error: Some("nobody is sharing it".into()), ..wish };
        let (words, bad) = wish_note(&later, "waiting", false);
        assert!(words.starts_with("Nobody is sharing it. Tries again"), "{words}");
        assert!(!bad);
    }
}
