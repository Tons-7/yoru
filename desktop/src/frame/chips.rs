use std::collections::BTreeSet;
use std::time::Duration;

use gpui::prelude::*;
use gpui::{
    App, Bounds, Context, ElementId, Hsla, Pixels, Role, SharedString, Stateful, Task, Window, div, point, px,
    relative, size,
};
use gpui_kit::TestSupportExt as _;

use super::bar::{Spot, measured};
use crate::look::{self, Class, Look, Words, u};
use crate::nav;
use crate::pages::{downloads, notices};
use crate::parts::layers::{self, At};
use crate::parts::{BAR, Space, icon, ring_inside, tip};
use crate::rules::activity::{Activity, DoneFlash, Mark, SpeedUnit, Still, speed, total_speed};
use crate::rules::alerts;
use crate::rules::downloads::{Growth, Sections, episode_rows};
use crate::rules::options::{self, Facts};
use crate::server::now_millis;
use crate::state::fetching::{AccessNow, DownloadsNow, NewestNotes, PrefsOf, UpdatedSince};
use crate::state::places::Place;
use crate::state::store::{Watch, watch};
use crate::state::tabs::How;

const LOOK_AGAIN: Duration = Duration::from_secs(5);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Usual,
    Accent,
    Good,
    Wait,
    Bad,
}

impl Tone {
    pub fn ink(self, look: &Look) -> Hsla {
        match self {
            Self::Usual => look.body,
            Self::Accent => look.accent_text,
            Self::Good => look.good,
            Self::Wait => look.wait,
            Self::Bad => look.bad,
        }
    }

    fn fill(self, look: &Look) -> Hsla {
        if self == Self::Usual || look.plain { look.control } else { self.ink(look).opacity(0.12) }
    }

    fn over(self, look: &Look) -> Hsla {
        if self == Self::Usual || look.plain { look.control_hover } else { self.ink(look).opacity(0.2) }
    }
}

pub fn chip(
    id: impl Into<ElementId>,
    sign: &'static str,
    words: impl Into<SharedString>,
    name: impl Into<SharedString>,
    tone: Tone,
    small: bool,
    cx: &App,
) -> Stateful<gpui::Div> {
    let look = look::of(cx);
    let (ink, fill, over) = (tone.ink(look), tone.fill(look), tone.over(look));
    let (words, name) = (words.into(), name.into());
    div()
        .id(id)
        .group("chip")
        .role(Role::Button)
        .aria_label(name)
        .tab_index(0)
        .occlude()
        .h(u(44.))
        .min_w(u(44.))
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .rounded(u(12.))
        .cursor_pointer()
        .focus_visible(|chip| chip.shadow(ring_inside(look)))
        .when(small, |chip| chip.tooltip(tip(words.clone())))
        .child(
            div().rounded_full().bg(look.page.opacity(0.85)).child(
                div()
                    .relative()
                    .h(u(32.))
                    .flex()
                    .items_center()
                    .gap(u(6.))
                    .px(u(if small { 8. } else { 12. }))
                    .rounded_full()
                    .overflow_hidden()
                    .bg(fill)
                    .group_hover("chip", move |face| face.bg(over))
                    .whitespace_nowrap()
                    .child(icon(sign).size(u(16.)).text_color(ink))
                    .when(!small, |face| face.child(div().small_words().text_color(ink).child(words))),
            ),
        )
}

fn moving_words(
    sections: &Sections,
    unit: SpeedUnit,
    paused: bool,
    done: bool,
) -> Option<(&'static str, String, Tone)> {
    let activity = Activity::of_downloads(sections);
    let count = match activity.mark(done) {
        Mark::Nothing => return None,
        Mark::Done => return Some(("circle-check", "All done".into(), Tone::Good)),
        Mark::Trouble => {
            return Some(("circle-alert", format!("{} failed", activity.trouble), Tone::Bad));
        }
        Mark::Count(count) => count,
    };
    if paused || activity.still == Some(Still::Paused) {
        return Some(("circle-pause", format!("Paused · {count}"), Tone::Usual));
    }
    let tone = if activity.trouble > 0 { Tone::Bad } else { Tone::Usual };
    if activity.still == Some(Still::Waiting) {
        return Some(("hourglass", format!("{count} waiting"), tone));
    }
    let running = sections.active.len() + sections.searching.len();
    let mbps = total_speed(&sections.active);
    let words = if mbps > 0. { format!("{running} · {}", speed(mbps, unit)) } else { running.to_string() };
    Some(("arrow-down", words, tone))
}

