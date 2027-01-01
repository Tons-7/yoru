use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use gpui::prelude::*;
use gpui::{App, Entity, Global, SharedString};

const LARGEST: u64 = 1 << 18;
const MOST: usize = 200;
const LONGEST: usize = 1 << 14;

const BROKEN: &str = concat!(
    here!(This),
    "'s settings couldn't be read, so they start fresh. The old file is kept as this-pc.broken.json."
);

pub const SIZE: &str = "yoru.size";
pub const COVERS: &str = "yoru.covers";
pub const MOTION: &str = "yoru.motion";
pub const MENU: &str = "yoru.menu";
pub const REST: &str = "yoru.info_card";
pub const PLAYER_LEFT: &str = "yoru.player.as_left";
pub const LETTERS: &str = "yoru.letters";
pub const KEYS: &str = "yoru.keys";
pub const ALERTS: &str = "yoru.notify.desktop";
pub const SAVE_NEXT: &str = "yoru.saved.next";
pub const SAVE_TIDY: &str = "yoru.saved.tidy";
pub const SAVE_ON_WIFI: &str = "yoru.saved.wifi";
pub const SAVE_QUALITY: &str = "yoru.saved.quality";

#[derive(Default)]
pub struct Own {
    kept: BTreeMap<String, String>,
    faults: BTreeMap<String, SharedString>,
    unreached: BTreeSet<String>,
    told: BTreeMap<String, SharedString>,
    busy: BTreeSet<String>,
    file: Option<PathBuf>,
}

struct Held(Entity<Own>);

impl Global for Held {}

fn usual_file() -> Option<PathBuf> {
    if cfg!(target_os = "android") {
        return crate::state::folder("this-pc.json");
    }
    let named = |name: &str| std::env::var_os(name).filter(|value| !value.is_empty()).map(PathBuf::from);
    let folder = if cfg!(windows) {
        named("LOCALAPPDATA")?
    } else if cfg!(target_os = "macos") {
        named("HOME")?.join("Library").join("Application Support")
    } else {
        named("XDG_CONFIG_HOME").or_else(|| Some(named("HOME")?.join(".config")))?
    };
    Some(folder.join("yoru-desktop").join("this-pc.json"))
}

fn fits(key: &str, value: &str) -> bool {
    !key.is_empty() && key.len() <= 80 && value.len() <= LONGEST
}

fn has_room(kept: &BTreeMap<String, String>) -> bool {
    kept.len() <= MOST && serde_json::to_vec_pretty(kept).is_ok_and(|bytes| bytes.len() as u64 <= LARGEST)
}

fn read(file: &Path) -> BTreeMap<String, String> {
    let small = std::fs::metadata(file).is_ok_and(|about| about.len() <= LARGEST);
    let bytes = if small { std::fs::read(file).unwrap_or_default() } else { Vec::new() };
    let kept: BTreeMap<String, String> = serde_json::from_slice(&bytes).unwrap_or_default();
    kept.into_iter().filter(|(key, value)| fits(key, value)).take(MOST).collect()
}

fn set_aside(file: &Path) -> bool {
    let whole = std::fs::read(file).ok().filter(|bytes| !bytes.is_empty());
    let broken = whole.is_some_and(|bytes| serde_json::from_slice::<BTreeMap<String, String>>(&bytes).is_err());
    if broken && let Err(error) = std::fs::copy(file, file.with_extension("broken.json")) {
        eprintln!("the broken settings file couldn't be copied: {error}");
    }
    broken
}

fn write(file: &Path, kept: &BTreeMap<String, String>) -> std::io::Result<()> {
    if let Some(folder) = file.parent() {
        std::fs::create_dir_all(folder)?;
    }
    let part = file.with_extension("part");
    std::fs::write(&part, serde_json::to_vec_pretty(kept)?)?;
    std::fs::rename(&part, file)
}

pub fn install(cx: &mut App) -> Entity<Own> {
    if let Some(held) = cx.try_global::<Held>() {
        return held.0.clone();
    }
    let file = if cfg!(test) { None } else { usual_file() };
    let kept = file.as_deref().map(read).unwrap_or_default();
    let broken = file.as_deref().is_some_and(|file| kept.is_empty() && set_aside(file));
    let own = cx.new(|_| Own { kept, file, ..Own::default() });
    cx.set_global(Held(own.clone()));
    if broken {
        cx.defer(|cx| {
            crate::state::undo::warn(BROKEN, None, cx);
        });
    }
    own
}

pub fn get(key: &str, cx: &App) -> String {
    let held = cx.try_global::<Held>();
    held.and_then(|held| held.0.read(cx).kept.get(key).cloned()).unwrap_or_default()
}

pub fn alerts(cx: &App) -> bool {
    get(ALERTS, cx) != "0"
}

pub fn alerts_kept() -> bool {
    let kept = usual_file().map(|file| read(&file)).unwrap_or_default();
    kept.get(ALERTS).is_none_or(|value| value != "0")
}

