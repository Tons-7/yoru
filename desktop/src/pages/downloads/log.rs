use std::collections::{BTreeMap, BTreeSet};

use gpui::prelude::*;
use gpui::{App, Context, Entity, Global, Subscription};

use crate::rules::downloads::{Growth, Row, episode_rows};
use crate::server::downloads::{QueueState, Queued};
use crate::state::fetching::DownloadsNow;
use crate::state::store::{Watch, watch};

const MOST: usize = 12;

type Spot = (i64, String);

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Finished {
    pub key: String,
    pub name: String,
    pub anime_id: i64,
    pub ep_key: String,
    pub cover: Option<String>,
    pub bytes: i64,
    pub at: i64,
}

#[derive(Default)]
pub struct Log {
    rows: BTreeMap<String, bool>,
    wished: BTreeSet<Spot>,
    looked: bool,
    list: Vec<Finished>,
    said: String,
    attends: Option<(Watch<DownloadsNow>, Subscription)>,
}

struct Held(Entity<Log>);

impl Global for Held {}

pub fn log(cx: &mut App) -> Entity<Log> {
    if !cx.has_global::<Held>() {
        let log = cx.new(|cx| {
            let traffic = watch(DownloadsNow, cx);
            let looks = cx.observe(traffic.slot(), |log: &mut Log, _, cx| log.look(cx));
            Log { attends: Some((traffic, looks)), ..Log::default() }
        });
        cx.set_global(Held(log));
    }
    cx.global::<Held>().0.clone()
}

impl Log {
    fn look(&mut self, cx: &mut Context<Self>) {
        let Some(traffic) = self.attends.as_ref().and_then(|(traffic, _)| traffic.data(cx)) else { return };
        let now = super::now_millis();
        let rows = episode_rows(&traffic.downloads.items, &mut Growth::default(), now);
        let new = self.see(&rows, &traffic.queue.items, now);
        if !new.is_empty() {
            self.said = words(&new);
            cx.notify();
        }
    }

    pub fn list(&self) -> &[Finished] {
        &self.list
    }

    pub fn said(&self) -> &str {
        &self.said
    }

    fn see(&mut self, rows: &[Row], queue: &[Queued], now: i64) -> Vec<Finished> {
        let mut new = Vec::new();
        for row in rows.iter().filter(|row| row.finished() && !row.pinned) {
            let before = self.rows.get(&row.key).copied();
            let asked = || row.episodes.iter().any(|key| self.wished.contains(&(row.anime_id, key.clone())));
            if self.looked && (before == Some(false) || (before.is_none() && asked())) {
                new.push(Finished {
                    key: row.key.clone(),
                    name: row.label(),
                    anime_id: row.anime_id,
                    ep_key: row.episodes.first().cloned().unwrap_or_default(),
                    cover: row.cover.clone(),
                    bytes: row.bytes_on_disk,
                    at: now,
                });
            }
        }
        self.rows = rows.iter().map(|row| (row.key.clone(), row.finished())).collect();
        let open = queue.iter().filter(|wish| wish.state != QueueState::Failed);
        self.wished = open.map(|wish| (wish.anime_id, wish.ep_key.clone())).collect();
        self.looked = true;
        self.list.retain(|one| self.rows.get(&one.key) == Some(&true) && new.iter().all(|own| own.key != one.key));
        self.list.splice(0..0, new.iter().cloned());
        self.list.truncate(MOST);
        new
    }

    pub fn dismiss(&mut self, key: &str) {
        self.list.retain(|one| one.key != key);
    }

    pub fn dismiss_all(&mut self) {
        self.list.clear();
    }
}

fn words(new: &[Finished]) -> String {
    match new {
        [] => String::new(),
        [only] => format!("Finished {}", only.name),
        many => format!("Finished {} episodes", many.len()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::server::downloads::Download;

    fn row(key: &str, percent: f64) -> Row {
        let download =
            Download { name: key.into(), anime_id: 1, episodes: vec![key.into()], percent, ..Download::default() };
        Row { key: key.into(), download, ..Row::default() }
    }

    fn wish(key: &str) -> Queued {
        Queued { anime_id: 1, ep_key: key.into(), ..Queued::default() }
    }

    fn keys(log: &Log) -> Vec<&str> {
        log.list().iter().map(|one| one.key.as_str()).collect()
    }

    #[test]
    fn remembers_what_finished_since_the_last_look() {
        let mut log = Log::default();
        assert!(log.see(&[row("1", 100.), row("2", 40.)], &[wish("3")], 0).is_empty());
        let new = log.see(&[row("1", 100.), row("2", 100.), row("3", 100.)], &[], 5);
        assert_eq!(new.len(), 2);
        assert_eq!(words(&new), "Finished 2 episodes");
        assert_eq!(keys(&log), ["2", "3"]);
        assert!(log.see(&[row("1", 100.), row("2", 100.), row("3", 100.)], &[], 6).is_empty());
        assert_eq!(keys(&log), ["2", "3"]);
        log.see(&[row("1", 100.), row("3", 100.)], &[], 7);
        assert_eq!(keys(&log), ["3"]);
        log.dismiss("3");
        assert!(log.list().is_empty());
    }

    #[test]
    fn what_was_there_before_is_not_new() {
        let mut log = Log::default();
        log.see(&[], &[], 0);
        assert!(log.see(&[row("1", 100.)], &[], 1).is_empty());
    }

    #[test]
    fn the_list_stays_short() {
        let mut log = Log::default();
        let rows = |percent: f64| (0..50).map(|at| row(&at.to_string(), percent)).collect::<Vec<_>>();
        log.see(&rows(10.), &[], 0);
        assert_eq!(log.see(&rows(100.), &[], 1).len(), 50);
        assert_eq!(log.list().len(), MOST);
    }
}