pub struct Moving {
    traffic: Watch<DownloadsNow>,
    prefs: Watch<PrefsOf>,
    growth: Growth,
    flash: DoneFlash,
    later: Option<Task<()>>,
    place: Spot,
    panel: u64,
}

fn corner(window: &Window) -> Bounds<Pixels> {
    let (width, bar) = (window.viewport_size().width, window.rem_size() * (BAR / 16.));
    Bounds::new(point(px(0.), px(0.)), size(width - window.rem_size(), bar))
}

impl Moving {
    pub fn panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let panel = self.panel;
        let chip = self.place.get();
        let at = if chip.size.width > px(0.) { chip } else { corner(window) };
        let moving = cx.entity();
        window.defer(cx, move |window, cx| {
            if !layers::close_one(panel, window, cx) {
                let panel = downloads::now(At::UnderRight(at), window, cx);
                moving.update(cx, |moving, _| moving.panel = panel);
            }
        });
    }

    pub fn new(cx: &mut Context<Self>) -> Self {
        Self {
            traffic: watch(DownloadsNow, cx),
            prefs: watch(PrefsOf(0), cx),
            growth: Growth::default(),
            flash: DoneFlash::default(),
            later: None,
            place: Spot::default(),
            panel: 0,
        }
    }
}

impl Render for Moving {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.place.set(Bounds::default());
        let Some(traffic) = self.traffic.data(cx) else {
            return div();
        };
        let now = now_millis();
        let rows = episode_rows(&traffic.downloads.items, &mut self.growth, now);
        let sections = Sections::sort(rows, &traffic.queue.items, &BTreeSet::new());
        let activity = Activity::of_downloads(&sections);
        let done = self.flash.see(&activity, now);
        self.later = done.then(|| {
            let wait = cx.background_executor().timer(LOOK_AGAIN);
            cx.spawn(async move |moving, cx| {
                wait.await;
                let _ = moving.update(cx, |_, cx| cx.notify());
            })
        });
        let unit =
            self.prefs.data(cx).map(|prefs| SpeedUnit::from_setting(prefs.word("display.speed"))).unwrap_or_default();
        let Some((sign, words, tone)) = moving_words(&sections, unit, traffic.queue.paused, done) else {
            return div();
        };
        let small = matches!(Space::of(window).class, Class::S | Class::M);
        let look = look::of(cx);
        let line = tone.ink(look);
        let line = if tone == Tone::Usual { look.accent } else { line };
        let share = activity.ring().filter(|ring| !ring.spins).map(|ring| ring.share as f32);
        let name = format!("Downloads: {}", activity.spoken(done));
        div()
            .relative()
            .child(measured(&self.place))
            .child(
                chip("downloads-now", sign, words, name, tone, small, cx)
                    .on_click(cx.listener(|moving, _, window, cx| moving.panel(window, cx)))
                    .test_support(),
            )
            .children(share.map(|share| {
                div()
                    .absolute()
                    .left(u(12.))
                    .right(u(12.))
                    .bottom(u(3.))
                    .h(u(2.))
                    .rounded_full()
                    .bg(look.edge)
                    .child(div().h_full().w(relative(share)).rounded_full().bg(line))
            }))
    }
}

pub struct Bell {
    notes: Watch<NewestNotes>,
    place: Spot,
}

impl Bell {
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self { notes: watch(NewestNotes, cx), place: Spot::default() }
    }
}

