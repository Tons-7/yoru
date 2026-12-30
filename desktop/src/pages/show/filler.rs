use gpui::{App, Global};

use crate::actions::when_filler_changes;
use crate::pages::episodes::{leave_out_filler, leaves_out_filler};

struct Follows;

impl Global for Follows {}

pub fn skips(show: i64, cx: &App) -> bool {
    leaves_out_filler(show, cx)
}

pub fn choose(show: i64, on: bool, cx: &mut App) {
    leave_out_filler(show, on, cx);
}

pub fn follow_settings(cx: &mut App) {
    if cx.has_global::<Follows>() {
        return;
    }
    cx.set_global(Follows);
    when_filler_changes(|show, cx| leave_out_filler(show, None, cx), cx);
}
