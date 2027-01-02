mod fetch;
mod list;
mod smaller;

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use futures::StreamExt as _;
use futures::channel::mpsc::unbounded;
use futures::future::{Either, select};
use gpui::prelude::*;
use gpui::{App, Context, Entity, Global, Task};

use self::fetch::{End, News, Order, WAITS_TO_AIR};
use self::list::{FONTS, List, OWN, Shelf, Taken, Wish, drop_parts};
use self::smaller::made_of;
use super::store::{self, Change, here};
use super::{pc, undo};
use crate::pages::settings::own;
use crate::parts::on_phone;
use crate::rules::downloads::SavedHere;
use crate::rules::storage::{
    OUT_OF_REACH, SavePhase, Saving, WAITS_FOR_WIFI, ask_pc_again_after, hides_saved_title, saving_places,
    start_again_after,
};
use crate::rules::watching::saved_gap;
use crate::server::episodes::{Episode, Episodes, Skip, Skips};
use crate::server::live::{Reach, Stale, Topic};
use crate::server::settings::Prefs;
use crate::server::shows::{Facts, Page};
use crate::server::stream::{OwnSubtitle, Stream};
use crate::server::watching::{At, Offline};
use crate::server::{Client, Fault, Reply, Trouble, now_millis};
use crate::system::shell;

pub use self::list::{Key, Stored};

pub const SMALLER: &str = "720";
const FOLDER: &str = "episodes";
const NO_ROOM: &str = "This device ran out of room for it";
const LET_IN: &str = "Waiting until this device is let in again";
const WAITS_FOR_PC: &str = "Waits until this device is connected to the PC again";
const FOR_ANOTHER_PC: &str = "Waits for the PC it was asked from. Connect to that PC again to save it.";
const AGAIN: &str = "Starting again";
const NOT_KEPT: &str = "Couldn't write the list of saved episodes. Check this device's free space.";
const STALLED: i64 = 90_000;
const NETWORK_AGAIN: i64 = 30_000;
const LET_IN_AGAIN: i64 = 60_000;
const PLAN_AGAIN: i64 = 20_000;
const THIN_FOR: i64 = 3000;
const SEND_EVERY: i64 = 30_000;
const SEND_AGAIN: i64 = 60_000;
const PLACE_ANSWERS: u64 = 2;
const PLACE_WAIT: Duration = Duration::from_millis(1500);
const KEEP_FILE: Duration = Duration::from_secs(45);
const TIDY_EVERY: Duration = Duration::from_secs(60 * 60);

static GOES: Mutex<Option<Goes>> = Mutex::new(None);

#[derive(Clone, Debug, PartialEq)]
pub enum Goes {
    Saving { words: String, percent: u8, anywhere: bool },
    Looking { anywhere: bool },
    ForWifi,
}

pub fn goes() -> Option<Goes> {
    GOES.lock().unwrap_or_else(PoisonError::into_inner).clone()
}

struct Here(Entity<Saved>);

impl Global for Here {}

static RUNS_THIN: AtomicI64 = AtomicI64::new(i64::MIN);

pub fn give_way() {
    RUNS_THIN.store(now_millis(), Ordering::Relaxed);
}

fn stream_runs_thin() -> bool {
    now_millis().saturating_sub(RUNS_THIN.load(Ordering::Relaxed)) < THIN_FOR
}

fn starts(after: i64) -> String {
    format!("Starts {}", crate::actions::clock().planned(after / 1000))
}

#[derive(Default)]
struct Job {
    saving: Saving,
    again_at: i64,
    later: bool,
    tries: u32,
}

impl Job {
    fn new(wish: &Wish) -> Self {
        let phase = match (wish.failed.is_empty(), wish.paused) {
            (false, _) => SavePhase::Failed,
            (true, true) => SavePhase::Paused,
            (true, false) => SavePhase::Queued,
        };
        let saving = Saving {
            anime_id: wish.show,
            episode: wish.episode,
            phase,
            smaller: !wish.quality.is_empty(),
            message: wish.failed.clone(),
            ..Saving::default()
        };
        let mut job = Self { saving, ..Self::default() };
        if phase == SavePhase::Queued && wish.after > now_millis() {
            job.rest(SavePhase::Stopped, &starts(wish.after), wish.after);
            job.later = true;
        }
        job
    }

    fn waits_for_its_day(&self) -> bool {
        self.later && self.again_at > now_millis()
    }

    fn rest(&mut self, phase: SavePhase, message: &str, until: i64) {
        let Saving { anime_id, episode, smaller, done, total, bytes, .. } = self.saving;
        let goes_on = matches!(phase, SavePhase::Stopped | SavePhase::Paused);
        let (done, total, bytes) = if goes_on { (done, total, bytes) } else { (0, 0, 0) };
        let message = message.into();
        self.saving = Saving { anime_id, episode, smaller, phase, message, done, total, bytes, ..Saving::default() };
        self.again_at = until;
    }

    fn rests(&self) -> bool {
        matches!(self.saving.phase, SavePhase::Failed | SavePhase::Paused)
    }
}

struct Running {
    key: Key,
    turn: u64,
    stop: Arc<AtomicBool>,
    heard: i64,
    begun: i64,
    from: Option<i64>,
}

pub struct Saved {
    yoru: Client,
    apart: bool,
    shelf: Arc<Shelf>,
    list: List,
    loaded: bool,
    reach: Reach,
    jobs: BTreeMap<Key, Job>,
    running: Option<Running>,
    turn: u64,
    wake: Task<()>,
    sending: bool,
    sent_at: i64,
    warned: bool,
    known: bool,
    learning: Task<()>,
}

