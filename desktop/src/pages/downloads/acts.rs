use std::collections::BTreeSet;
use std::sync::Arc;

use gpui::App;

use crate::rules::downloads::{Place, Tidy, line_id};
use crate::rules::storage::cleared_words;
use crate::server::downloads::{Queue, QueueState, Queued, Shift};
use crate::server::live::{Stale, Topic};
use crate::server::{Client, Reply};
use crate::state::fetching::{DownloadsNow, PrefsOf, Traffic};
use crate::state::store::{self, Change};
use crate::state::undo;

const LINE: &str = "downloads";

type Again = Box<dyn FnOnce(&mut App)>;

fn change<T: Send + 'static>(run: impl Fn(&Client) -> Reply<T> + Send + Sync + 'static) -> Change<T> {
    Change::new(run).in_line(LINE).makes_old(Stale::after_download_change())
}

fn queue(traffic: &mut Traffic, edit: impl FnOnce(&mut Queue)) {
    edit(Arc::make_mut(&mut traffic.queue));
}

pub fn tidy(cx: &App) -> Tidy {
    store::known(&PrefsOf(0), cx)
        .map(|prefs| Tidy::new(prefs.word("cache.autodelete"), prefs.word("cache.autodelete_downloads")))
        .unwrap_or_default()
}

pub fn pause_all(stop: bool, cx: &mut App) {
    change(move |yoru| yoru.pause_queue(stop))
        .show::<DownloadsNow>(move |_, traffic| queue(traffic, |queue| queue.paused = stop))
        .failing(if stop { "Couldn't pause downloads" } else { "Couldn't resume downloads" })
        .send(cx);
}

pub fn download_anyway(cx: &mut App) {
    change(Client::download_while_watching)
        .show::<DownloadsNow>(|_, traffic| queue(traffic, |queue| queue.watching = false))
        .failing("Couldn't start downloading")
        .send(cx);
}

pub fn use_mobile_data(cx: &mut App) {
    const KEY: &str = "downloads.on_mobile_data";
    change(|yoru| yoru.set_pref(0, KEY, "continue"))
        .show::<DownloadsNow>(|_, traffic| queue(traffic, |queue| queue.mobile = false))
        .show::<PrefsOf>(|_, prefs| crate::pages::settings::put(prefs, KEY, "continue"))
        .failing("Couldn't start downloading")
        .send(cx);
}

fn reorder(items: &mut [Queued], order: &[String]) {
    let rank = |wish: &Queued| order.iter().position(|id| *id == line_id(wish));
    let mut spots: Vec<(usize, usize)> =
        items.iter().enumerate().filter_map(|(at, wish)| Some((rank(wish)?, at))).collect();
    let mut places: Vec<usize> = spots.iter().map(|(_, at)| *at).collect();
    spots.sort_unstable();
    places.sort_unstable();
    let moved: Vec<Queued> = spots.iter().map(|(_, at)| items[*at].clone()).collect();
    for (at, wish) in places.into_iter().zip(moved) {
        items[at] = wish;
    }
}

pub fn arrange(from: &Place, shift: Shift, near: Option<Place>, order: Vec<String>, cx: &mut App) {
    let from = from.clone();
    change(move |yoru| {
        let near = near.as_ref().map(|near| (near.anime_id, near.ep_key.as_str()));
        yoru.arrange_queued(from.anime_id, &from.ep_key, shift, near)
    })
    .show::<DownloadsNow>(move |_, traffic| queue(traffic, |queue| reorder(&mut queue.items, &order)))
    .failing("Couldn't change the order")
    .send(cx);
}

fn retried(traffic: &mut Traffic, spots: &BTreeSet<(i64, i64)>) {
    queue(traffic, |queue| {
        let own =
            |wish: &&mut Queued| wish.state == QueueState::Failed && spots.contains(&(wish.anime_id, wish.episode));
        queue.items.iter_mut().filter(own).for_each(|wish| (wish.state, wish.error) = (QueueState::Pending, None));
    });
}

pub fn try_all(shows: Vec<(i64, Vec<i64>)>, cx: &mut App) {
    let spots = shows.iter().flat_map(|(id, all)| all.iter().map(|episode| (*id, *episode))).collect();
    change(move |yoru| shows.iter().try_for_each(|(id, all)| yoru.download_episodes(*id, 0, all).map(|_| ())))
        .show::<DownloadsNow>(move |_, traffic| retried(traffic, &spots))
        .failing("Couldn't try again")
        .send(cx);
}

pub fn clear_all(cx: &mut App) {
    change(|yoru| yoru.clear_downloads(false))
        .makes_old(Stale::of(&[Topic::Cache]))
        .failing("Couldn't clear downloads")
        .then(|cleared, cx| match cleared_words(cleared) {
            Ok(words) => {
                undo::say(words, cx);
            }
            Err(words) => {
                let again: Again = Box::new(clear_all);
                undo::warn(words, Some(again), cx);
            }
        })
        .otherwise(|fault, cx| {
            let again: Again = Box::new(clear_all);
            undo::warn(fault.words.clone(), Some(again), cx);
        })
        .send(cx);
}

pub fn set_pref(key: &'static str, value: String, cx: &mut App) {
    let shown = value.clone();
    Change::new(move |yoru: &Client| yoru.set_pref(0, key, &value))
        .in_line("prefs")
        .show::<PrefsOf>(move |_, prefs| {
            if !prefs.overridden(key) {
                prefs.effective.insert(key.into(), shown.clone());
            }
        })
        .makes_old(Stale::after_pref(key, 0).and(Stale::of(&[Topic::Cache])))
        .failing("Couldn't change this setting")
        .send(cx);
}

#[cfg(test)]
mod tests {
    use super::*;
    fn wish(id: i64) -> Queued {
        Queued { anime_id: id, ep_key: "1".into(), ..Queued::default() }
    }

    #[test]
    fn the_new_order_leaves_everything_else_in_place() {
        let mut items = vec![wish(9), wish(1), wish(2), wish(8), wish(3)];
        let order: Vec<String> = [3, 1, 2].map(|id| format!("q-{id}-1")).to_vec();
        reorder(&mut items, &order);
        assert_eq!(items.iter().map(|wish| wish.anime_id).collect::<Vec<_>>(), [9, 3, 1, 8, 2]);
    }

    #[test]
    fn a_failed_one_goes_back_in_line_at_once() {
        let failed = Queued { state: QueueState::Failed, error: Some("x".into()), episode: 1, ..wish(1) };
        let queue = Arc::new(Queue { items: vec![failed, wish(2)], ..Queue::default() });
        let mut traffic = Traffic { queue, ..Traffic::default() };
        retried(&mut traffic, &BTreeSet::from([(1, 1)]));
        assert_eq!(traffic.queue.items[0].state, QueueState::Pending);
        assert_eq!(traffic.queue.items[0].error, None);
    }
}
