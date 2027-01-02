use std::sync::Arc;

use gpui::App;

use super::send::queued_change;
use super::things::{Download, Loaded};
use crate::rules::downloads::{
    Act, Item, PutBack, Row, Run, Tidy, dismissed_words, kept_words, left_queue_words, not_removed_words, offer_key,
    put_back, removing, set_kept,
};
use crate::rules::library::count_of;
use crate::server::downloads::{Better, Queue, QueueState, Queued, Shift, TakeRelease};
use crate::server::library::Pick;
use crate::server::live::{Stale, Topic};
use crate::server::schedule::Held;
use crate::server::{Client, Fault, Reply, Trouble};
use crate::state::fetching::{BetterCopies, DownloadsNow, HeldReleases, PrefsOf, Traffic};
use crate::state::store::{self, Change};
use crate::state::undo;

const LINE: &str = "downloads";

fn change<T: Send + 'static>(run: impl Fn(&Client) -> Reply<T> + Send + Sync + 'static) -> Change<T> {
    Change::new(run).in_line(LINE).makes_old(Stale::after_download_change())
}

fn queue(traffic: &mut Traffic, edit: impl FnOnce(&mut Queue)) {
    edit(Arc::make_mut(&mut traffic.queue));
}

fn same(one: &Queued, other: &Queued) -> bool {
    one.anime_id == other.anime_id && one.ep_key == other.ep_key
}

pub fn kept_too(cx: &App) -> bool {
    store::known(&PrefsOf(0), cx).is_some_and(|prefs| {
        Tidy::new(prefs.word("cache.autodelete"), prefs.word("cache.autodelete_downloads")).kept_too
    })
}

fn gone(traffic: &mut Traffic, rows: &[Row]) {
    let items = &mut Arc::make_mut(&mut traffic.downloads).items;
    for row in rows {
        match row.file {
            None => items.retain(|item| item.info_hash != row.info_hash),
            Some(file) => {
                for item in items.iter_mut().filter(|item| item.info_hash == row.info_hash) {
                    item.parts.retain(|part| part.file_index != file);
                    item.bytes_on_disk = (item.bytes_on_disk - row.bytes_on_disk).max(0);
                }
                items.retain(|item| item.info_hash != row.info_hash || !item.parts.is_empty());
            }
        }
    }
}

fn remove_each(yoru: &Client, rows: &[Row]) -> Reply<()> {
    let mut left = Vec::new();
    let mut why = String::new();
    for row in rows {
        match yoru.remove_download(row.piece()) {
            Err(fault) if fault.trouble != Trouble::Missing => {
                if left.is_empty() {
                    why = fault.words;
                }
                left.push(row.clone());
            }
            _ => {}
        }
    }
    if left.is_empty() { Ok(()) } else { Err(Fault::words(Trouble::Failed, &not_removed_words(&left, &why))) }
}

pub fn remove(rows: &[Row], cx: &mut App) {
    let told = match removing(rows) {
        Ok(told) => told,
        Err(words) => {
            if !words.is_empty() {
                undo::warn(words, None, cx);
            }
            return;
        }
    };
    let (going, hidden) = (told.rows.clone(), told.rows);
    let key = told.keys.first().cloned().unwrap_or_default();
    let removal =
        change(move |yoru| remove_each(yoru, &going)).show::<DownloadsNow>(move |_, traffic| gone(traffic, &hidden));
    undo::later(removal, told.message, &key, cx);
}

fn keep_change(rows: Vec<Row>, keep: bool) -> Change<()> {
    let shown = rows.clone();
    change(move |yoru| rows.iter().try_for_each(|row| yoru.keep_download(row.piece(), keep).map(|_| ())))
        .show::<DownloadsNow>(move |_, traffic| {
            let items = &mut Arc::make_mut(&mut traffic.downloads).items;
            shown.iter().for_each(|row| set_kept(items, &row.info_hash, keep, row.file));
        })
        .failing("Couldn't change what is kept")
}

pub fn keep(rows: &[Row], keep_them: bool, cx: &mut App) {
    let rows: Vec<Row> = rows.iter().filter(|row| row.kept != keep_them).cloned().collect();
    if rows.is_empty() {
        return;
    }
    let words = kept_words(&rows, kept_too(cx));
    let (undone, again) = (rows.clone(), rows.clone());
    keep_change(rows, keep_them)
        .then(move |(), cx| {
            let rows = undone.clone();
            undo::offer(words.clone(), "keep", move |cx| keep_change(rows, !keep_them).send(cx), cx);
        })
        .otherwise(move |fault, cx| {
            let rows = again.clone();
            let words = format!("Couldn't change what is kept: {}", fault.words);
            undo::warn(words, Some(Box::new(move |cx| keep(&rows, keep_them, cx))), cx);
        })
        .send(cx);
}