pub struct Held {
    pub stored: Stored,
    pub path: PathBuf,
    pub start_at: f64,
    pub gap: Option<String>,
    pub page: Arc<Page>,
    pub list: Arc<Episodes>,
    pub prefs: Arc<Prefs>,
    pub skips: Arc<Skips>,
    pub made: Option<Arc<Stream>>,
    pub fonts: Option<PathBuf>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum State {
    Saved,
    Saving(String),
    Failed(String),
}

pub struct Group {
    pub show: i64,
    pub title: String,
    pub cover: String,
    pub episodes: Vec<Stored>,
}

pub fn start(folder: Option<PathBuf>, cx: &mut App) {
    let store = here(cx);
    let yoru = store.read(cx).yoru().clone();
    let reach = store.read(cx).reach().clone();
    let apart = yoru.is_here();
    let Some(folder) = folder.filter(|_| !apart || on_phone()) else { return };
    let shelf = Arc::new(Shelf::new(folder.join(FOLDER)));
    let own = shelf.clone();
    let id = pc::now().map(|pc| pc.id.clone()).unwrap_or_default();
    let saved = cx.new(|cx| {
        cx.observe(&store, |saved: &mut Saved, store, cx| {
            let reach = store.read(cx).reach().clone();
            saved.reach_changed(reach, cx);
        })
        .detach();
        cx.observe_self(|saved: &mut Saved, cx| {
            let goes = saved.goes(!rule(own::SAVE_ON_WIFI, cx));
            *GOES.lock().unwrap_or_else(PoisonError::into_inner) = goes;
        })
        .detach();
        Saved {
            yoru,
            apart,
            shelf: own,
            known: !id.is_empty(),
            list: List { pc: id, ..List::default() },
            loaded: false,
            reach,
            jobs: BTreeMap::new(),
            running: None,
            turn: 0,
            wake: Task::ready(()),
            sending: false,
            sent_at: 0,
            warned: false,
            learning: Task::ready(()),
        }
    });
    let reading = {
        let shelf = shelf.clone();
        cx.background_spawn(async move { shelf.open() })
    };
    let weak = saved.downgrade();
    cx.spawn(async move |cx| {
        let list = reading.await;
        let _ = weak.update(cx, |saved, cx| saved.opened(list, cx));
        while let Ok(shelf) = weak.update(cx, |saved, cx| {
            saved.tidy_away(cx);
            saved.shelf.clone()
        }) {
            let write = async move { shelf.write() };
            if let Err(error) = cx.background_executor().spawn(write).await {
                eprintln!("the list of saved episodes: {error}");
            }
            cx.background_executor().timer(TIDY_EVERY).await;
        }
    })
    .detach();
    cx.set_global(Here(saved));
    cx.on_app_quit(move |_| {
        let shelf = shelf.clone();
        async move {
            if let Err(error) = shelf.write() {
                eprintln!("the list of saved episodes: {error}");
            }
        }
    })
    .detach();
}

pub fn own(cx: &App) -> Option<Entity<Saved>> {
    cx.try_global::<Here>().map(|here| here.0.clone())
}

pub fn takes_more(cx: &App) -> bool {
    own(cx).is_some_and(|own| !own.read(cx).apart)
}

pub fn cut_off(cx: &App) -> bool {
    own(cx).is_some() && *here(cx).read(cx).reach() != Reach::Fine
}

pub fn save(show: i64, title: &str, numbers: &[i64], cx: &mut App) {
    let Some(own) = own(cx).filter(|_| takes_more(cx)) else { return };
    let quality = quality(cx);
    own.update(cx, |saved, cx| {
        for number in numbers {
            saved.wish((show, *number), title, quality);
        }
        saved.keep(cx);
        saved.pump(cx);
    });
}

pub fn save_later(show: i64, title: &str, numbers: &[i64], at: i64, cx: &mut App) {
    let Some(own) = own(cx).filter(|_| takes_more(cx)) else { return };
    let quality = quality(cx);
    own.update(cx, |saved, cx| {
        for number in numbers {
            let key = (show, *number);
            if saved.list.plan(key, title, quality, at.saturating_mul(1000))
                && let Some(wish) = saved.list.line.iter().find(|wish| wish.key() == key)
            {
                saved.jobs.insert(key, Job::new(wish));
            }
        }
        saved.keep(cx);
        saved.pump(cx);
    });
}

pub fn planned(show: i64, numbers: &[i64], cx: &App) -> Vec<i64> {
    let Some(own) = own(cx) else { return Vec::new() };
    let line = &own.read(cx).list.line;
    let waits = line.iter().filter(|wish| wish.show == show && wish.after != 0 && wish.failed.is_empty());
    waits.map(|wish| wish.episode).filter(|episode| numbers.contains(episode)).collect()
}

pub fn forget_plan(show: i64, numbers: &[i64], cx: &mut App) {
    planned(show, numbers, cx).into_iter().for_each(|number| cancel((show, number), cx));
}

fn try_in(key: Key, quality: Option<&str>, cx: &mut App) {
    let Some(own) = own(cx) else { return };
    own.update(cx, |saved, cx| {
        let Some(wish) = saved.list.line.iter_mut().find(|wish| wish.key() == key) else { return };
        if quality.is_none() && wish.paused && wish.after > now_millis() {
            wish.paused = false;
            saved.jobs.insert(key, Job::new(wish));
        } else {
            let wish = wish.clone();
            saved.wish(key, &wish.title, quality.unwrap_or(&wish.quality));
        }
        saved.keep(cx);
        saved.pump(cx);
    });
}

pub fn again(key: Key, cx: &mut App) {
    try_in(key, None, cx);
}

pub fn save_original(key: Key, cx: &mut App) {
    try_in(key, Some(""), cx);
}

pub fn quality(cx: &App) -> &'static str {
    if own::get(own::SAVE_QUALITY, cx) == SMALLER { SMALLER } else { "" }
}

pub fn set_quality(quality: &str, cx: &mut App) {
    if let Err(words) = own::set(own::SAVE_QUALITY, quality, cx) {
        undo::warn(words, None, cx);
    }
    if let Some(own) = own(cx) {
        own.update(cx, |_, cx| cx.notify());
    }
}

