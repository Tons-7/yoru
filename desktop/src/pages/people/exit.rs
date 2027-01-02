use std::collections::BTreeSet;
use std::sync::Arc;

use gpui::prelude::*;
use gpui::{App, Context, FocusHandle, Focusable, Role, SharedString, Window, div};
use gpui_kit::TestSupportExt as _;

use crate::look::{self, Words, u};
use crate::pages::downloads::now_millis;
use crate::parts::button::button;
use crate::parts::layers;
use crate::rules::activity::size;
use crate::rules::downloads::{Growth, Sections, episode_rows};
use crate::server::system::{Activity, Elsewhere};
use crate::server::{Client, Reply};
use crate::state::fetching::Traffic;
use crate::state::store::Change;
use crate::state::undo;

const WIDE: f32 = 480.;
const FAILED: &str = "Couldn't exit Yoru";
pub const UNKNOWN: &str = "Yoru couldn't check for downloads or other devices watching.";
pub const THESE: &str = "These stop until you open Yoru again:";
pub const ROOM: &str = "Your watch-together room closes for everyone in it.";

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Stops {
    downloads: usize,
    left: i64,
    watching: Vec<Elsewhere>,
    guests: i64,
    unknown: bool,
}

impl Stops {
    pub fn of(traffic: Option<&Traffic>, activity: Option<&Activity>) -> Self {
        let unknown = traffic.is_none() || activity.is_none();
        let (watching, guests) = activity.map_or_else(Default::default, |now| (now.watching.clone(), now.guests));
        let Some(traffic) = traffic else { return Self { watching, guests, unknown, ..Self::default() } };
        let items = &traffic.downloads.items;
        let rows = episode_rows(items, &mut Growth::default(), now_millis());
        let sections = Sections::sort(rows, &traffic.queue.items, &BTreeSet::new());
        let moving: BTreeSet<&str> = sections.active.iter().map(|row| row.info_hash.as_str()).collect();
        let ours = items.iter().filter(|item| moving.contains(item.info_hash.as_str()));
        let left = ours.map(|item| (item.total_bytes - item.bytes_on_disk).max(0)).sum();
        Self { downloads: sections.active.len() + sections.searching.len(), left, watching, guests, unknown }
    }

    pub fn summary(&self) -> String {
        let watching = match self.watching.as_slice() {
            [] => String::new(),
            [one] => format!("{} is watching", one.device),
            many => format!("{} devices watching", many.len()),
        };
        let downloads = if self.downloads > 0 { format!("{} downloading", self.downloads) } else { String::new() };
        let people = if self.guests == 1 { "person" } else { "people" };
        let guests = if self.guests > 0 { format!("{} {people} in your room", self.guests) } else { String::new() };
        let parts = [downloads, watching, guests];
        parts.into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>().join(" · ")
    }

    fn asks(&self) -> bool {
        self.unknown || !self.summary().is_empty()
    }

    fn lines(&self) -> Vec<String> {
        let mut lines = Vec::new();
        if self.downloads > 0 {
            let count = if self.downloads == 1 { "1 download".into() } else { format!("{} downloads", self.downloads) };
            let left = if self.left > 0 { format!(" ({} left)", size(self.left)) } else { String::new() };
            lines.push(count + &left);
        }
        lines.extend(self.watching.iter().map(|one| {
            let title = if one.title.is_empty() { "an episode" } else { &one.title };
            let episode = if one.episode > 0 { format!(", episode {}", one.episode) } else { String::new() };
            format!("{} is watching {title}{episode}", one.device)
        }));
        lines
    }
}

fn check(yoru: &Client) -> Reply<(Stops, bool)> {
    let traffic = yoru
        .downloads()
        .and_then(|downloads| Ok(Traffic { downloads: Arc::new(downloads), queue: Arc::new(yoru.queue()?) }));
    if traffic.as_ref().is_err_and(|fault| fault.away()) {
        return Ok((Stops::of(None, None), false));
    }
    let tray = yoru.startup().is_ok_and(|startup| startup.tray);
    Ok((Stops::of(traffic.ok().as_ref(), yoru.activity().ok().as_ref()), tray))
}

fn leave(cx: &mut App) {
    let again: Box<dyn FnOnce(&mut App)> = Box::new(leave);
    let held = std::cell::RefCell::new(Some(again));
    Change::new(|yoru| yoru.exit())
        .then(|_, cx| cx.quit())
        .otherwise(move |fault, cx| {
            if fault.away() {
                return cx.quit();
            }
            let words = if fault.words.is_empty() { FAILED.into() } else { format!("{FAILED}: {}", fault.words) };
            undo::warn(words, held.borrow_mut().take(), cx);
        })
        .send(cx);
}

pub fn ask(window: &mut Window, cx: &mut App) {
    undo::finish_all(cx);
    let handle = window.window_handle();
    Change::new(check)
        .then(move |(stops, tray), cx| {
            if !stops.asks() {
                return leave(cx);
            }
            let (stops, tray) = (stops.clone(), *tray);
            let _ = handle.update(cx, |_, window, cx| {
                let view = cx.new(|cx| Exit::new(stops, tray, cx));
                layers::dialog("Exit Yoru?", view, WIDE, window, cx);
            });
        })
        .send(cx);
}