impl Render for Bell {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let unread = self.notes.data(cx).map_or(0, |notes| notes.unread);
        let count = alerts::badge(unread);
        let look = look::of(cx);
        let name = if unread > 0 { format!("Notifications, {unread} new") } else { "Notifications".into() };
        let at = self.place.clone();
        div()
            .relative()
            .child(measured(&self.place))
            .child(crate::parts::button::icon_button("bell", "bell", name).on_click(move |event, window, cx| {
                match nav::how(event, cx) {
                    How::Here => {
                        notices::panel(At::UnderRight(at.get()), window, cx);
                    }
                    how => {
                        nav::open_as(Place::Notifications, how, window, cx);
                    }
                }
            }))
            .when(!count.is_empty(), |bell| {
                bell.child(
                    div()
                        .absolute()
                        .top(u(4.))
                        .left(u(24.))
                        .min_w(u(18.))
                        .h(u(18.))
                        .px(u(5.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded_full()
                        .bg(look.accent)
                        .tiny_words()
                        .text_color(look.on_accent)
                        .child(count),
                )
            })
    }
}

pub struct DownloadsDot {
    traffic: Watch<DownloadsNow>,
}

impl DownloadsDot {
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self { traffic: watch(DownloadsNow, cx) }
    }
}

fn dot(colour: Hsla) -> gpui::Div {
    div().size(u(8.)).rounded_full().bg(colour)
}

impl Render for DownloadsDot {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let stuck = self.traffic.data(cx).is_some_and(|traffic| {
            let rows = episode_rows(&traffic.downloads.items, &mut Growth::default(), now_millis());
            let sections = Sections::sort(rows, &traffic.queue.items, &BTreeSet::new());
            traffic.queue.short.is_some() || !sections.failed.is_empty()
        });
        if stuck { dot(look::of(cx).bad_mark) } else { div() }
    }
}

pub struct SettingsDot {
    since: Watch<UpdatedSince>,
    prefs: Watch<PrefsOf>,
    access: Watch<AccessNow>,
}

impl SettingsDot {
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self { since: watch(UpdatedSince, cx), prefs: watch(PrefsOf(0), cx), access: watch(AccessNow, cx) }
    }
}

impl Render for SettingsDot {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (since, prefs, access) = (self.since.data(cx), self.prefs.data(cx), self.access.data(cx));
        let fresh = since.zip(prefs).is_some_and(|(since, prefs)| {
            let seen = prefs.word("settings.new_seen");
            let from = options::news_since(&since.updated_from, seen);
            let facts = Facts { prefs: Some(&prefs), access: access.as_deref(), ..Facts::default() };
            from.is_some_and(|from| !options::news(from, &facts).is_empty())
        });
        if fresh { dot(look::of(cx).accent) } else { div() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rules::downloads::Row;
    use crate::server::downloads::{Download, QueueState, Queued};

    fn row(hash: &str, mbps: f64) -> Row {
        let download =
            Download { info_hash: hash.into(), mbps, total_bytes: 100, bytes_on_disk: 40, ..Download::default() };
        Row { download, ..Row::default() }
    }

    fn said(sections: &Sections, paused: bool, done: bool) -> Option<(String, Tone)> {
        moving_words(sections, SpeedUnit::Bits, paused, done).map(|(_, words, tone)| (words, tone))
    }

    #[test]
    fn the_chip_is_gone_when_nothing_moves() {
        assert_eq!(said(&Sections::default(), false, false), None);
        assert_eq!(said(&Sections::default(), false, true), Some(("All done".into(), Tone::Good)));
    }

    #[test]
    fn the_chip_tells_count_and_speed() {
        let two = Sections { active: vec![row("a", 30.), row("b", 18.2)], ..Sections::default() };
        assert_eq!(said(&two, false, false), Some(("2 · 48.2 Mbps".into(), Tone::Usual)));
        let slow = Sections { active: vec![row("a", 0.)], ..Sections::default() };
        assert_eq!(said(&slow, false, false), Some(("1".into(), Tone::Usual)));
    }

    #[test]
    fn waiting_paused_and_failed_are_named() {
        let wish = |state| Queued { state, ..Queued::default() };
        let waits = Sections { waiting: vec![wish(QueueState::Pending); 3], ..Sections::default() };
        assert_eq!(said(&waits, false, false), Some(("3 waiting".into(), Tone::Usual)));
        assert_eq!(said(&waits, true, false), Some(("Paused · 3".into(), Tone::Usual)));
        let stopped = Sections { waiting: vec![wish(QueueState::Paused); 2], ..Sections::default() };
        assert_eq!(said(&stopped, false, false), Some(("Paused · 2".into(), Tone::Usual)));
    }
}