pub fn own_subtitle(key: Key, cx: &App) -> Option<impl FnOnce() -> Option<OwnSubtitle> + Send + use<>> {
    let own = own(cx)?;
    let saved = own.read(cx);
    let one = saved.list.find(key).filter(|one| !one.own.is_empty())?;
    let (name, path) = (one.own.clone(), saved.shelf.path(&one.side(OWN)));
    Some(move || std::fs::read_to_string(path).ok().map(|ass| OwnSubtitle { name, ass }))
}

pub fn keep_skips(key: Key, ranges: &[Skip], cx: &mut App) {
    let Some(own) = own(cx) else { return };
    own.update(cx, |saved, cx| {
        let Some(one) = saved.list.episodes.iter_mut().find(|one| one.key() == key) else { return };
        if one.set_skips(ranges) {
            saved.keep(cx);
        }
    });
}

pub fn cancel(key: Key, cx: &mut App) {
    let Some(own) = own(cx) else { return };
    own.update(cx, |saved, cx| {
        if let Some(running) = saved.running.take_if(|running| running.key == key) {
            running.stop.store(true, Ordering::Release);
        }
        saved.jobs.remove(&key);
        saved.list.line.retain(|wish| wish.key() != key);
        let folder = saved.shelf.folder.clone();
        cx.background_spawn(async move { drop_parts(&folder, key, &[]) }).detach();
        saved.keep(cx);
        saved.pump(cx);
    });
}

pub fn pause(key: Key, cx: &mut App) {
    let Some(own) = own(cx) else { return };
    own.update(cx, |saved, cx| {
        let Some(wish) = saved.list.line.iter_mut().find(|wish| wish.key() == key && wish.failed.is_empty()) else {
            return;
        };
        wish.paused = true;
        if let Some(running) = saved.running.take_if(|running| running.key == key) {
            running.stop.store(true, Ordering::Release);
        }
        if let Some(job) = saved.jobs.get_mut(&key) {
            job.rest(SavePhase::Paused, "", 0);
        }
        saved.keep(cx);
        saved.pump(cx);
    });
}

pub fn remove(keys: &[Key], cx: &mut App) {
    let Some(own) = own(cx) else { return };
    let taken = own.update(cx, |saved, cx| {
        let taken: Vec<Taken> = keys.iter().filter_map(|key| saved.list.take(*key)).collect();
        saved.keep(cx);
        for one in &taken {
            saved.forget_file(one.one.clone(), cx);
        }
        taken
    });
    let Some(first) = taken.first() else { return };
    let words = match (taken.len(), first.about.film) {
        (1, true) => format!("Removed {} from this device", first.about.title),
        (1, false) => format!("Removed {} episode {} from this device", first.about.title, first.one.shown),
        (many, _) => format!("Removed {many} episodes from this device"),
    };
    let name = format!("saved:{}-{}-{}", first.one.show, first.one.episode, taken.len());
    let back = move |cx: &mut App| {
        let gone = own.update(cx, |saved, cx| {
            let count = taken.len();
            let there: Vec<Taken> =
                taken.into_iter().filter(|one| saved.shelf.path(&one.one.file()).exists()).collect();
            let gone = count - there.len();
            for one in there {
                let key = one.one.key();
                if let Some(running) = saved.running.take_if(|running| running.key == key) {
                    running.stop.store(true, Ordering::Release);
                }
                saved.jobs.remove(&key);
                saved.list.put_back(one);
            }
            saved.keep(cx);
            saved.pump(cx);
            gone
        });
        if gone > 0 {
            undo::warn("It was too long ago, the files are already deleted. Save them again.", None, cx);
        }
    };
    undo::offer(words, &name, back, cx);
}

pub fn rule(name: &str, cx: &App) -> bool {
    own::get(name, cx) == "1"
}

pub fn set_rule(name: &str, on: bool, cx: &mut App) {
    if let Err(words) = own::set(name, if on { "1" } else { "" }, cx) {
        undo::warn(words, None, cx);
    }
    if let Some(own) = own(cx) {
        own.update(cx, |saved, cx| saved.tidy_away(cx));
    }
    network_changed(cx);
}

pub fn network_changed(cx: &mut App) {
    let Some(own) = own(cx) else { return };
    own.update(cx, |saved, cx| {
        for job in saved.jobs.values_mut().filter(|job| job.saving.message == WAITS_FOR_WIFI) {
            job.again_at = 0;
        }
        saved.pump(cx);
    });
}

fn waits_for_wifi(cx: &App) -> bool {
    shell::on_mobile() == Some(true) && rule(own::SAVE_ON_WIFI, cx)
}

pub fn save_after(finished: Key, next: i64, cx: &mut App) {
    if !rule(own::SAVE_NEXT, cx) {
        return;
    }
    let Some(own) = own(cx) else { return };
    let title = own.read(cx).list.title(finished.0);
    save(finished.0, &title, &[next], cx);
}

pub fn state(key: Key, cx: &App) -> Option<State> {
    let own = own(cx)?;
    let saved = own.read(cx);
    if saved.list.find(key).is_some() {
        return Some(State::Saved);
    }
    let (_, saving, place) = saved.savings().into_iter().find(|(_, one, _)| (one.anime_id, one.episode) == key)?;
    let words = saving.words(place);
    Some(if saving.phase == SavePhase::Failed { State::Failed(words) } else { State::Saving(words) })
}

pub fn known_of(show: i64, cx: &App) -> std::collections::HashSet<i64> {
    let Some(own) = own(cx) else { return Default::default() };
    let list = &own.read(cx).list;
    let all = list.episodes.iter().map(Stored::key).chain(list.line.iter().map(|wish| wish.key()));
    all.filter(|key| key.0 == show).map(|key| key.1).collect()
}

