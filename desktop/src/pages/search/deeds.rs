use std::sync::Arc;

use gpui::{App, Window};

use crate::frame::{FullScreen, ReopenTab};
use crate::here::alone;
use crate::nav;
use crate::parts::on_phone;
use crate::player;
use crate::rules::finding::{begins, says};
use crate::rules::keys::FULL_WINDOW;
use crate::state::fetching::{DownloadsNow, LocalFolders};
use crate::state::places::Place;
use crate::state::store::{self, Change};
use crate::state::undo;

#[derive(Clone, Copy)]
pub struct Deed {
    pub id: &'static str,
    pub words: &'static str,
    pub icon: &'static str,
    pub keys: &'static str,
    pub goes: bool,
    more: &'static str,
    fits: fn(&App) -> bool,
    pub run: fn(&mut Window, &mut App),
}

impl PartialEq for Deed {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

fn paused(cx: &App) -> Option<bool> {
    Some(store::known(&DownloadsNow, cx)?.queue.paused)
}

fn pause(stop: bool, cx: &mut App) {
    let failed = if stop { "Couldn't pause downloads" } else { "Couldn't resume downloads" };
    Change::new(move |yoru| yoru.pause_queue(stop))
        .in_line("downloads")
        .show::<DownloadsNow>(move |_, traffic| Arc::make_mut(&mut traffic.queue).paused = stop)
        .failing(failed)
        .then(move |_, cx| {
            undo::say(if stop { "Downloads paused" } else { "Downloads go on" }, cx);
        })
        .send(cx);
}

fn scan(cx: &mut App) {
    Change::new(|yoru| yoru.scan_local())
        .failing("Couldn't look through your folders")
        .then(|_, cx| {
            undo::say("Looking for new files…", cx);
        })
        .send(cx);
}

fn has_folders(cx: &App) -> bool {
    !alone() && store::known(&LocalFolders, cx).is_none_or(|local| !local.roots.is_empty())
}

macro_rules! page {
    ($id:literal, $words:expr, $icon:literal, $keys:literal, $more:literal, $place:expr) => {
        Deed {
            id: $id,
            words: $words,
            icon: $icon,
            keys: $keys,
            goes: true,
            more: $more,
            fits: |_| true,
            run: |window, cx| {
                nav::open($place, window, cx);
            },
        }
    };
}

const DEEDS: [Deed; 17] = [
    Deed {
        id: "sleep",
        words: "Sleep timer",
        icon: "timer",
        keys: "",
        goes: false,
        more: "stop playing night end of episode",
        fits: player::plays,
        run: player::choose_sleep,
    },
    Deed {
        id: "together",
        words: "Watch together",
        icon: "users",
        keys: "",
        goes: false,
        more: "room friends party invite",
        fits: player::plays,
        run: |_, cx| player::watch_together(cx),
    },
    Deed {
        id: "pause",
        words: "Pause all downloads",
        icon: "pause",
        keys: "",
        goes: false,
        more: "stop hold",
        fits: |cx| paused(cx) == Some(false),
        run: |_, cx| pause(true, cx),
    },
    Deed {
        id: "resume",
        words: "Resume all downloads",
        icon: "play",
        keys: "",
        goes: false,
        more: "start continue unpause pause",
        fits: |cx| paused(cx) == Some(true),
        run: |_, cx| pause(false, cx),
    },
    page!("home", "Go to Home", "house", "Ctrl 1", "start", Place::Home),
    page!("library", "Go to Library", "library", "Ctrl 2", "my list", Place::Library(Default::default())),
    page!("browse", "Go to Browse", "compass", "Ctrl 3", "discover find", Place::Browse(Default::default())),
    page!(
        "schedule",
        "Go to Schedule",
        "calendar-days",
        "Ctrl 4",
        "calendar airing week",
        Place::Schedule(Default::default())
    ),
    page!("downloads", "Go to Downloads", "download", "Ctrl 5", "queue", Place::Downloads(Default::default())),
    page!(
        "settings",
        "Go to Settings",
        "settings",
        "Ctrl ,",
        "options preferences",
        Place::Settings(Default::default())
    ),
    page!("history", "Go to History", "clock", "", "watched seen", Place::History(Default::default())),
    page!("statistics", "Go to Statistics", "chart-column", "", "stats time numbers", Place::Statistics),
    Deed {
        fits: |_| !alone(),
        ..page!(
            "local",
            if cfg!(target_os = "android") { "Go to Files on the PC" } else { concat!("Go to Files on ", here!()) },
            "folder",
            "",
            "local folders own",
            Place::Local(Default::default())
        )
    },
    page!("notices", "Go to Notifications", "bell", "", "alerts news", Place::Notifications),
    Deed {
        id: "scan",
        words: if cfg!(target_os = "android") {
            "Look for new files on the PC"
        } else {
            concat!("Look for new files on ", here!())
        },
        icon: "folder-open",
        keys: "",
        goes: false,
        more: "scan local folders refresh",
        fits: has_folders,
        run: |_, cx| scan(cx),
    },
    Deed {
        id: "full",
        words: "Full screen",
        icon: "maximize",
        keys: FULL_WINDOW,
        goes: false,
        more: "fullscreen window",
        fits: |_| !on_phone(),
        run: |window, cx| window.dispatch_action(Box::new(FullScreen), cx),
    },
    Deed {
        id: "reopen",
        words: "Reopen the closed tab",
        icon: "rotate-ccw",
        keys: "Ctrl Shift T",
        goes: false,
        more: "undo last",
        fits: |_| !on_phone(),
        run: |window, cx| window.dispatch_action(Box::new(ReopenTab), cx),
    },
];

pub fn find(typed: &str, cx: &App) -> Vec<Deed> {
    let fits = |deed: &&Deed| says(typed, &format!("{} {}", deed.words, deed.more)) && (deed.fits)(cx);
    let mut found: Vec<Deed> = DEEDS.iter().filter(fits).copied().collect();
    found.sort_by_key(|deed| (!begins(typed, deed.words), !says(typed, deed.words)));
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_deed_has_its_own_name_and_sign() {
        for (at, deed) in DEEDS.iter().enumerate() {
            assert!(DEEDS[..at].iter().all(|other| other.id != deed.id && other.words != deed.words), "{}", deed.id);
            assert!(crate::assets::has_icon(deed.icon), "{}", deed.icon);
        }
    }
}
