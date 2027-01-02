use std::collections::BTreeSet;
use std::time::{Duration, Instant};

use gpui::prelude::*;
use gpui::{
    AnyElement, App, Context, Div, FocusHandle, Focusable, Hsla, KeyDownEvent, Role, SharedString, Window, div,
    relative,
};
use gpui_kit::TestSupportExt as _;

use super::board::plain_reason;
use super::device::{named, saving_row};
use super::draw::{CHANGE, DOWNLOAD_ANYWAY, answer};
use super::{acts, clock, menus, now_millis, unit};
use crate::actions::pc;
use crate::here::on_the_pc;
use crate::images::picture;
use crate::look::{self, Look, Words, u};
use crate::nav;
use crate::parts::button::{Button, button, icon_button};
use crate::parts::layers::{self, At, Question};
use crate::parts::{BAR, icon, is_letter, ring_inside};
use crate::rules::activity::{SpeedUnit, capital, episode_count, size, whole_numbers};
use crate::rules::downloads::{
    Act, Growth, NoticeKind, PanelLine, PanelShow, Row, Sections, USE_MOBILE, all_stopped, episode_rows, episode_span,
    notices, panel, panel_counts, retry_note, row_details, row_hold, whole_percent,
};
use crate::server::downloads::{QueueState, Queued};
use crate::state::fetching::{AccessNow, DownloadsNow, PrefsOf, Traffic};
use crate::state::places::{Downloads as Asked, Place};
use crate::state::saved;
use crate::state::store::{Look as Got, Watch, watch};

const WIDE: f32 = 420.;
const TALLEST: f32 = 520.;
const AROUND_LIST: f32 = 168.;
const NOTICE: f32 = 68.;
const STILL_HELD: Duration = Duration::from_millis(1100);
const COVER: (f32, f32) = (36., 52.);
const SILENT: &str = "Found a release, but nobody has sent anything yet. Yoru tries again after 10 quiet minutes.";

pub struct Now {
    traffic: Watch<DownloadsNow>,
    prefs: Watch<PrefsOf>,
    access: Watch<AccessNow>,
    growth: Growth,
    focus: FocusHandle,
    pressed: Option<Instant>,
}