pub fn on_device(cx: &App) -> Option<SavedHere> {
    Some(own(cx)?.read(cx).on_device())
}

pub fn held(key: Key, cx: &App) -> Option<Held> {
    own(cx)?.read(cx).held(key)
}

pub fn starts_at(key: Key, cx: &App) -> Task<f64> {
    let Some(own) = own(cx) else { return Task::ready(0.) };
    let saved = own.read(cx);
    if saved.reach != Reach::Fine {
        return Task::ready(saved.list.find(key).map_or(0., |one| saved.list.resume(one)));
    }
    let yoru = saved.yoru.within(PLACE_ANSWERS).once();
    let asked = cx.background_spawn(async move { yoru.saved_place(key.0, key.1) });
    let wait = cx.background_executor().timer(PLACE_WAIT);
    let own = own.downgrade();
    cx.spawn(async move |cx| {
        let there = match select(asked, wait).await {
            Either::Left((told, _)) => told.ok(),
            Either::Right(_) => None,
        };
        let resumes = own.read_with(cx, |saved, _| {
            let one = saved.list.find(key)?;
            Some(saved.list.resume_after(one, there.as_ref(), now_millis()))
        });
        resumes.ok().flatten().unwrap_or_default()
    })
}

pub fn finishes(at: &At, last: bool, cx: &mut App) -> bool {
    let Some(own) = own(cx).filter(|_| at.duration > 0.) else { return false };
    own.update(cx, |saved, cx| {
        let now = now_millis();
        let key = (at.anime_id, at.episode);
        let done = |list: &List| list.find(key).is_some_and(|one| list.seen(one).0);
        let before = done(&saved.list);
        saved.list.watched(at, now);
        let finished = !before && done(&saved.list);
        saved.keep(cx);
        if last || now - saved.sent_at >= SEND_EVERY {
            saved.send(cx);
        }
        saved.pump(cx);
        finished
    })
}

pub fn moved_online(at: &At, cx: &mut App) -> bool {
    let Some(own) = own(cx) else { return false };
    own.update(cx, |saved, cx| {
        let key = (at.anime_id, at.episode);
        let done = |list: &List| list.find(key).is_some_and(|one| list.seen(one).0);
        let before = done(&saved.list);
        if !saved.list.moved_online(at, now_millis()) {
            return false;
        }
        saved.keep(cx);
        !before && done(&saved.list)
    })
}

impl Saved {
    pub fn loaded(&self) -> bool {
        self.loaded
    }

    pub fn is_empty(&self) -> bool {
        self.list.episodes.is_empty() && self.list.line.is_empty()
    }

    pub fn count(&self) -> usize {
        self.list.episodes.len()
    }

    pub fn finished(&self) -> (Vec<Key>, i64) {
        let done = self.list.finished();
        (done.iter().map(|one| one.key()).collect(), done.iter().map(|one| one.bytes).sum())
    }

    fn tidy_away(&mut self, cx: &mut Context<Self>) {
        cx.notify();
        let old = if rule(own::SAVE_TIDY, cx) { self.list.old(now_millis()) } else { Vec::new() };
        if !self.loaded || old.is_empty() {
            return;
        }
        for key in old {
            if let Some(taken) = self.list.take(key) {
                self.drop_file(&taken.one, cx);
            }
        }
        self.keep(cx);
    }

    pub fn seen(&self, one: &Stored) -> (bool, f64) {
        self.list.seen(one)
    }

    pub fn hides(&self, one: &Stored) -> bool {
        let spoilers = self.list.shows.get(&one.show).and_then(|about| about.prefs.get("display.spoilers"));
        let until_watched = spoilers.is_some_and(|word| word == "unwatched");
        hides_saved_title(!one.name.is_empty(), one.spoiler, until_watched, self.seen(one).1)
    }

    pub fn is_film(&self, show: i64) -> bool {
        self.list.shows.get(&show).is_some_and(|about| about.film)
    }

    pub fn groups(&self) -> Vec<Group> {
        let mut groups: Vec<Group> = Vec::new();
        for one in &self.list.episodes {
            match groups.last_mut().filter(|group| group.show == one.show) {
                Some(group) => group.episodes.push(one.clone()),
                None => {
                    let about = self.list.shows.get(&one.show).cloned().unwrap_or_default();
                    let episodes = vec![one.clone()];
                    groups.push(Group { show: one.show, title: about.title, cover: about.cover, episodes });
                }
            }
        }
        groups.sort_by_key(|group| group.title.to_lowercase());
        groups
    }

    pub fn savings(&self) -> Vec<(String, Saving, usize)> {
        let all: Vec<Saving> = self.list.line.iter().map(|wish| self.told(wish)).collect();
        let places = saving_places(&all);
        let titles = self.list.line.iter().map(|wish| wish.title.clone());
        titles.zip(all).zip(places).map(|((title, saving), place)| (title, saving, place)).collect()
    }

    fn told(&self, wish: &Wish) -> Saving {
        let saving = self.jobs.get(&wish.key()).map_or_else(|| Job::new(wish).saving, |job| job.saving.clone());
        if matches!(saving.phase, SavePhase::Failed | SavePhase::Paused) {
            return saving;
        }
        let held = !self.apart && self.list.held_for_another(wish.key());
        if !held && self.jobs.get(&wish.key()).is_some_and(Job::waits_for_its_day) {
            return Saving { message: starts(wish.after), ..saving };
        }
        let why = match &self.reach {
            _ if self.apart => WAITS_FOR_PC,
            _ if held => FOR_ANOTHER_PC,
            Reach::Fine => return saving,
            Reach::Away => OUT_OF_REACH,
            Reach::Shut(_) => LET_IN,
        };
        Saving { phase: SavePhase::Stopped, message: why.into(), ..saving }
    }

