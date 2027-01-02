#![allow(dead_code)]

mod about;
mod account;
mod act;
mod bits;
pub mod carried;
pub mod carry;
mod colour;
mod devices;
mod draw;
mod face;
mod facts;
mod folders;
mod follow;
mod lists;
mod live;
pub mod own;
mod page;
pub mod pc;
mod preview;
mod qr;
mod side;
mod sites;
mod table;

use gpui::{App, Entity, Window};

#[allow(unused_imports)]
pub use self::{
    account::{sign_in_answered, sign_in_trouble},
    act::{put, window_mode},
    bits::{chosen, save_as, saved},
    facts::{Entry, Ground, Shown},
    live::{fit, follow as start, follow_comfort, grow, here, keep_readable, size, test_alert_with},
    page::Settings,
};
use crate::state::places::Tab;

pub mod shared {
    pub use super::about::part;
    pub use super::act::{commit, set};
    pub use super::bits::bar;
    pub use super::draw::{How, panel, piece, row};
    pub use super::follow::Follow;
}

const FOR_SEARCH: [Tab; 2] = [Tab::Accounts, Tab::Computer];

pub fn ground(cx: &mut App) -> Entity<Ground> {
    Ground::new(&FOR_SEARCH, cx)
}

pub fn find(ground: &Entity<Ground>, typed: &str, cx: &App) -> Vec<Entry> {
    ground.read(cx).find(typed, cx).into_iter().flat_map(|shown| shown.rows).collect()
}

pub fn list(ground: &Entity<Ground>, cx: &App) -> Vec<Entry> {
    ground.read(cx).groups(cx).iter().flat_map(|shown| shown.rows.iter().cloned()).collect()
}

pub fn read(ground: &Entity<Ground>, id: &str, cx: &App) -> Option<Entry> {
    ground.read(cx).entry(id, cx)
}

pub fn set(ground: &Entity<Ground>, id: &'static str, value: &str, window: &mut Window, cx: &mut App) {
    act::set(id, value, ground, window, cx);
}

pub fn reset(ground: &Entity<Ground>, id: &'static str, window: &mut Window, cx: &mut App) {
    act::reset(id, ground, window, cx);
}