pub fn set(key: &str, value: &str, cx: &mut App) -> Result<(), SharedString> {
    if !fits(key, value) {
        return Err("That is too long to keep.".into());
    }
    install(cx).update(cx, |own, cx| {
        let mut next = own.kept.clone();
        if value.is_empty() {
            next.remove(key);
        } else {
            next.insert(key.into(), value.into());
        }
        if next == own.kept {
            return Ok(());
        }
        if !has_room(&next) {
            return Err(concat!("There is no room for more settings on ", here!(), ".").into());
        }
        if own.file.as_deref().is_some_and(|file| write(file, &next).is_err()) {
            return Err(
                concat!(here!(This), "'s settings file couldn't be written. Check the drive's free space.").into()
            );
        }
        own.kept = next;
        cx.notify();
        Ok(())
    })
}

fn mark(cx: &mut App, change: impl FnOnce(&mut Own)) {
    install(cx).update(cx, |own, cx| {
        change(own);
        cx.notify();
    });
}

pub fn blame(id: &str, words: impl Into<SharedString>, cx: &mut App) {
    let words = words.into();
    mark(cx, |own| {
        own.busy.remove(id);
        own.told.remove(id);
        own.unreached.remove(id);
        own.faults.insert(id.into(), words);
    });
}

pub fn tell(id: &str, words: impl Into<SharedString>, cx: &mut App) {
    let words = words.into();
    mark(cx, |own| {
        own.busy.remove(id);
        own.faults.remove(id);
        own.told.insert(id.into(), words);
    });
}

pub fn begin(id: &str, cx: &mut App) {
    mark(cx, |own| {
        own.faults.remove(id);
        own.told.remove(id);
        own.busy.insert(id.into());
    });
}

pub fn done(id: &str, cx: &mut App) {
    mark(cx, |own| {
        own.busy.remove(id);
        own.faults.remove(id);
    });
}

pub fn busy(id: &str, cx: &App) -> bool {
    cx.try_global::<Held>().is_some_and(|held| held.0.read(cx).busy(id))
}

pub fn fault(id: &str, cx: &App) -> Option<SharedString> {
    cx.try_global::<Held>().and_then(|held| held.0.read(cx).fault(id))
}

pub fn told(id: &str, cx: &App) -> Option<SharedString> {
    cx.try_global::<Held>().and_then(|held| held.0.read(cx).told(id))
}

pub fn blame_reach(id: &str, words: impl Into<SharedString>, cx: &mut App) {
    blame(id, words, cx);
    mark(cx, |own| {
        own.unreached.insert(id.into());
    });
}

pub fn reached(cx: &mut App) {
    let any = cx.try_global::<Held>().is_some_and(|held| !held.0.read(cx).unreached.is_empty());
    if any {
        mark(cx, |own| {
            for id in std::mem::take(&mut own.unreached) {
                own.faults.remove(&id);
            }
        });
    }
}

pub fn forget_words(cx: &mut App) {
    mark(cx, |own| {
        own.faults.clear();
        own.told.clear();
    });
}

impl Own {
    pub fn kept(&self) -> &BTreeMap<String, String> {
        &self.kept
    }

    pub fn fault(&self, id: &str) -> Option<SharedString> {
        self.faults.get(id).cloned()
    }

    pub fn told(&self, id: &str) -> Option<SharedString> {
        self.told.get(id).cloned()
    }

    pub fn busy(&self, id: &str) -> bool {
        self.busy.contains(id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        let folder = std::env::temp_dir().join(format!("yoru-own-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        folder
    }

    #[test]
    fn what_is_written_comes_back() {
        let folder = folder("back");
        let file = folder.join("this-pc.json");
        let kept = BTreeMap::from([(SIZE.to_string(), "1.25".to_string())]);
        write(&file, &kept).unwrap();
        assert_eq!(read(&file), kept);
        assert!(!file.with_extension("part").exists());
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_broken_missing_or_huge_file_is_an_empty_one() {
        let folder = folder("broken");
        std::fs::create_dir_all(&folder).unwrap();
        let file = folder.join("this-pc.json");
        assert!(read(&file).is_empty());
        assert!(!set_aside(&file));
        std::fs::write(&file, "{\"a\": 3").unwrap();
        assert!(read(&file).is_empty() && set_aside(&file));
        assert_eq!(std::fs::read_to_string(file.with_extension("broken.json")).unwrap(), "{\"a\": 3");
        std::fs::write(&file, "{}").unwrap();
        assert!(!set_aside(&file));
        std::fs::write(&file, vec![b' '; LARGEST as usize + 1]).unwrap();
        assert!(read(&file).is_empty());
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn nothing_is_kept_that_could_not_be_read_again() {
        let of = |count: usize, value: &str| -> BTreeMap<String, String> {
            (0..count).map(|at| (format!("yoru.episodes.newest.{at}"), value.to_string())).collect()
        };
        assert!(has_room(&of(MOST, "1")));
        assert!(!has_room(&of(MOST + 1, "1")));
        assert!(!has_room(&of(20, &"1".repeat(LONGEST))));
    }

    #[test]
    fn too_long_values_are_left_out() {
        assert!(fits("yoru.size", "1"));
        assert!(!fits("yoru.size", &"1".repeat(LONGEST + 1)));
        assert!(!fits("", "1"));
    }
}