    fn on_device(&self) -> SavedHere {
        let rests = |wish: &Wish| {
            let planned = self.jobs.get(&wish.key()).is_some_and(Job::waits_for_its_day);
            planned || !self.apart && self.list.held_for_another(wish.key())
        };
        let waits = self.list.line.iter().filter(|wish| wish.failed.is_empty() && !rests(wish));
        SavedHere {
            saved: self.list.episodes.iter().map(Stored::key).collect(),
            saving: waits.map(Wish::key).collect(),
        }
    }

    fn held(&self, key: Key) -> Option<Held> {
        let stored = self.list.find(key)?.clone();
        let about = self.list.shows.get(&key.0).cloned().unwrap_or_default();
        let (run, gap) = self.list.unbroken(key);
        let episode = |one: &&Stored| Episode {
            anime_id: one.show,
            ep_key: one.episode.to_string(),
            number: one.episode,
            display: one.shown,
            title_en: Some(one.name.clone()).filter(|name| !name.is_empty()),
            spoiler: one.spoiler,
            watched: self.seen(one).0,
            on_disk: true,
            ..Episode::default()
        };
        let items: Vec<Episode> = run.iter().map(episode).collect();
        let facts = Facts {
            id: key.0,
            format: if about.film { "MOVIE".into() } else { String::new() },
            status: about.status,
            episodes: Some(about.total).filter(|total| *total > 0),
            cover: about.cover,
            ..Facts::default()
        };
        Some(Held {
            path: self.shelf.path(&stored.file()),
            start_at: self.list.resume(&stored),
            gap: gap.and_then(|next| saved_gap(key.1, next)),
            page: Arc::new(Page { id: key.0, title: about.title, facts, ..Page::default() }),
            list: Arc::new(Episodes { count: items.len() as i64, items, ..Episodes::default() }),
            prefs: Arc::new(Prefs { effective: about.prefs, ..Prefs::default() }),
            skips: Arc::new(Skips { ranges: stored.skips(), ..Skips::default() }),
            made: stored.smaller().then(|| Arc::new(made_of(&stored, |name| self.shelf.path(name)))),
            fonts: stored.fonts.then(|| self.shelf.path(&stored.side(FONTS))),
            stored,
        })
    }

    fn opened(&mut self, list: List, cx: &mut Context<Self>) {
        let begun = std::mem::replace(&mut self.list, list);
        let marked = self.list.belongs(&begun.pc);
        let changed = marked || begun != List { pc: begun.pc.clone(), ..List::default() };
        self.list.join(begun);
        self.loaded = true;
        self.jobs = self.list.line.iter().map(|wish| (wish.key(), Job::new(wish))).collect();
        if changed {
            self.keep(cx);
        }
        cx.notify();
        self.learn_pc(cx);
        self.pump(cx);
    }

    fn learn_pc(&mut self, cx: &mut Context<Self>) {
        if self.known || self.apart || self.reach != Reach::Fine {
            return;
        }
        let yoru = self.yoru.clone();
        self.learning = cx.spawn(async move |saved, cx| {
            loop {
                let yoru = yoru.clone();
                let told = cx.background_spawn(async move { yoru.push_key() }).await;
                if !saved.update(cx, |saved, cx| saved.pc_told(told, cx)).unwrap_or(false) {
                    return;
                }
                cx.background_executor().timer(Duration::from_millis(NETWORK_AGAIN as u64)).await;
            }
        });
    }

    fn pc_told(&mut self, told: Reply<String>, cx: &mut Context<Self>) -> bool {
        match told {
            Ok(id) => {
                self.list.belongs(&id);
                self.keep(cx);
                cx.background_spawn(async move {
                    if let Err(error) = pc::learned(&id) {
                        eprintln!("the connection to the PC: {error}");
                    }
                })
                .detach();
            }
            Err(fault) if fault.nobody_there() => return true,
            Err(Fault { trouble: Trouble::Cut | Trouble::NotPaired | Trouble::NotApproved, .. }) => return true,
            Err(fault) => eprintln!("the PC has no name of its own: {fault}"),
        }
        self.known = true;
        self.send(cx);
        self.pump(cx);
        false
    }

    fn reach_changed(&mut self, reach: Reach, cx: &mut Context<Self>) {
        if self.reach == reach {
            return;
        }
        self.reach = reach;
        if self.reach == Reach::Fine {
            let stopped = |job: &&mut Job| job.saving.phase == SavePhase::Stopped && !job.waits_for_its_day();
            for job in self.jobs.values_mut().filter(stopped) {
                job.again_at = 0;
            }
            self.learn_pc(cx);
            self.send(cx);
        }
        cx.notify();
        self.pump(cx);
    }

    fn wish(&mut self, key: Key, title: &str, quality: &str) {
        if self.list.wish(key, title, quality)
            && let Some(wish) = self.list.line.iter().find(|wish| wish.key() == key)
        {
            self.jobs.insert(key, Job::new(wish));
        }
    }

    fn keep(&mut self, cx: &mut Context<Self>) {
        cx.notify();
        if !self.loaded {
            return;
        }
        self.shelf.keep(self.list.clone());
        let shelf = self.shelf.clone();
        let wrote = cx.background_spawn(async move { shelf.write() });
        cx.spawn(async move |saved, cx| {
            let wrote = wrote.await;
            let _ = saved.update(cx, |saved, cx| {
                if let Err(error) = &wrote
                    && !saved.warned
                {
                    eprintln!("the list of saved episodes: {error}");
                    undo::warn(NOT_KEPT, None, cx);
                }
                saved.warned = wrote.is_err();
            });
        })
        .detach();
    }

    fn forget_file(&self, one: Stored, cx: &mut Context<Self>) {
        let shelf = self.shelf.clone();
        cx.spawn(async move |saved, cx| {
            cx.background_executor().timer(KEEP_FILE).await;
            let back = saved.update(cx, |saved, _| saved.list.find(one.key()).is_some_and(|own| own.made == one.made));
            if !back.unwrap_or(true) {
                cx.background_executor().spawn(async move { shelf.forget(&one) }).await;
            }
        })
        .detach();
    }

