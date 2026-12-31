#![allow(dead_code)]

use std::path::PathBuf;
use std::sync::OnceLock;

pub mod fetching;
pub mod links;
pub mod pc;
pub mod places;
pub mod restart;
pub mod saved;
pub mod store;
pub mod tabs;
pub mod undo;

static HOME: OnceLock<PathBuf> = OnceLock::new();

pub fn live_in(home: PathBuf) {
    HOME.set(home).ok();
}

pub fn folder(name: &str) -> Option<PathBuf> {
    if let Some(home) = HOME.get() {
        return Some(home.join("yoru-desktop").join(name));
    }
    let named = |name: &str| std::env::var_os(name).filter(|value| !value.is_empty()).map(PathBuf::from);
    let home = if cfg!(windows) {
        named("LOCALAPPDATA")?
    } else if cfg!(target_os = "macos") {
        named("HOME")?.join("Library").join("Application Support")
    } else {
        named("XDG_DATA_HOME").or_else(|| Some(named("HOME")?.join(".local").join("share")))?
    };
    Some(home.join("yoru-desktop").join(name))
}