pub fn to_hold(rows: &[Row], stop: bool) -> Vec<Row> {
    rows.iter().filter(|row| !row.finished() && row.paused != stop).cloned().collect()
}

pub fn pause(rows: Vec<Row>, stop: bool, cx: &mut App) {
    if rows.is_empty() {
        return;
    }
    let shown = rows.clone();
    change(move |yoru| {
        rows.iter().try_for_each(|row| {
            let told = if stop { yoru.pause_download(row.piece()) } else { yoru.resume_download(row.piece()) };
            told.map(|_| ())
        })
    })
    .show::<DownloadsNow>(move |_, traffic| {
        for item in &mut Arc::make_mut(&mut traffic.downloads).items {
            for row in shown.iter().filter(|row| row.info_hash == item.info_hash) {
                match row.file {
                    None => item.paused = stop,
                    Some(file) => {
                        item.parts.iter_mut().filter(|part| part.file_index == file).for_each(|p| p.paused = stop);
                    }
                }
            }
        }
        let state = if stop { QueueState::Paused } else { QueueState::Pending };
        queue(traffic, |queue| {
            let own = |wish: &Queued| {
                shown.iter().any(|row| row.anime_id == wish.anime_id && row.episodes.contains(&wish.ep_key))
            };
            let held = |wish: &Queued| matches!(wish.state, QueueState::Pending | QueueState::Paused);
            queue.items.iter_mut().filter(|wish| own(wish) && held(wish)).for_each(|wish| wish.state = state);
        });
    })
    .failing(if stop { "Couldn't pause it" } else { "Couldn't resume it" })
    .send(cx);
}

pub fn hold_wish(wish: &Queued, stop: bool, cx: &mut App) {
    let shown = wish.clone();
    let shift = if stop { Shift::Pause } else { Shift::Resume };
    queued_change(wish.anime_id, wish.ep_key.clone(), shift)
        .show::<DownloadsNow>(move |_, traffic| {
            queue(traffic, |queue| {
                for own in queue.items.iter_mut().filter(|own| same(own, &shown)) {
                    own.state = if stop { QueueState::Paused } else { QueueState::Pending };
                }
            });
        })
        .failing(if stop { "Couldn't pause it" } else { "Couldn't resume it" })
        .send(cx);
}

pub fn shifted(items: &mut Vec<Queued>, wish: &Queued, shift: Shift) {
    let Some(at) = items.iter().position(|own| same(own, wish)) else { return };
    let to = match shift {
        Shift::Up => at.saturating_sub(1),
        Shift::Down => (at + 1).min(items.len() - 1),
        Shift::Top => 0,
        Shift::Bottom => items.len() - 1,
        _ => at,
    };
    let own = items.remove(at);
    items.insert(to, own);
}

pub fn shift(wish: &Queued, shift: Shift, cx: &mut App) {
    let shown = wish.clone();
    queued_change(wish.anime_id, wish.ep_key.clone(), shift)
        .show::<DownloadsNow>(move |_, traffic| queue(traffic, |queue| shifted(&mut queue.items, &shown, shift)))
        .send(cx);
}

pub fn now(wish: &Queued, cx: &mut App) {
    let (id, key) = (wish.anime_id, wish.ep_key.clone());
    change(move |yoru| yoru.queue_now(id, &key)).failing("Couldn't download it now").send(cx);
}

pub fn again(yoru: &Client, wish: &Queued, steps: &[PutBack]) -> Reply<()> {
    let (id, key) = (wish.anime_id, wish.ep_key.as_str());
    for step in steps {
        match step {
            PutBack::Take { info_hash, release, in_line } => {
                let pick = Pick { anime_id: id, episode: wish.episode };
                let take = TakeRelease::of(pick, info_hash, release);
                yoru.download_release(&TakeRelease { in_line: *in_line, season: wish.season, ..take })?;
            }
            PutBack::Download => yoru.download(id, wish.episode, wish.season)?,
            PutBack::Before(next) => {
                yoru.arrange_queued(id, key, Shift::Before, Some((next.anime_id, &next.ep_key)))?;
            }
            PutBack::Pause => {
                yoru.arrange_queued(id, key, Shift::Pause, None)?;
            }
        }
    }
    Ok(())
}