    fn drop_file(&self, one: &Stored, cx: &mut Context<Self>) {
        let (shelf, one) = (self.shelf.clone(), one.clone());
        cx.background_spawn(async move { shelf.forget(&one) }).detach();
    }

    fn pump(&mut self, cx: &mut Context<Self>) {
        if !self.loaded || self.apart {
            return;
        }
        let now = now_millis();
        self.leave_stalled(now, cx);
        let fine = self.known && self.reach == Reach::Fine;
        if fine && self.running.is_none() {
            self.begin_next(now, cx);
        }
        let mut next: Option<i64> = None;
        let mut by = |at: i64| next = Some(next.map_or(at, |next| next.min(at)));
        if let Some(running) = &self.running {
            by(running.heard + STALLED);
        } else if fine {
            let goes_on = |(key, job): &(&Key, &Job)| !job.rests() && !self.list.held_for_another(**key);
            self.jobs.iter().filter(goes_on).for_each(|(_, job)| by(job.again_at));
        }
        if fine && !self.sending && self.list.owes() {
            by(self.sent_at + SEND_AGAIN);
        }
        self.wake = match next {
            None => Task::ready(()),
            Some(at) => {
                let wait = Duration::from_millis((at - now).max(1000) as u64);
                cx.spawn(async move |saved, cx| {
                    cx.background_executor().timer(wait).await;
                    let _ = saved.update(cx, |saved, cx| {
                        if now_millis() - saved.sent_at >= SEND_AGAIN {
                            saved.send(cx);
                        }
                        saved.pump(cx);
                    });
                })
            }
        };
    }

    fn goes(&self, anywhere: bool) -> Option<Goes> {
        if self.apart {
            return None;
        }
        if let Some((key, job)) = self.running.as_ref().and_then(|own| self.jobs.get_key_value(&own.key)) {
            let title = self.list.line.iter().find(|wish| wish.key() == *key).map(|wish| wish.title.as_str());
            let words = format!("{} · Ep {}", title.unwrap_or("Episode").replace('\n', " "), key.1);
            let share = if job.saving.phase == SavePhase::Saving { job.saving.share() * 100. } else { 0. };
            return Some(Goes::Saving { words, percent: share.clamp(0., 100.) as u8, anywhere });
        }
        let goes_on = |job: &Job| !job.rests() && !job.waits_for_its_day() && job.saving.message != WAITS_TO_AIR;
        let ours = self.jobs.iter().filter(|(key, job)| goes_on(job) && !self.list.held_for_another(**key));
        let mut going = ours.map(|(_, job)| job).peekable();
        going.peek()?;
        let wifi = going.all(|job| job.saving.message == WAITS_FOR_WIFI);
        Some(if wifi { Goes::ForWifi } else { Goes::Looking { anywhere } })
    }

    fn leave_stalled(&mut self, now: i64, cx: &mut Context<Self>) {
        let Some(key) = self.running.as_ref().filter(|own| now - own.heard >= STALLED).map(|own| own.key) else {
            return;
        };
        let Some(job) = self.jobs.get_mut(&key).filter(|job| job.saving.phase == SavePhase::Saving) else { return };
        job.rest(SavePhase::Stopped, OUT_OF_REACH, now + NETWORK_AGAIN);
        if let Some(running) = self.running.take() {
            running.stop.store(true, Ordering::Release);
        }
        store::try_again(cx);
        cx.notify();
    }

    fn begin_next(&mut self, now: i64, cx: &mut Context<Self>) {
        self.jobs.values_mut().filter(|job| job.again_at <= now).for_each(|job| job.later = false);
        let rested =
            |key: Key| self.jobs.get(&key).is_some_and(|job| job.again_at <= now) && !self.list.held_for_another(key);
        let due = self.list.line.iter().find(|wish| wish.failed.is_empty() && !wish.paused && rested(wish.key()));
        let Some(wish) = due.cloned() else { return };
        if waits_for_wifi(cx) {
            for job in self.jobs.values_mut().filter(|job| !job.rests() && job.again_at <= now) {
                job.rest(SavePhase::Stopped, WAITS_FOR_WIFI, now + NETWORK_AGAIN);
            }
            return cx.notify();
        }
        let (key, stop) = (wish.key(), Arc::new(AtomicBool::new(false)));
        self.turn += 1;
        let turn = self.turn;
        let folder = self.shelf.folder.clone();
        let order = Order { yoru: self.yoru.clone(), folder, wish, made: now, stop: stop.clone() };
        let (tell, mut told) = unbounded();
        let work = move || fetch::run(&order, &|news| drop(tell.unbounded_send(news)));
        if let Err(error) = std::thread::Builder::new().name("saving an episode".into()).spawn(work) {
            eprintln!("no thread for saving an episode: {error}");
            if let Some(job) = self.jobs.get_mut(&key) {
                job.again_at = now + NETWORK_AGAIN;
            }
            return;
        }
        self.running = Some(Running { key, turn, stop, heard: now, begun: now, from: None });
        cx.spawn(async move |saved, cx| {
            while let Some(news) = told.next().await {
                if saved.update(cx, |saved, cx| saved.hear(turn, news, cx)).is_err() {
                    return;
                }
            }
        })
        .detach();
    }

