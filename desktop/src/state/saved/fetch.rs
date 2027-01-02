use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use super::list::{About, Span, Stored, Wish, drop_parts, file_name, part_name};
use super::smaller::{Copied, Sides, Way};
use crate::player::facts::media;
use crate::rules::activity::size;
use crate::rules::episodes::{not_out_yet, shown_number, title};
use crate::server::downloads::QueueState;
use crate::server::episodes::Skip;
use crate::server::watch::Opened;
use crate::server::watching::{Play, Session};
use crate::server::{Client, Fault, Reply, now_millis};
use crate::video::about_file;

const TELL_EVERY: Duration = Duration::from_millis(500);
const LONGEST_REST: Duration = Duration::from_secs(30);
const BEAT: Duration = Duration::from_secs(30);
const SKIPS_AGAIN: Duration = Duration::from_secs(3);
const SKIPS_TRIES: usize = 5;
const SPARE: i64 = 300_000_000;
const HELD_THERE: &str = "Paused on the PC";
const GONE_THERE: &str = "It's no longer in the PC's downloads";
const NO_CONVERTER: &str = "The PC has no converter for smaller copies";
pub const WAITS_TO_AIR: &str = "Waits for the episode to air";

pub struct Order {
    pub yoru: Client,
    pub folder: PathBuf,
    pub wish: Wish,
    pub made: i64,
    pub stop: Arc<AtomicBool>,
}

pub enum End {
    Saved(Box<(Stored, About)>),
    Waits { message: String, percent: Option<f64>, unaired: bool, asked: bool },
    Planned(i64),
    Unplanned,
    Never(String),
}

pub enum News {
    Preparing,
    Saving(i64),
    Arrived(i64),
    Joined { done: i64, bytes: i64 },
    Finishing,
    Ended(Reply<End>),
}

fn no_room_words(needs: i64, free: i64) -> Option<String> {
    (free < needs.saturating_add(SPARE)).then(|| match needs {
        0 => format!("Not enough room on this device: only {} is free", size(free)),
        _ => format!("Not enough room on this device: it needs {} and {} is free", size(needs), size(free)),
    })
}

pub(super) fn release_words(session: &Session) -> [String; 5] {
    let (place, size) = (session.file_index.to_string(), session.size.to_string());
    [session.source.clone(), session.info_hash.clone(), session.title.clone(), place, size]
}

impl Order {
    pub(super) fn left(&self) -> bool {
        self.stop.load(Ordering::Acquire)
    }

    fn wait_for_pc(&self, whole: bool, downloading: bool, unaired: bool) -> Reply<End> {
        let ((show, number), yoru) = (self.wish.key(), &self.yoru);
        let queue = yoru.queue()?;
        let downloads = yoru.downloads()?;
        let queued = queue.items.iter().find(|item| item.anime_id == show && item.episode == number);
        let word = number.to_string();
        let mut parts = downloads.items.iter().flat_map(|item| &item.parts);
        let part = parts.find(|part| part.anime_id == show && part.ep_key == word);
        let holds = |anime_id: i64, episodes: &[String]| anime_id == show && episodes.contains(&word);
        let item = downloads.items.iter().find(|item| holds(item.anime_id, &item.episodes));
        let waits_there = queued.is_some_and(|queued| queued.state != QueueState::Failed);
        let known = waits_there || item.is_some() || part.is_some() || downloading;
        let planned = self.wish.planned();
        if !known && (planned || self.wish.asked) {
            let later = queue.later.iter().find(|later| later.anime_id == show && later.episodes.contains(&number));
            if let Some(later) = later {
                return Ok(End::Planned(later.start_at.saturating_mul(1000)));
            }
            if planned && !self.wish.asked && queued.is_none() {
                return Ok(End::Unplanned);
            }
        }
        if unaired && !self.wish.asked && !known {
            return Ok(End::Waits { message: WAITS_TO_AIR.into(), percent: None, unaired, asked: false });
        }
        if !whole {
            let failed = queued.filter(|queued| queued.state == QueueState::Failed);
            if let Some(failed) = failed.filter(|_| self.wish.asked) {
                let why = failed.error.clone().filter(|why| !why.is_empty());
                let why = why.unwrap_or_else(|| "no release found".into());
                return Ok(End::Never(format!("The PC couldn't download it: {why}")));
            }
            if self.wish.asked && queued.is_none() && item.is_none() && part.is_none() && !downloading {
                return Ok(End::Never(GONE_THERE.into()));
            }
            if !self.wish.asked && (queued.is_none() || failed.is_some()) && !self.left() {
                yoru.download(show, number, 0)?;
            }
        }
        let resting = item.is_some_and(|item| item.paused && !item.waiting && item.percent < 100.);
        let held = queued.map_or(self.wish.asked && resting, |queued| queued.state == QueueState::Paused);
        let done = part.filter(|part| part.size > 0).map(|part| part.done as f64 / part.size as f64 * 100.);
        Ok(End::Waits {
            message: if held { HELD_THERE.into() } else { String::new() },
            percent: done.or(item.map(|item| item.percent)),
            unaired,
            asked: true,
        })
    }