pub fn leave_queue(wish: &Queued, got: Option<&Row>, cx: &mut App) {
    let line: Vec<Item> = store::known(&DownloadsNow, cx)
        .map(|now| now.queue.items.iter().map(|own| Item::Wish(own.clone(), None)).collect())
        .unwrap_or_default();
    let steps = put_back(wish, &line);
    let (id, episode) = (wish.anime_id, wish.episode);
    let started: Vec<Row> = got.cloned().into_iter().collect();
    let (going, hidden, undoable) = (started.clone(), started.clone(), started.is_empty());
    let (shown, words, back) = (wish.clone(), left_queue_words(wish), wish.clone());
    change(move |yoru| {
        yoru.cancel_queued(id, &[episode])?;
        remove_each(yoru, &going)
    })
    .show::<DownloadsNow>(move |_, traffic| {
        gone(traffic, &hidden);
        queue(traffic, |queue| queue.items.retain(|own| !same(own, &shown)));
    })
    .failing("Couldn't take it out of the queue")
    .then(move |(), cx| {
        if !undoable {
            undo::say(words.clone(), cx);
            return;
        }
        let (wish, steps) = (back.clone(), steps.clone());
        let back = move |cx: &mut App| {
            change(move |yoru| again(yoru, &wish, &steps)).failing("Couldn't put it back").send(cx);
        };
        undo::offer(words.clone(), &format!("line:{id}-{episode}"), back, cx);
    })
    .send(cx);
}

pub fn leave_run(run: &Run, cx: &mut App) {
    let entries = run.removable();
    let wishes: Vec<Queued> = entries.iter().filter_map(|entry| entry.item.wish()).cloned().collect();
    let rows: Vec<Row> = entries.iter().filter_map(|entry| entry.item.row()).cloned().collect();
    let (id, numbers) = (run.anime_id, wishes.iter().map(|wish| wish.episode).collect::<Vec<_>>());
    let words = format!("Removed {} of {} from the queue", count_of(entries.len() as i64, "episode"), run.title);
    let (shown, going) = (wishes, rows.clone());
    change(move |yoru| {
        if !numbers.is_empty() {
            yoru.cancel_queued(id, &numbers)?;
        }
        remove_each(yoru, &rows)
    })
    .show::<DownloadsNow>(move |_, traffic| {
        gone(traffic, &going);
        queue(traffic, |queue| queue.items.retain(|own| !shown.iter().any(|wish| same(own, wish))));
    })
    .failing("Couldn't take them out of the queue")
    .then(move |(), cx| {
        undo::say(words.clone(), cx);
    })
    .send(cx);
}

pub fn try_again(wish: &Queued, cx: &mut App) {
    let (id, episode, season, shown) = (wish.anime_id, wish.episode, wish.season, wish.clone());
    change(move |yoru| yoru.download(id, episode, season))
        .show::<DownloadsNow>(move |_, traffic| {
            queue(traffic, |queue| {
                let own = queue.items.iter_mut().filter(|own| same(own, &shown));
                own.for_each(|own| (own.state, own.error) = (QueueState::Pending, None));
            });
        })
        .failing("Couldn't try again")
        .send(cx);
}

pub fn try_many(id: i64, episodes: Vec<i64>, cx: &mut App) {
    if episodes.is_empty() {
        return;
    }
    let shown = episodes.clone();
    change(move |yoru| yoru.download_episodes(id, 0, &episodes).map(|_| ()))
        .show::<DownloadsNow>(move |_, traffic| {
            queue(traffic, |queue| {
                let failed = |own: &&mut Queued| {
                    own.anime_id == id && own.state == QueueState::Failed && shown.contains(&own.episode)
                };
                let own = queue.items.iter_mut().filter(failed);
                own.for_each(|own| (own.state, own.error) = (QueueState::Pending, None));
            });
        })
        .failing("Couldn't try again")
        .send(cx);
}

pub fn take_best(hold: &Held, cx: &mut App) {
    let (id, episode) = (hold.anime_id, hold.episode);
    change(move |yoru| yoru.take_held_release(id, episode))
        .show::<HeldReleases>(move |_, all| all.retain(|own| own.anime_id != id || own.episode != episode))
        .makes_old(Stale::of(&[Topic::HeldReleases]))
        .failing("Couldn't download it now")
        .send(cx);
}