    fn hear(&mut self, turn: u64, news: News, cx: &mut Context<Self>) {
        let now = now_millis();
        let Some(running) = self.running.as_mut().filter(|running| running.turn == turn) else {
            if let News::Ended(Ok(End::Saved(saved))) = &news {
                self.drop_file(&saved.0, cx);
            }
            return;
        };
        running.heard = now;
        let key = running.key;
        match &news {
            News::Saving(_) => (running.begun, running.from) = (now, None),
            News::Arrived(bytes) | News::Joined { bytes, .. } if running.from.is_none() => {
                (running.begun, running.from) = (now, Some(*bytes));
            }
            _ => {}
        }
        let (passed, from) = ((now - running.begun).max(1), running.from.unwrap_or_default());
        if let News::Ended(end) = news {
            self.running = None;
            self.ended(key, end, now, cx);
            cx.notify();
            return self.pump(cx);
        }
        let Some(job) = self.jobs.get_mut(&key) else { return };
        if matches!(news, News::Arrived(_) | News::Joined { .. }) && waits_for_wifi(cx) {
            job.rest(SavePhase::Stopped, WAITS_FOR_WIFI, now + NETWORK_AGAIN);
            if let Some(running) = self.running.take() {
                running.stop.store(true, Ordering::Release);
            }
            cx.notify();
            return self.pump(cx);
        }
        let saving = &mut job.saving;
        match news {
            News::Preparing => {
                (saving.phase, saving.percent) = (SavePhase::Preparing, None);
                saving.message.clear();
            }
            News::Saving(total) => (saving.phase, saving.total) = (SavePhase::Saving, total.max(0)),
            News::Arrived(bytes) => {
                (saving.done, saving.bytes) = (bytes, bytes);
                saving.total = if saving.total > 0 { saving.total.max(bytes) } else { 0 };
                saving.rate = (bytes - from).max(0) as f64 * 1000. / passed as f64;
            }
            News::Joined { done, bytes } => {
                (saving.done, saving.bytes) = (done, bytes);
                saving.rate = (bytes - from).max(0) as f64 * 1000. / passed as f64;
            }
            News::Finishing => saving.finishing = true,
            News::Ended(_) => {}
        }
        cx.notify();
    }

    fn ended(&mut self, key: Key, end: Reply<End>, now: i64, cx: &mut Context<Self>) {
        match end {
            Ok(End::Saved(saved)) => {
                let (stored, about) = *saved;
                self.jobs.remove(&key);
                if let Some(old) = self.list.put(stored, about) {
                    self.drop_file(&old, cx);
                }
                self.keep(cx);
            }
            Ok(End::Waits { message, percent, unaired, asked }) => {
                let waiting = self.list.line.iter().filter(|wish| wish.failed.is_empty()).count();
                if let Some(job) = self.jobs.get_mut(&key) {
                    job.rest(SavePhase::Waiting, &message, now + ask_pc_again_after(waiting, unaired));
                    (job.saving.percent, job.tries) = (percent, 0);
                }
                let unasked = |wish: &&mut Wish| asked && wish.key() == key && !wish.asked;
                if let Some(wish) = self.list.line.iter_mut().find(unasked) {
                    wish.asked = true;
                    self.keep(cx);
                }
            }
            Ok(End::Planned(at)) => {
                if let Some(wish) = self.list.line.iter_mut().find(|wish| wish.key() == key) {
                    wish.after = at;
                    let mut job = Job::new(wish);
                    if at < now + PLAN_AGAIN {
                        job.rest(SavePhase::Waiting, "", now + PLAN_AGAIN);
                        job.later = false;
                    }
                    self.jobs.insert(key, job);
                }
                self.keep(cx);
            }
            Ok(End::Unplanned) => {
                let Some(at) = self.list.line.iter().position(|wish| wish.key() == key) else { return };
                let title = self.list.line.remove(at).title;
                self.jobs.remove(&key);
                self.keep(cx);
                undo::say(format!("{title} isn't scheduled any more, so it isn't saved to this device"), cx);
            }
            Ok(End::Never(words)) => self.fail(key, words, cx),
            Err(fault) => self.failed(key, &fault, now, cx),
        }
    }

    fn failed(&mut self, key: Key, fault: &Fault, now: i64, cx: &mut Context<Self>) {
        let Some(job) = self.jobs.get_mut(&key) else { return };
        match fault.trouble {
            Trouble::Unreachable | Trouble::Cut => {
                job.rest(SavePhase::Stopped, OUT_OF_REACH, now + NETWORK_AGAIN);
                store::try_again(cx);
            }
            Trouble::NotPaired | Trouble::NotApproved => {
                job.rest(SavePhase::Stopped, LET_IN, now + LET_IN_AGAIN);
                store::try_again(cx);
            }
            _ if fault.no_room_here() => self.fail(key, NO_ROOM.into(), cx),
            _ => match start_again_after(job.tries) {
                Some(wait) => {
                    job.tries += 1;
                    job.rest(SavePhase::Stopped, AGAIN, now + wait);
                }
                None => self.fail(key, fault.words.clone(), cx),
            },
        }
    }

    fn fail(&mut self, key: Key, words: String, cx: &mut Context<Self>) {
        if let Some(job) = self.jobs.get_mut(&key) {
            job.rest(SavePhase::Failed, &words, 0);
        }
        if let Some(wish) = self.list.line.iter_mut().find(|wish| wish.key() == key) {
            wish.failed = words;
        }
        self.keep(cx);
    }

    fn send(&mut self, cx: &mut Context<Self>) {
        if !self.loaded || !self.known || self.apart || self.sending || self.reach != Reach::Fine {
            return;
        }
        let items = self.list.unsent();
        if items.is_empty() {
            return;
        }
        (self.sending, self.sent_at) = (true, now_millis());
        let own = [Topic::Show, Topic::Episodes];
        let old = items.iter().fold(Stale::after_list_change(), |old, item| old.and(Stale::show(item.anime_id, &own)));
        let asked = items.clone();
        let (good, bad) = (cx.weak_entity(), cx.weak_entity());
        Change::new(move |yoru| yoru.catch_up(&asked))
            .in_line("saved places")
            .makes_old(old)
            .then(move |told, cx| {
                good.update(cx, |saved, cx| saved.sent(&items, &told.failed, cx)).ok();
            })
            .otherwise(move |_, cx| {
                bad.update(cx, |saved, cx| {
                    saved.sending = false;
                    saved.pump(cx);
                })
                .ok();
            })
            .send(cx);
    }

