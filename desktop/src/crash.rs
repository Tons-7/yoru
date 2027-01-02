use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use gpui::{App, AppContext as _};
use serde::{Deserialize, Serialize};

use crate::server::now_millis;
use crate::state::tabs::{Keep, keep};
use crate::state::{store, undo};
use crate::system::single;

const SOON: i64 = 60_000;
const COMES_BACK: u32 = 2;
const LONGEST: usize = 2000;
const WORDS: &str = "Yoru closed by itself and started again.";

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Crash {
    message: String,
    place: String,
    at: i64,
    times: u32,
    untold: bool,
}

fn file(folder: &Path) -> PathBuf {
    folder.join("crash.json")
}

fn read(folder: &Path) -> Crash {
    let text = std::fs::read(file(folder)).unwrap_or_default();
    serde_json::from_slice(&text).unwrap_or_default()
}

fn write(folder: &Path, crash: &Crash) -> std::io::Result<()> {
    std::fs::create_dir_all(folder)?;
    keep(&file(folder), &serde_json::to_string(crash)?)
}

impl Crash {
    fn after(before: &Self, message: &str, place: String, at: i64) -> Self {
        let soon = (0..=SOON).contains(&(at - before.at));
        let times = if soon { before.times.saturating_add(1) } else { 1 };
        Self { message: message.chars().take(LONGEST).collect(), place, at, times, untold: true }
    }

    pub fn tabs_back(&self) -> Keep {
        if self.times < COMES_BACK { Keep::All } else { Keep::Pinned }
    }

    pub fn tell(self, cx: &mut App) {
        undo::warn(WORDS, None, cx);
        let yoru = store::here(cx).read(cx).yoru().clone();
        cx.background_spawn(async move {
            if let Err(fault) = yoru.report_crash(&self.message, "", &self.place) {
                eprintln!("crash not reported: {fault}");
            }
        })
        .detach();
    }
}

pub fn last(folder: &Path) -> Option<Crash> {
    let crash = Some(read(folder)).filter(|crash| crash.untold)?;
    if let Err(error) = write(folder, &Crash { untold: false, ..crash.clone() }) {
        eprintln!("crash note: {error}");
    }
    Some(crash)
}

pub fn watch(folder: PathBuf) {
    static ONCE: AtomicBool = AtomicBool::new(false);
    let main = std::thread::current().id();
    let usual = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        usual(info);
        if std::thread::current().id() != main || ONCE.swap(true, Ordering::AcqRel) {
            return;
        }
        let place = info.location().map(ToString::to_string).unwrap_or_default();
        let message = info.payload_as_str().unwrap_or("unknown");
        let crash = Crash::after(&read(&folder), message, place, now_millis());
        let kept = write(&folder, &crash).is_ok();
        if kept && crash.times <= COMES_BACK {
            single::leaving();
            let _ = std::env::current_exe().and_then(|app| std::process::Command::new(app).spawn());
        }
        std::process::abort();
    }));
}

#[cfg(target_os = "android")]
pub fn comes_back(folder: &Path, message: &str) -> bool {
    let crash = Crash::after(&read(folder), message, String::new(), now_millis());
    write(folder, &crash).is_ok() && crash.times <= COMES_BACK
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_that_keeps_breaking_is_left_behind() {
        let first = Crash::after(&Crash::default(), "a", String::new(), 5_000_000);
        assert_eq!((first.times, first.tabs_back()), (1, Keep::All));
        let second = Crash::after(&first, "a", String::new(), 5_030_000);
        assert_eq!((second.times, second.tabs_back()), (2, Keep::Pinned));
        assert!(Crash::after(&second, "a", String::new(), 5_040_000).times > COMES_BACK);
        assert_eq!(Crash::after(&second, "a", String::new(), 9_000_000).times, 1);
    }

    #[test]
    fn a_crash_is_told_once() {
        let folder = std::env::temp_dir().join(format!("yoru-crash-{}", std::process::id()));
        assert_eq!(last(&folder), None);
        let crash = Crash::after(&Crash::default(), &"é".repeat(LONGEST * 2), "src/a.rs:1".into(), 1);
        write(&folder, &crash).unwrap();
        assert_eq!(crash.message.chars().count(), LONGEST);
        assert_eq!(last(&folder), Some(crash));
        assert_eq!(last(&folder), None);
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