pub fn replace(offer: &Better, cx: &mut App) {
    let (copy, hash) = (offer.clone(), offer.info_hash.clone());
    change(move |yoru| yoru.take_better_copy(&copy))
        .show::<BetterCopies>(move |_, all| all.retain(|own| own.info_hash != hash))
        .makes_old(Stale::of(&[Topic::BetterCopies]))
        .failing("Couldn't replace it")
        .then(|queued, cx| {
            undo::say(format!("Queued {}", count_of(*queued, "episode")), cx);
        })
        .send(cx);
}

pub fn dont_offer(offer: &Better, cx: &mut App) {
    let (copy, hash) = (offer.clone(), offer.info_hash.clone());
    let (words, failed) = dismissed_words(offer);
    let turned = change(move |yoru| yoru.dismiss_better_copy(&copy))
        .show::<BetterCopies>(move |_, all| all.retain(|own| own.info_hash != hash))
        .makes_old(Stale::of(&[Topic::BetterCopies]))
        .failing(failed);
    undo::later(turned, words, &offer_key(offer), cx);
}

pub fn show_in_folder(name: String, hash: String, cx: &mut App) {
    Change::new(move |yoru: &Client| yoru.reveal_download(&hash)).failing(format!("Couldn't show {name}")).send(cx);
}

pub fn hold(it: &Download, stop: bool, cx: &mut App) {
    match &it.what {
        Loaded::Row(row) => pause(vec![row.clone()], stop, cx),
        Loaded::Wish(wish, _) => hold_wish(wish, stop, cx),
        _ => {}
    }
}

pub fn wish_of(it: &Download) -> Option<Queued> {
    match &it.what {
        Loaded::Row(row) => row.wish.clone(),
        Loaded::Wish(wish, _) => Some(wish.clone()),
        _ => None,
    }
}

pub fn drop_it(it: &Download, act: Act, cx: &mut App) {
    match &it.what {
        Loaded::Wish(wish, got) if act == Act::LeaveQueue => leave_queue(wish, got.as_ref(), cx),
        Loaded::Run(run) => leave_run(run, cx),
        _ => remove(&it.rows(), cx),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::server::downloads::{Downloads, Part};

    fn wish(id: i64) -> Queued {
        Queued { anime_id: id, ep_key: "1".into(), ..Queued::default() }
    }

    #[test]
    fn moves_one_step_or_to_an_end() {
        let ids = |items: &[Queued]| items.iter().map(|own| own.anime_id).collect::<Vec<_>>();
        let start = vec![wish(1), wish(2), wish(3)];
        for (shift, order) in [
            (Shift::Up, [2, 1, 3]),
            (Shift::Down, [1, 3, 2]),
            (Shift::Top, [2, 1, 3]),
            (Shift::Bottom, [1, 3, 2]),
            (Shift::Pause, [1, 2, 3]),
        ] {
            let mut items = start.clone();
            shifted(&mut items, &wish(2), shift);
            assert_eq!(ids(&items), order, "{shift:?}");
        }
        let mut items = start.clone();
        shifted(&mut items, &wish(9), Shift::Top);
        assert_eq!(ids(&items), [1, 2, 3]);
        shifted(&mut items, &wish(3), Shift::Down);
        assert_eq!(ids(&items), [1, 2, 3]);
    }

    #[test]
    fn a_pack_stays_until_its_last_file_goes() {
        let part = |file_index| Part { file_index, ..Part::default() };
        let pack = crate::server::downloads::Download {
            info_hash: "a".into(),
            parts: vec![part(0), part(1)],
            bytes_on_disk: 30,
            ..Default::default()
        };
        let row = |file| {
            let mut row = Row { file: Some(file), download: pack.clone(), ..Row::default() };
            row.download.bytes_on_disk = 10;
            row
        };
        let downloads = Arc::new(Downloads { items: vec![pack.clone()], ..Downloads::default() });
        let mut traffic = Traffic { downloads, ..Traffic::default() };
        gone(&mut traffic, &[row(0)]);
        assert_eq!(traffic.downloads.items[0].parts.len(), 1);
        assert_eq!(traffic.downloads.items[0].bytes_on_disk, 20);
        gone(&mut traffic, &[row(1)]);
        assert!(traffic.downloads.items.is_empty());
    }

    #[test]
    fn many_are_held_only_where_it_changes_something() {
        let row = |paused, percent| {
            let mut row = Row::default();
            (row.download.paused, row.download.percent) = (paused, percent);
            row
        };
        let rows = [row(false, 10.), row(true, 10.), row(false, 100.)];
        assert_eq!(to_hold(&rows, true), [row(false, 10.)]);
        assert_eq!(to_hold(&rows, false), [row(true, 10.)]);
    }
}