    fn sent(&mut self, items: &[Offline], failed: &[Offline], cx: &mut Context<Self>) {
        self.sending = false;
        self.list.sent(items, failed);
        self.keep(cx);
        self.pump(cx);
    }
}

#[cfg(test)]
mod tests {
    use gpui::TestAppContext;

    use super::list::About;
    use super::*;
    use crate::server::Place;

    #[gpui_kit::test]
    fn without_a_pc_the_saved_ones_stay_and_nothing_new_is_taken(cx: &mut TestAppContext) {
        let mut list = List::default();
        list.put(Stored { show: 7, episode: 1, shown: 1, ..Stored::default() }, About::default());
        assert!(list.wish((7, 2), "Show", ""));
        let saved = cx.new(|_| Saved {
            yoru: Client::new(Place::at("http://127.0.0.1:9")),
            apart: true,
            shelf: Arc::new(Shelf::new(std::env::temp_dir().join("yoru-saved-apart"))),
            list,
            loaded: true,
            reach: Reach::Fine,
            jobs: BTreeMap::new(),
            running: None,
            turn: 0,
            wake: Task::ready(()),
            sending: false,
            sent_at: 0,
            warned: false,
            known: true,
            learning: Task::ready(()),
        });
        cx.update(|cx| {
            cx.set_global(Here(saved.clone()));
            assert!(!takes_more(cx));
            save(7, "Show", &[3], cx);
            let here = on_device(cx).unwrap();
            assert_eq!((here.saved, here.saving), ([(7, 1)].into(), [(7, 2)].into()));
            saved.update(cx, |saved, cx| saved.pump(cx));
            assert!(saved.read(cx).running.is_none());
            let shown: Vec<Key> =
                saved.read(cx).groups().iter().flat_map(|group| &group.episodes).map(Stored::key).collect();
            assert_eq!(shown, [(7, 1)]);
            let waits: Vec<_> = saved.read(cx).savings().into_iter().map(|(_, one, _)| one).collect();
            assert_eq!(waits.len(), 1);
            assert_eq!((waits[0].phase, waits[0].message.as_str()), (SavePhase::Stopped, WAITS_FOR_PC));
        });
    }

    #[test]
    fn a_planned_episode_waits_for_its_day() {
        let after = now_millis() + 86_400_000;
        let mut list = List::default();
        assert!(list.plan((7, 1), "Show", "", after));
        let job = Job::new(&list.line[0]);
        assert!(job.waits_for_its_day() && job.again_at == after && !job.rests());
        assert!(job.saving.message.starts_with("Starts tomorrow at "), "{}", job.saving.message);
        assert!(list.plan((7, 1), "Show", "", after + 1) && list.line.len() == 1);
        assert!(list.wish((7, 1), "Show", "") && list.line[0].after == 0);
        assert!(!list.plan((7, 1), "Show", "", after) && list.line[0].after == 0);
        assert!(!Job::new(&list.line[0]).waits_for_its_day());
        let past = Wish { after: 1, ..list.line[0].clone() };
        assert_eq!(Job::new(&past).saving.phase, SavePhase::Queued);
    }

    #[gpui_kit::test]
    fn the_phone_hears_what_is_being_saved(cx: &mut TestAppContext) {
        let wish = |episode, paused| Wish { show: 7, episode, title: "Frieren".into(), paused, ..Wish::default() };
        let saved = cx.new(|_| Saved {
            yoru: Client::new(Place::at("http://127.0.0.1:9")),
            apart: false,
            shelf: Arc::new(Shelf::new(std::env::temp_dir().join("yoru-saved-goes"))),
            list: List { line: vec![wish(1, false), wish(2, true)], ..List::default() },
            loaded: true,
            reach: Reach::Fine,
            jobs: BTreeMap::new(),
            running: None,
            turn: 0,
            wake: Task::ready(()),
            sending: false,
            sent_at: 0,
            warned: false,
            known: true,
            learning: Task::ready(()),
        });
        saved.update(cx, |saved, cx| {
            assert_eq!(saved.goes(false), None);
            saved.jobs.insert((7, 2), Job::new(&wish(2, true)));
            assert_eq!(saved.goes(false), None);
            saved.jobs.insert((7, 1), Job::new(&wish(1, false)));
            assert_eq!(saved.goes(true), Some(Goes::Looking { anywhere: true }));
            let job = saved.jobs.get_mut(&(7, 1)).unwrap();
            job.rest(SavePhase::Stopped, WAITS_FOR_WIFI, 0);
            assert_eq!(saved.goes(false), Some(Goes::ForWifi));
            let waits = |asked| End::Waits { message: WAITS_TO_AIR.into(), percent: None, unaired: true, asked };
            saved.ended((7, 1), Ok(waits(false)), 0, cx);
            assert_eq!((saved.goes(false), saved.list.line[0].asked), (None, false));
            assert_eq!(saved.jobs[&(7, 1)].again_at, 300_000);
            saved.ended((7, 1), Ok(waits(true)), 0, cx);
            assert!(saved.list.line[0].asked);
            let job = saved.jobs.get_mut(&(7, 1)).unwrap();
            (job.saving.phase, job.saving.done, job.saving.total) = (SavePhase::Saving, 1, 4);
            let stop = Arc::new(AtomicBool::new(false));
            saved.running = Some(Running { key: (7, 1), turn: 1, stop, heard: 0, begun: 0, from: None });
            let words = "Frieren · Ep 1".to_string();
            assert_eq!(saved.goes(false), Some(Goes::Saving { words, percent: 25, anywhere: false }));
        });
    }
}