    pub(super) fn make_room(&self) -> bool {
        let begun = Instant::now();
        while super::stream_runs_thin() && begun.elapsed() < LONGEST_REST && !self.left() {
            std::thread::sleep(TELL_EVERY);
        }
        begun.elapsed() >= TELL_EVERY
    }

    pub(super) fn skips(&self, seconds: f64) -> Vec<Span> {
        let (show, number) = self.wish.key();
        for turn in 0..SKIPS_TRIES {
            let Ok(told) = self.yoru.skips(show, number, seconds) else { return Vec::new() };
            if !told.finding || turn + 1 == SKIPS_TRIES || self.left() {
                let span = |skip: Skip| Span { kind: skip.kind, start: skip.start, end: skip.end };
                return told.ranges.into_iter().map(span).collect();
            }
            std::thread::sleep(SKIPS_AGAIN);
        }
        Vec::new()
    }

    fn to_come(&self, session: &Session) -> i64 {
        let part = part_name(self.wish.key(), &release_words(session).each_ref().map(String::as_str));
        let had = std::fs::metadata(self.folder.join(part)).map_or(0, |file| file.len() as i64);
        (session.size - had).max(0)
    }

    fn no_room(&self, needs: i64) -> Option<String> {
        no_room_words(needs, crate::system::disk::room(&self.folder)? as i64)
    }

    fn original(&self, session: &Session, listed: f64, tell: &dyn Fn(News)) -> Reply<Option<Copied>> {
        let (show, number) = self.wish.key();
        let opened = self.yoru.open_watch(show, number, &session.stream_url, None)?;
        let copied = if opened.complete { self.whole(session, &opened, tell).map(Some) } else { Ok(None) };
        let copied = copied.map(|copied| {
            copied.map(|copied| {
                tell(News::Finishing);
                Copied { skips: self.skips(self.describe(&opened.id).unwrap_or(listed)), ..copied }
            })
        });
        drop(self.yoru.close_stream(&opened.id));
        copied
    }

    fn describe(&self, id: &str) -> Option<f64> {
        let file = self.folder.join(file_name(self.wish.key(), self.made));
        let about = about_file(&file).inspect_err(|error| eprintln!("the saved episode wasn't looked at: {error}"));
        let media = media(about.ok()?);
        let seconds = Some(media.duration).filter(|seconds| *seconds > 0.)?;
        drop(self.yoru.describe_watch(id, &media));
        Some(seconds)
    }

    fn whole(&self, session: &Session, opened: &Opened, tell: &dyn Fn(News)) -> Reply<Copied> {
        tell(News::Saving(session.size));
        std::fs::create_dir_all(&self.folder).map_err(|error| Fault::own_file(&error))?;
        let own = self.own_subtitle()?;
        let mut sides = Sides::new(&self.folder, self.wish.key(), self.made);
        let own = sides.add_own(own.as_ref())?;
        let bytes = self.pour(&opened.id, &opened.url, &release_words(session).each_ref().map(String::as_str), tell)?;
        Ok(Copied { bytes: bytes + sides.keep(), own, ..Copied::default() })
    }

