use gpui::{App, Entity};

use super::desk::Desk;
use super::keymap;
use crate::rules::keys::Action;
use crate::rules::skipping::{FORGOTTEN, Mark, SAVING, mark_failed, start_first};
use crate::server::live::{Stale, Topic};
use crate::state::fetching::SkipTimes;
use crate::state::store::Change;
use crate::state::undo;

const NOT_OPEN: &str = "Marks work once the episode is open";

pub fn start(desk: &Entity<Desk>, cx: &mut App) -> Option<String> {
    start_as(desk, None, cx)
}

pub fn start_as(desk: &Entity<Desk>, ending: Option<bool>, cx: &mut App) -> Option<String> {
    let end_key = keymap(cx).hint(Action::MarkEnd);
    desk.update(cx, |desk, cx| {
        let at = desk.moment;
        let mark = Mark::here(at.position, at.length).filter(|_| at.length > 0.);
        let Some(mark) = mark else { return Some(NOT_OPEN.into()) };
        let mark = Mark { ending: ending.unwrap_or(mark.ending), ..mark };
        desk.mark = Some(mark);
        cx.notify();
        Some(mark.started(&end_key))
    })
}

pub fn cancel(desk: &Entity<Desk>, cx: &mut App) {
    desk.update(cx, |desk, cx| {
        desk.mark = None;
        cx.notify();
    });
}

fn stale(show: i64) -> Stale {
    Stale::show(show, &[Topic::Skips])
}

pub fn end(desk: &Entity<Desk>, cx: &mut App) -> Option<String> {
    let start_key = keymap(cx).hint(Action::MarkStart);
    let (mark, at, playing) = {
        let desk = desk.read(cx);
        (desk.mark, desk.moment, desk.playing.clone())
    };
    let Some(mark) = mark else { return Some(start_first(&start_key)) };
    let (show, episode, span) = (playing.show, playing.episode, (mark.at, at.position));
    let back = desk.downgrade();
    cancel(desk, cx);
    Change::new(move |yoru| yoru.mark_skip(show, episode, mark.kind(), span, at.length))
        .in_line("skips")
        .makes_old(stale(show))
        .then(move |saved, cx| {
            undo::say(mark.saved(saved), cx);
        })
        .otherwise(move |fault, cx| {
            back.update(cx, |desk, cx| {
                desk.mark = Some(mark);
                cx.notify();
            })
            .ok();
            undo::warn(mark_failed(&fault.words), None, cx);
        })
        .send(cx);
    Some(SAVING.into())
}

pub fn forget(desk: &Entity<Desk>, cx: &mut App) {
    let playing = desk.read(cx).playing.clone();
    let (show, episode) = (playing.show, playing.episode);
    cancel(desk, cx);
    Change::new(move |yoru| yoru.forget_skips(show, episode))
        .show::<SkipTimes>(move |ask, skips| {
            if (ask.0, ask.1) == (show, episode) {
                skips.ranges.retain(|range| range.source != "marked");
            }
        })
        .in_line("skips")
        .makes_old(stale(show))
        .failing("Couldn't forget the marks")
        .then(|_, cx| {
            undo::say(FORGOTTEN, cx);
        })
        .send(cx);
}