struct Exit {
    stops: Stops,
    tray: bool,
    exiting: bool,
    failed: SharedString,
    safe: FocusHandle,
}

impl Focusable for Exit {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.safe.clone()
    }
}

impl Exit {
    fn new(stops: Stops, tray: bool, cx: &mut Context<Self>) -> Self {
        Self { stops, tray, exiting: false, failed: SharedString::default(), safe: cx.focus_handle() }
    }

    fn go(&mut self, cx: &mut Context<Self>) {
        (self.exiting, self.failed) = (true, SharedString::default());
        let view = cx.weak_entity();
        Change::new(|yoru| yoru.exit())
            .then(|_, cx| cx.quit())
            .otherwise(move |fault, cx| {
                if fault.away() {
                    return cx.quit();
                }
                let words = if fault.words.is_empty() { FAILED.to_string() } else { fault.words.clone() };
                let _ = view.update(cx, |exit, cx| {
                    (exit.exiting, exit.failed) = (false, words.into());
                    cx.notify();
                });
            })
            .send(cx);
        cx.notify();
    }
}

impl Render for Exit {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = look::of(cx).clone();
        let lines = self.stops.lines();
        let words = |words: &'static str| div().body_words().text_color(look.body).child(words);
        let tray = |_: &gpui::ClickEvent, window: &mut Window, _: &mut App| window.remove_window();
        div()
            .flex()
            .flex_col()
            .gap(u(8.))
            .when(self.stops.unknown, |all| all.child(words(UNKNOWN)))
            .when(!lines.is_empty(), |all| all.child(words(THESE)))
            .children(lines.into_iter().map(|line| {
                div()
                    .flex()
                    .gap(u(8.))
                    .body_words()
                    .text_color(look.text)
                    .child(div().text_color(look.muted).child("•"))
                    .child(div().flex_1().min_w_0().child(line))
            }))
            .when(self.stops.guests > 0, |all| all.child(words(ROOM)))
            .when(!self.failed.is_empty(), |all| {
                let failed = self.failed.clone();
                all.child(
                    div()
                        .id("exit-failed")
                        .role(Role::Alert)
                        .aria_label(failed.clone())
                        .small_words()
                        .text_color(look.bad)
                        .child(failed)
                        .test_support(),
                )
            })
            .child(
                div()
                    .pt(u(12.))
                    .flex()
                    .flex_wrap()
                    .justify_end()
                    .gap(u(8.))
                    .child(button("exit-cancel", "Cancel").plain().focus(&self.safe).on_click(|_, window, cx| {
                        layers::close(window, cx);
                    }))
                    .when(self.tray, |line| line.child(button("exit-tray", "Keep running in the tray").on_click(tray)))
                    .child(
                        button("exit-yes", if self.exiting { "Exiting…" } else { "Exit Yoru" })
                            .full_red()
                            .busy(self.exiting)
                            .on_click(cx.listener(|exit, _, _, cx| exit.go(cx))),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::server::downloads::{Download, Downloads, Queue};

    fn watching(device: &str, title: &str, episode: i64) -> Elsewhere {
        Elsewhere { device: device.into(), title: title.into(), episode }
    }

    #[test]
    fn nothing_running_needs_no_question() {
        let stops = Stops::of(Some(&Traffic::default()), Some(&Activity::default()));
        assert!(!stops.asks() && stops.summary().is_empty() && stops.lines().is_empty());
    }

    #[test]
    fn a_failed_check_asks() {
        assert!(Stops::of(None, Some(&Activity::default())).asks());
        assert!(Stops::of(Some(&Traffic::default()), None).asks());
    }

    #[test]
    fn it_names_who_watches() {
        let now = Activity { watching: vec![watching("iPhone", "", 0)], guests: 1 };
        let stops = Stops::of(Some(&Traffic::default()), Some(&now));
        assert_eq!(stops.summary(), "iPhone is watching · 1 person in your room");
        assert_eq!(stops.lines(), ["iPhone is watching an episode"]);
        let two = Activity { watching: vec![watching("iPhone", "Frieren", 3), watching("TV", "", 0)], guests: 2 };
        let stops = Stops::of(Some(&Traffic::default()), Some(&two));
        assert_eq!(stops.summary(), "2 devices watching · 2 people in your room");
        assert_eq!(stops.lines()[0], "iPhone is watching Frieren, episode 3");
    }

    #[test]
    fn it_counts_what_is_left_to_download() {
        let moving = Download {
            info_hash: "a".into(),
            mbps: 4.,
            total_bytes: 3 << 30,
            bytes_on_disk: 1 << 30,
            ..Download::default()
        };
        let downloads = Arc::new(Downloads { items: vec![moving], ..Downloads::default() });
        let traffic = Traffic { downloads, queue: Arc::new(Queue::default()) };
        let stops = Stops::of(Some(&traffic), Some(&Activity::default()));
        assert_eq!(stops.summary(), "1 downloading");
        assert!(stops.lines()[0].starts_with("1 download (2"), "{:?}", stops.lines());
    }
}