    fn pour(&self, id: &str, url: &str, release: &[&str], tell: &dyn Fn(News)) -> Reply<u64> {
        let key = self.wish.key();
        let (to, part) = (self.folder.join(file_name(key, self.made)), part_name(key, release));
        drop_parts(&self.folder, key, &[&part]);
        let (mut told, mut beat) = (None::<Instant>, Instant::now());
        self.yoru.save_on(url, &self.folder.join(part), &to, |bytes| {
            if self.make_room() {
                told = None;
            }
            if told.is_none_or(|told| told.elapsed() >= TELL_EVERY) {
                told = Some(Instant::now());
                tell(News::Arrived(bytes as i64));
            }
            if beat.elapsed() >= BEAT {
                beat = Instant::now();
                drop(self.yoru.stream_health(id));
            }
            !self.left()
        })
    }

    fn fetch(&self, tell: &dyn Fn(News)) -> Reply<End> {
        let ((show, number), yoru) = (self.wish.key(), &self.yoru);
        let episodes = yoru.episodes(show)?;
        let ready = yoru.saved_ready(show, number)?;
        let episode = episodes.items.iter().find(|episode| episode.number == number);
        let Some(episode) = episode.filter(|_| ready.ready) else {
            let unaired = episode.is_some_and(|episode| not_out_yet(episode, now_millis(), false));
            return self.wait_for_pc(false, ready.downloading, unaired);
        };
        tell(News::Preparing);
        let (page, prefs) = (yoru.show(show)?, yoru.prefs(show)?);
        let play = Play { anime_id: show, episode: number, keep: true, ..Play::default() };
        let session = yoru.play(&play)?;
        let known = Some(episode.duration).filter(|seconds| *seconds > 0.);
        let listed = known.or(episode.runtime.map(|minutes| minutes as f64 * 60.)).unwrap_or_default();
        let smaller = !self.wish.quality.is_empty();
        if let Some(words) = self.no_room(if smaller { 0 } else { self.to_come(&session) }) {
            return Ok(End::Never(words));
        }
        let way = if smaller { self.smaller(&session, &prefs, tell)? } else { Way::Original { for_subtitles: false } };
        let (copied, quality, for_subtitles) = match way {
            Way::Copy(copied) => (*copied, self.wish.quality.clone(), false),
            Way::NoConverter => return Ok(End::Never(NO_CONVERTER.into())),
            Way::Waits => return self.wait_for_pc(true, true, false),
            Way::Original { for_subtitles } => match self.original(&session, listed, tell)? {
                Some(copied) => (copied, String::new(), for_subtitles),
                None => return self.wait_for_pc(true, true, false),
            },
        };
        tell(News::Finishing);
        let about = About {
            title: page.title.clone(),
            cover: page.facts.cover.clone(),
            film: page.facts.format == "MOVIE",
            total: page.facts.episodes.or(page.episodes).unwrap_or_default(),
            status: page.facts.status.clone(),
            prefs: prefs.effective.clone(),
        };
        let for_size = smaller && quality.is_empty() && !for_subtitles;
        let stored = Stored {
            for_size,
            show,
            episode: number,
            shown: shown_number(episode),
            name: title(episode).unwrap_or_default().to_string(),
            spoiler: episode.spoiler,
            made: self.made,
            bytes: copied.bytes as i64,
            saved_at: now_millis(),
            start_at: session.start_at,
            release: session.title,
            source: session.source,
            info_hash: session.info_hash,
            file_index: session.file_index,
            skips: copied.skips,
            quality,
            for_subtitles,
            heard: copied.heard,
            titles: copied.titles,
            fonts: copied.fonts,
            own: copied.own,
        };
        Ok(End::Saved(Box::new((stored, about))))
    }
}

pub fn run(order: &Order, tell: &dyn Fn(News)) {
    let end = order.fetch(tell);
    tell(News::Ended(end));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_episode_that_does_not_fit_says_how_much_is_missing() {
        assert_eq!(no_room_words(1_400_000_000, 2_000_000_000), None);
        let told = no_room_words(1_400_000_000, 1_500_000_000).unwrap();
        assert!(told.contains(&size(1_400_000_000)) && told.contains(&size(1_500_000_000)), "{told}");
        assert!(no_room_words(0, 100_000_000).is_some_and(|told| told.contains("only")));
    }
}