pub fn now(at: At, window: &mut Window, cx: &mut App) -> u64 {
    let pressed = window.last_input_was_keyboard().then(Instant::now);
    let view = cx.new(|cx| {
        if let Some(own) = saved::own(cx) {
            cx.observe(&own, |_, _, cx| cx.notify()).detach();
        }
        Now {
            traffic: watch(DownloadsNow, cx),
            prefs: watch(PrefsOf(0), cx),
            access: watch(AccessNow, cx),
            growth: Growth::default(),
            focus: cx.focus_handle(),
            pressed,
        }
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

fn tried_again(wish: Option<&Queued>, stopped: bool) -> Option<String> {
    let again = capital(&retry_note(wish, stopped, clock()));
    if again.is_empty() {
        return None;
    }
    let why = plain_reason(wish.and_then(|wish| wish.error.as_deref()).unwrap_or_default());
    Some(if why.is_empty() { again } else { format!("{why} {again}") })
}

pub fn wish_note(wish: &Queued, note: &str, stopped: bool) -> (String, bool) {
    if let Some(words) = tried_again(Some(wish), stopped) {
        return (words, false);
    }
    if wish.state == QueueState::Failed {
        let error = wish.error.as_deref().unwrap_or_default();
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

fn small(words: String, ink: Hsla) -> Div {
    div().small_words().text_color(ink).child(words)
}

fn head(name: String, badge: Option<&'static str>, side: String, buttons: Vec<Button>, look: &Look) -> Div {
    let badge = badge.map(|words| {
        let face = div().flex_none().px(u(6.)).py(u(1.)).rounded(u(6.)).bg(look.tint);
        face.tiny_words().text_color(look.on_tint).child(words)
    });
    let name = div().min_w_0().truncate().label_words().text_color(look.text).child(name);
    div()
        .min_h(u(44.))
        .flex()
        .items_center()
        .gap(u(8.))
        .child(div().flex_1().min_w_0().flex().items_center().gap(u(8.)).child(name).children(badge))
        .when(!side.is_empty(), |line| line.child(small(side, look.muted).flex_none()))
        .when(!buttons.is_empty(), |line| line.child(div().flex_none().flex().children(buttons)))
}

fn leave(wish: &Queued, got: Option<&Row>) -> Button {
    let (own, started) = (wish.clone(), got.cloned());
    let name = format!("Take episode {} out of the queue", wish.episode);
    let button = icon_button(SharedString::from(format!("leave-{}-{}", wish.anime_id, wish.ep_key)), "x", name);
    let Some(started) = started.filter(|row| row.bytes_on_disk > 0) else {
        return button.tip("Remove from queue").on_click(move |_, _, cx| pc::leave_queue(&own, None, cx));
    };
    button.tip("Remove from the queue and delete what it got").on_click(move |_, window, cx| {
        let (own, started) = (own.clone(), started.clone());
        let question = Question {
            title: format!("Remove episode {} from the queue?", own.episode).into(),
            words: "What it has downloaded so far is deleted too.".into(),
            yes: format!("Delete {}", size(started.bytes_on_disk)).into(),
            no: "Keep it".into(),
            red: true,
        };
        layers::ask(question, move |_, cx| pc::leave_queue(&own, Some(&started), cx), window, cx);
    })
}

fn card(look: &Look) -> Div {
    div().w_full().rounded(u(12.)).bg(look.card).when(look.outline > 0., |all| all.border_1().border_color(look.line))
}

impl Now {
    fn sections(&mut self, traffic: &Traffic) -> Sections {
        let rows = episode_rows(&traffic.downloads.items, &mut self.growth, now_millis());
        Sections::sort(rows, &traffic.queue.items, &BTreeSet::new())
    }

    fn row(row: &Row, queue: &[Queued], unit: SpeedUnit, stopped: bool, look: &Look) -> AnyElement {
        let name = if row.episode.is_empty() { row.name.clone() } else { format!("Episode {}", row.episode) };
        let hold = row_hold(row, queue).map(|hold| {
            let (stop, own) = (hold.act == Act::Pause, row.clone());
            let sign = if stop { "pause" } else { "play" };
            icon_button(SharedString::from(format!("hold-{}", row.key)), sign, format!("{} {name}", hold.label))
                .tip(hold.hint.clone())
                .off(hold.disabled.then(|| SharedString::from(hold.hint)))
                .on_click(move |_, _, cx| pc::pause(vec![own.clone()], stop, cx))
        });
        let drop = (!row.pinned).then(|| {
            let own = row.clone();
            icon_button(SharedString::from(format!("drop-{}", row.key)), "x", format!("Stop and remove {name}"))
                .tip("Stop and remove")
                .on_click(move |_, _, cx| pc::remove(std::slice::from_ref(&own), cx))
        });
        let buttons = hold.into_iter().chain(drop).collect();
        let percent = format!("{}%", whole_percent(row.percent));
        let warned = (!row.warning.is_empty()).then(|| small(capital(&row.warning), look.wait));
        let again = tried_again(row.wish.as_ref(), stopped).map(|words| small(words, look.wait));
        div()
            .flex()
            .flex_col()
            .gap(u(4.))
            .child(head(name, row.pinned.then_some("Playing"), percent, buttons, look))
            .child(bar(row.percent, !row.paused && !row.waiting, look))
            .child(small(whole_numbers(&row_details(row, unit, clock())), look.muted))
            .children(warned)
            .children(again)
            .into_any_element()
    }

    fn wish(wish: &Queued, got: Option<&Row>, note: &str, stopped: bool, look: &Look) -> AnyElement {
        let (words, bad) = wish_note(wish, note, stopped);
        let (id, own) = (format!("{}-{}", wish.anime_id, wish.ep_key), wish.clone());
        let turn = match wish.state {
            QueueState::Failed => Some(
                button(SharedString::from(format!("again-{id}")), "Try again")
                    .name(format!("Try episode {} again", wish.episode))
                    .on_click(move |_, _, cx| pc::try_again(&own, cx)),
            ),
            QueueState::Paused => Some(
                icon_button(
                    SharedString::from(format!("hold-{id}")),
                    "play",
                    format!("Resume episode {}", wish.episode),
                )
                .tip("Resume")
                .on_click(move |_, _, cx| pc::hold_wish(&own, false, cx)),
            ),
            _ => None,
        };
        let buttons = turn.into_iter().chain([leave(wish, got)]).collect();
        let percent = got.map(|row| format!("{}%", whole_percent(row.percent))).unwrap_or_default();
        div()
            .flex()
            .flex_col()
            .gap(u(4.))
            .child(head(format!("Episode {}", wish.episode), None, percent, buttons, look))
            .children(got.map(|row| bar(row.percent, false, look)))
            .child(small(words, if bad { look.bad } else { look.muted }))
            .into_any_element()
    }

    fn line(line: &PanelLine, queue: &[Queued], unit: SpeedUnit, stopped: bool, look: &Look) -> AnyElement {
        match line {
            PanelLine::Row(row) => Self::row(row, queue, unit, stopped, look),
            PanelLine::Waiting(words) => {
                head(words.clone(), None, "Waiting".into(), Vec::new(), look).into_any_element()
            }
            PanelLine::Failed { anime_id, episodes, why } => {
                let (id, numbers, span) = (*anime_id, episodes.clone(), episode_span(episodes));
                let words = if why.is_empty() { "Failed".to_string() } else { plain_reason(why) };
                let again = button(SharedString::from(format!("again-{id}-{}", numbers[0])), "Try again")
                    .name(format!("Try {span} again"))
                    .on_click(move |_, _, cx| pc::try_many(id, numbers.clone(), cx));
                let top = head(span, None, String::new(), vec![again], look);
                div().flex().flex_col().gap(u(4.)).child(top).child(small(words, look.bad)).into_any_element()
            }
            PanelLine::Wish { wish, got, note } => Self::wish(wish, got.as_deref(), note, stopped, look),
        }
    }

    fn show(show: &PanelShow, queue: &[Queued], unit: SpeedUnit, stopped: bool, look: &Look) -> AnyElement {
        let (id, over, ring) = (show.anime_id, look.hover_row, ring_inside(look));
        let name = SharedString::from(show.title.clone());
        let cover = show.cover.clone().map(|cover| {
            picture(Some(SharedString::from(cover))).flex_none().w(u(COVER.0)).h(u(COVER.1)).rounded(u(6.))
        });
        let title = div().flex_1().min_w_0().strong_words().text_color(look.text).line_clamp(2).text_ellipsis();
        let top = div()
            .id("title")
            .p(u(8.))
            .flex()
            .items_center()
            .gap(u(12.))
            .rounded(u(8.))
            .children(cover)
            .child(title.child(name.clone()))
            .when(id != 0, |top| {
                top.role(Role::Link)
                    .aria_label(name)
                    .tab_index(0)
                    .cursor_pointer()
                    .hover(move |top| top.bg(over))
                    .focus_visible(move |top| top.shadow(ring))
                    .on_click(move |_, window, cx| go(Place::Show(id), window, cx))
                    .child(icon("chevron-right").size(u(16.)).flex_none().text_color(look.muted))
            });
        let lines = show.lines.iter().map(|line| Self::line(line, queue, unit, stopped, look));
        card(look)
            .id(SharedString::from(show.key.clone()))
            .p(u(4.))
            .pb(u(12.))
            .flex()
            .flex_col()
            .child(top)
            .child(div().px(u(8.)).flex().flex_col().gap(u(4.)).children(lines))
            .into_any_element()
    }

    fn told(&self, traffic: &Traffic, sections: &Sections, look: &Look, cx: &App) -> Option<impl IntoElement + use<>> {
        let host = self.access.data(cx).is_none_or(|access| access.host);
        let all = notices(traffic.downloads.engine.as_ref(), &traffic.queue, sections, host);
        let told = all.into_iter().find(|told| told.kind != NoticeKind::Paused)?;
        let made: Vec<_> = told
            .buttons
            .iter()
            .map(|words| {
                let words = *words;
                let made = button(SharedString::from(format!("now-{words}")), words);
                let made = if words == CHANGE { made.plain() } else { made };
                made.on_click(move |_, window, cx| {
                    if !matches!(words, DOWNLOAD_ANYWAY | USE_MOBILE) {
                        layers::close(window, cx);
                    }
                    answer(words, window, cx);
                })
            })
            .collect();
        Some(
            div()
                .flex()
                .when(made.len() > 1, |all| all.flex_wrap())
                .items_center()
                .gap(u(12.))
                .child(
                    div()
                        .id("now-why")
                        .role(Role::Status)
                        .aria_label(told.text.clone())
                        .flex_1()
                        .min_w(u(180.))
                        .small_words()
                        .text_color(look.wait)
                        .child(told.text),
                )
                .children(made),
        )
    }

    fn savings(look: &Look, cx: &App) -> Option<AnyElement> {
        let own = saved::own(cx)?;
        let own = own.read(cx);
        let rows = own.savings().into_iter().map(|(title, saving, place)| {
            saving_row(named(&title, saving.episode, own.is_film(saving.anime_id)), saving, place, cx)
        });
        let rows: Vec<AnyElement> = rows.collect();
        (!rows.is_empty()).then(|| {
            let words = small("Saving to this device".into(), look.muted);
            card(look).px(u(12.)).pt(u(12.)).pb(u(4.)).child(words).children(rows).into_any_element()
        })
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if event.keystroke.key == "enter" && self.focus.is_focused(window) && !event.keystroke.modifiers.modified() {
            cx.stop_propagation();
            all(window, cx);
        }
        let letters = crate::pages::settings::here("own.letters", cx) != "false";
        if letters && is_letter(&event.keystroke) && event.keystroke.key == "d" {
            cx.stop_propagation();
            let held = event.is_held || self.pressed.is_some_and(|before| before.elapsed() < STILL_HELD);
            self.pressed = Some(Instant::now());
            if !held {
                layers::close(window, cx);
            }
        }
    }

    fn quiet(words: String, look: &Look) -> AnyElement {
        small(words, look.muted).py(u(20.)).text_center().into_any_element()
    }

    fn lost(look: &Look, cx: &mut Context<Self>) -> AnyElement {
        div()
            .py(u(16.))
            .flex()
            .items_center()
            .justify_center()
            .gap(u(12.))
            .small_words()
            .text_color(look.muted)
            .child("Couldn't load downloads.")
            .child(button("now-again", "Try again").on_click(cx.listener(|now, _, _, cx| now.traffic.again(cx))))
            .into_any_element()
    }
}

fn tallest(window: f32, told: bool) -> f32 {
    (window - BAR - AROUND_LIST - if told { NOTICE } else { 0. }).clamp(120., TALLEST)
}

impl Render for Now {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = look::of(cx).clone();
        let prefs = self.prefs.data(cx);
        let unit = unit(prefs.as_deref());
        let traffic = self.traffic.data(cx);
        let sections = traffic.as_ref().map(|traffic| self.sections(traffic)).unwrap_or_default();
        let told = traffic.as_ref().and_then(|traffic| self.told(traffic, &sections, &look, cx));
        let saving = Self::savings(&look, cx);
        let shows = panel(&sections);
        let quiet = match &traffic {
            None if matches!(self.traffic.look(cx), Got::Failed(_) | Got::Away) => Some(Self::lost(&look, cx)),
            None => Some(Self::quiet("Loading…".into(), &look)),
            Some(_) if !shows.is_empty() => None,
            Some(_) if saving.is_some() => Some(Self::quiet(format!("Nothing is downloading {}.", on_the_pc()), &look)),
            Some(_) => Some(Self::quiet("Nothing is downloading.".into(), &look)),
        };
        let mut drawn: Vec<AnyElement> = Vec::new();
        if let Some(traffic) = &traffic {
            let (queue, stopped) = (&traffic.queue.items, all_stopped(&traffic.queue));
            drawn.extend(shows.iter().map(|show| Self::show(show, queue, unit, stopped, &look)));
        }
        let most = tallest(f32::from(window.viewport_size().height / window.rem_size()) * 16., told.is_some());
        let paused = traffic.as_ref().is_some_and(|traffic| traffic.queue.paused);
        let can_pause = paused || sections.can_pause();
        let finished = sections.finished.len();
        let see = if finished > 0 {
            format!("{finished} on disk · See all downloads")
        } else {
            "See all downloads".to_string()
        };
        let (hint, name) = if paused {
            ("Start downloading again", "Resume all")
        } else {
            ("Stop every download until you resume", "Pause all")
        };
        let (state, ink) = if paused {
            ("Paused".into(), look.wait)
        } else {
            (whole_numbers(&panel_counts(&sections, unit)), look.muted)
        };
        let copy = move |_: &gpui::ClickEvent, _: &mut Window, cx: &mut App| {
            if let Some(traffic) = &traffic {
                menus::copy(&sections, &traffic.queue, prefs.as_deref(), cx);
            }
        };
        let planned = self.traffic.data(cx).and_then(|traffic| {
            let later = &traffic.queue.later;
            let next = later.iter().map(|later| later.start_at).min()?;
            let count = later.iter().map(|later| later.episodes.len()).sum::<usize>();
            let films = later.iter().all(|later| later.film);
            let what = match (films, count) {
                (true, 1) => "1 film".to_string(),
                (true, many) => format!("{many} films"),
                _ => episode_count(count),
            };
            let when = crate::actions::clock().planned(next);
            let words = if count == 1 {
                format!("{what} scheduled: {when}")
            } else {
                format!("{what} scheduled, the next {when}")
            };
            Some(button("now-later", words).icon("clock").plain().on_click(|_, window, cx| all(window, cx)))
        });
        let title = div().section_words().text_color(look.text).child("Downloads");
        let title = div().flex_1().min_w_0().child(title);
        let title = title.when(!state.is_empty(), |title| title.child(small(state, ink)));
        div()
            .id("now-panel")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .on_key_up(cx.listener(|now, _, _, _| now.pressed = None))
            .p(u(16.))
            .flex()
            .flex_col()
            .gap(u(12.))
            .child(div().min_h(u(44.)).flex().items_center().gap(u(12.)).child(title).when(can_pause, |line| {
                line.child(
                    button("now-pause", name)
                        .icon(if paused { "play" } else { "pause" })
                        .tip(hint)
                        .on_click(move |_, _, cx| acts::pause_all(!paused, cx)),
                )
            }))
            .children(told)
            .child(
                div()
                    .id("now-list")
                    .max_h(u(most))
                    .overflow_y_scroll()
                    .restrict_scroll_to_axis()
                    .rounded(u(12.))
                    .child(div().flex().flex_col().gap(u(8.)).children(saving).children(quiet).children(drawn)),
            )
            .children(planned.map(|planned| div().flex().child(planned)))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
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

    #[test]
    fn the_list_leaves_room_for_the_rest() {
        assert_eq!(tallest(1000., false), TALLEST);
        assert!(tallest(560., true) < tallest(560., false));
        assert_eq!(tallest(200., true), 120.);
    }
}
