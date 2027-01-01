use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use super::list::{About, Span, Stored, Wish, drop_parts, file_name, part_name};
use super::smaller::{Copied, Sides, Way};
use crate::rules::episodes::{not_out_yet, shown_number, title};
use crate::server::downloads::QueueState;
use crate::server::episodes::{Episode, Skip};
use crate::server::watch::Opened;
use crate::server::watching::{Play, Session};
use crate::server::{Client, Fault, Reply, now_millis};

const TELL_EVERY: Duration = Duration::from_millis(500);
const BEAT: Duration = Duration::from_secs(30);
const SKIPS_AGAIN: Duration = Duration::from_secs(3);
const SKIPS_TRIES: usize = 5;
const HELD_THERE: &str = "Paused on the PC";
const GONE_THERE: &str = "It's no longer in the PC's downloads";
const NO_CONVERTER: &str = "The PC has no converter for smaller copies";

pub struct Order {
    pub yoru: Client,
    pub folder: PathBuf,
    pub wish: Wish,
    pub made: i64,
    pub stop: Arc<AtomicBool>,
}

pub enum End {
    Saved(Box<(Stored, About)>),
    Waits { message: String, percent: Option<f64>, unaired: bool },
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
        let (downloads, queue) = (yoru.downloads()?, yoru.queue()?);
        let queued = queue.items.iter().find(|item| item.anime_id == show && item.episode == number);
        let word = number.to_string();
        let mut parts = downloads.items.iter().flat_map(|item| &item.parts);
        let part = parts.find(|part| part.anime_id == show && part.ep_key == word);
        let holds = |anime_id: i64, episodes: &[String]| anime_id == show && episodes.contains(&word);
        let item = downloads.items.iter().find(|item| holds(item.anime_id, &item.episodes));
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
        })
    }

    fn skips(&self, episode: &Episode) -> Vec<Span> {
        let (show, number) = self.wish.key();
        let known = Some(episode.duration).filter(|seconds| *seconds > 0.);
        let seconds = known.or(episode.runtime.map(|minutes| minutes as f64 * 60.)).unwrap_or_default();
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

    fn original(&self, session: &Session, tell: &dyn Fn(News)) -> Reply<Option<Copied>> {
        let (show, number) = self.wish.key();
        let opened = self.yoru.open_watch(show, number, &session.stream_url, None)?;
        let copied = if opened.complete { self.whole(session, &opened, tell).map(Some) } else { Ok(None) };
        drop(self.yoru.close_stream(&opened.id));
        copied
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
        let smaller = !self.wish.quality.is_empty();
        let way = if smaller { self.smaller(&session, &prefs, tell)? } else { Way::Original { for_subtitles: false } };
        let (copied, quality, for_subtitles) = match way {
            Way::Copy(copied) => (*copied, self.wish.quality.clone(), false),
            Way::NoConverter => return Ok(End::Never(NO_CONVERTER.into())),
            Way::Waits => return self.wait_for_pc(true, true, false),
            Way::Original { for_subtitles } => match self.original(&session, tell)? {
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
            skips: self.skips(episode),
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
