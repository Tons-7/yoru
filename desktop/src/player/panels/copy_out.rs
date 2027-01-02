use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use gpui::prelude::*;
use gpui::{App, Context, Entity, Global, SharedString, Window};

use crate::rules::activity::size;
use crate::server::{Client, Reply, Trouble};
use crate::state::{store, undo};
use crate::system::shell;

const EVERY: Duration = Duration::from_millis(500);

struct Going {
    name: SharedString,
    total: i64,
    part: PathBuf,
    bytes: Arc<AtomicU64>,
    stop: Arc<AtomicBool>,
}

static RUNS: Mutex<Option<Runs>> = Mutex::new(None);

struct Runs {
    name: String,
    total: i64,
    bytes: Arc<AtomicU64>,
    stop: Arc<AtomicBool>,
}

pub fn runs() -> Option<(String, u8)> {
    let runs = RUNS.lock().unwrap_or_else(PoisonError::into_inner);
    let now = runs.as_ref().filter(|now| !now.stop.load(Ordering::Relaxed))?;
    let got = now.bytes.load(Ordering::Relaxed) as f64;
    let percent = if now.total > 0 { (got / now.total as f64 * 100.).min(100.) } else { 0. };
    Some((now.name.clone(), percent as u8))
}

#[derive(Default)]
pub struct Copying {
    going: Option<Going>,
    turn: u64,
}

struct Held(Entity<Copying>);

impl Global for Held {}

pub fn copying(cx: &mut App) -> Entity<Copying> {
    if let Some(held) = cx.try_global::<Held>() {
        return held.0.clone();
    }
    let made = cx.new(|cx: &mut Context<Copying>| {
        cx.on_app_quit(|copying: &mut Copying, _| {
            if let Some(going) = copying.going.take() {
                going.stop.store(true, Ordering::Relaxed);
                let _ = std::fs::remove_file(&going.part);
            }
            async {}
        })
        .detach();
        Copying::default()
    });
    cx.set_global(Held(made.clone()));
    made
}

fn far(bytes: i64, total: i64) -> String {
    if total <= 0 {
        return size(bytes);
    }
    let percent = (bytes.min(total) as f64 / total as f64 * 100.).floor();
    format!("{percent}% · {} of {}", size(bytes.min(total)), size(total))
}

fn way(link: &str) -> Option<&str> {
    let path = link.split_once("://").map_or(link, |(_, rest)| rest);
    path.find('/').map(|at| &path[at..])
}

fn fetch(yoru: &Client, source: &str, (part, to): (&Path, &Path), bytes: &AtomicU64, stop: &AtomicBool) -> Reply<u64> {
    let link = yoru.outside_link(source)?;
    let path = format!("{}?download=1", way(&link.url).unwrap_or_default());
    yoru.save_by(&path, part, to, |got| {
        bytes.store(got, Ordering::Relaxed);
        !stop.load(Ordering::Relaxed)
    })
}

impl Copying {
    pub fn now(&self) -> Option<(SharedString, String)> {
        let going = self.going.as_ref()?;
        Some((going.name.clone(), far(going.bytes.load(Ordering::Relaxed) as i64, going.total)))
    }

    pub fn stop(&mut self, cx: &mut Context<Self>) {
        if let Some(going) = self.going.take() {
            going.stop.store(true, Ordering::Relaxed);
            undo::say("Stopped saving the copy", cx);
        }
        cx.notify();
    }

    fn start(&mut self, source: String, total: i64, to: PathBuf, cx: &mut Context<Self>) {
        if self.going.is_some() {
            return;
        }
        let name = to.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
        let (bytes, stop) = (Arc::new(AtomicU64::new(0)), Arc::new(AtomicBool::new(false)));
        self.turn += 1;
        let turn = self.turn;
        let part = to.with_added_extension(format!("{turn}.part"));
        self.going = Some(Going {
            name: name.clone().into(),
            total,
            part: part.clone(),
            bytes: bytes.clone(),
            stop: stop.clone(),
        });
        let runs = Runs { name: name.clone(), total, bytes: bytes.clone(), stop: stop.clone() };
        *RUNS.lock().unwrap_or_else(PoisonError::into_inner) = Some(runs);
        let yoru = store::here(cx).read(cx).yoru().clone();
        let place = to.clone();
        let done = cx.background_spawn(async move {
            let got = fetch(&yoru, &source, (&part, &place), &bytes, &stop);
            stop.store(true, Ordering::Relaxed);
            got
        });
        cx.spawn(async move |copying, cx| {
            let got = done.await;
            copying
                .update(cx, |copying, cx| {
                    if copying.turn != turn || copying.going.take().is_none() {
                        return;
                    }
                    cx.notify();
                    match got {
                        Ok(_) if shell::save(&to) => {}
                        Ok(_) => {
                            undo::suggest(format!("Saved {name}"), "Show", move |cx| cx.reveal_path(&to), cx);
                        }
                        Err(fault) if fault.trouble == Trouble::Stopped => {}
                        Err(fault) => {
                            undo::warn(format!("The copy wasn't saved. {}", fault.words), None, cx);
                        }
                    }
                })
                .ok();
        })
        .detach();
        cx.spawn(async move |copying, cx| {
            loop {
                cx.background_executor().timer(EVERY).await;
                let going = copying.update(cx, |copying, cx| {
                    cx.notify();
                    copying.turn == turn && copying.going.is_some()
                });
                if !going.unwrap_or(false) {
                    return;
                }
            }
        })
        .detach();
        cx.notify();
    }
}

pub fn choose(source: String, name: &str, total: i64, window: &mut Window, cx: &mut App) {
    if crate::hidden() {
        undo::warn("No saving in a hidden run", None, cx);
        return;
    }
    let all = copying(cx);
    let took = move |to: PathBuf, _: &mut Window, cx: &mut App| {
        all.update(cx, |all, cx| all.start(source.clone(), total, to, cx));
    };
    crate::pages::settings::save_as(name, took, window, cx);
}

pub fn named(release: &str, title: &str, episode: i64) -> String {
    let known = ["mkv", "mp4", "webm", "avi", "m2ts", "ts", "mov", "ogm", "wmv"];
    let release = release.rsplit(['/', '\\']).next().unwrap_or_default();
    let film = Path::new(release).extension().and_then(|end| end.to_str());
    let name = match film {
        Some(end) if known.contains(&end.to_ascii_lowercase().as_str()) => release.to_string(),
        _ => format!("{title} - {episode:02}.mkv"),
    };
    name.chars()
        .map(|letter| if "<>:\"/\\|?*".contains(letter) || letter.is_control() { ' ' } else { letter })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_copy_keeps_the_name_of_the_file() {
        assert_eq!(named("[Group] Show - 03 (1080p).mkv", "Show", 3), "[Group] Show - 03 (1080p).mkv");
        assert_eq!(named("Season 1/Show 03.mp4", "Show", 3), "Show 03.mp4");
        assert_eq!(named("[Group] Show v1.5", "Re:Show?", 3), "Re Show  - 03.mkv");
        assert_eq!(named("", "Show", 12), "Show - 12.mkv");
    }

    #[test]
    fn the_link_is_asked_from_the_same_yoru() {
        assert_eq!(way("http://192.168.1.4:4321/x/abc/Show%2001.mkv"), Some("/x/abc/Show%2001.mkv"));
        assert_eq!(way("https://yoru.test"), None);
    }

    #[test]
    fn how_far_it_is() {
        assert!(far(50, 200).starts_with("25% · "));
        assert!(far(500, 200).starts_with("100% · "));
        assert!(!far(500, 0).contains('%'));
    }
}
