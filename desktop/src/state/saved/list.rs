use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};

use serde::{Deserialize, Serialize};

use crate::rules::storage::tidies_away;
use crate::rules::watching::{Kept, SavedCopy};
use crate::server::episodes::Skip;
use crate::server::watching::{At, Offline, SavedPlace};

const LIST: &str = "list.json";
const FRESH: &str = "list.new";
const BROKEN: &str = "list.broken";
const VIDEO: &str = ".video";
const PART: &str = ".part";
const WATCHED_AT: &str = "sync.progress_at";

pub const FONTS: i64 = 1;
pub const OWN: i64 = 2;
pub const FIRST_TITLE: i64 = 3;

pub type Key = (i64, i64);

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Span {
    pub kind: String,
    pub start: f64,
    pub end: f64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Title {
    pub index: i64,
    pub language: String,
    pub title: String,
    pub codec: String,
    pub default: bool,
    pub forced: bool,
    pub file: i64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Heard {
    pub index: i64,
    pub language: String,
    pub title: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Stored {
    pub show: i64,
    pub episode: i64,
    pub shown: i64,
    pub name: String,
    pub spoiler: bool,
    pub made: i64,
    pub bytes: i64,
    pub saved_at: i64,
    pub start_at: f64,
    pub release: String,
    pub source: String,
    pub info_hash: String,
    pub file_index: i64,
    pub skips: Vec<Span>,
    pub quality: String,
    pub for_subtitles: bool,
    pub for_size: bool,
    pub heard: Heard,
    pub titles: Vec<Title>,
    pub fonts: bool,
    pub own: String,
}

impl Stored {
    pub fn key(&self) -> Key {
        (self.show, self.episode)
    }

    pub fn file(&self) -> String {
        file_name(self.key(), self.made)
    }

    pub fn smaller(&self) -> bool {
        !self.quality.is_empty()
    }

    pub fn side(&self, number: i64) -> String {
        side_name(self.key(), self.made, number)
    }

    pub fn files(&self) -> Vec<String> {
        let fonts = self.fonts.then_some(FONTS);
        let own = (!self.own.is_empty()).then_some(OWN);
        let sides = fonts.into_iter().chain(own).chain(self.titles.iter().map(|title| title.file));
        std::iter::once(self.file()).chain(sides.map(|number| self.side(number))).collect()
    }

    pub fn skips(&self) -> Vec<Skip> {
        let skip = |span: &Span| Skip { kind: span.kind.clone(), start: span.start, end: span.end, ..Skip::default() };
        self.skips.iter().map(skip).collect()
    }

    pub fn set_skips(&mut self, ranges: &[Skip]) -> bool {
        let span = |skip: &Skip| Span { kind: skip.kind.clone(), start: skip.start, end: skip.end };
        let now: Vec<_> = ranges.iter().map(span).collect();
        let newer = now != self.skips;
        self.skips = now;
        newer
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct About {
    pub title: String,
    pub cover: String,
    pub film: bool,
    pub total: i64,
    pub status: String,
    pub prefs: BTreeMap<String, String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Wish {
    pub show: i64,
    pub episode: i64,
    pub title: String,
    pub asked: bool,
    pub paused: bool,
    pub failed: String,
    pub quality: String,
    pub after: i64,
    pub pc: String,
}

impl Wish {
    pub fn key(&self) -> Key {
        (self.show, self.episode)
    }

    pub fn planned(&self) -> bool {
        self.after != 0
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Spot {
    pub place: Offline,
    pub unsent: bool,
    pub pc: String,
}

impl Spot {
    fn key(&self) -> Key {
        (self.place.anime_id, self.place.episode)
    }

    fn kept(&self) -> Kept {
        Kept { place: self.place.clone(), unsent: self.unsent }
    }

    fn of(kept: Kept, pc: String) -> Self {
        Self { place: kept.place, unsent: kept.unsent, pc }
    }
}

pub struct Taken {
    pub one: Stored,
    pub about: About,
    spot: Option<Spot>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct List {
    pub shows: BTreeMap<i64, About>,
    pub episodes: Vec<Stored>,
    pub line: Vec<Wish>,
    pub places: Vec<Spot>,
    #[serde(skip)]
    pub pc: String,
}

impl List {
    fn is_ours(&self, pc: &str) -> bool {
        pc.is_empty() || pc == self.pc
    }

    pub fn belongs(&mut self, pc: &str) -> bool {
        self.pc = pc.into();
        let marks =
            self.line.iter_mut().map(|wish| &mut wish.pc).chain(self.places.iter_mut().map(|spot| &mut spot.pc));
        let bare = marks.filter(|mark| mark.is_empty() && !pc.is_empty());
        bare.map(|mark| mark.push_str(pc)).count() > 0
    }

    pub fn held_for_another(&self, key: Key) -> bool {
        self.line.iter().any(|wish| wish.key() == key && !self.is_ours(&wish.pc))
    }

    pub fn owes(&self) -> bool {
        self.places.iter().any(|spot| spot.unsent && self.is_ours(&spot.pc))
    }

    pub fn find(&self, key: Key) -> Option<&Stored> {
        self.episodes.iter().find(|one| one.key() == key)
    }

    fn spot(&self, key: Key) -> Option<&Spot> {
        self.places.iter().find(|spot| spot.key() == key)
    }

    fn set_spot(&mut self, spot: Spot) {
        match self.places.iter_mut().find(|own| own.key() == spot.key()) {
            Some(own) => *own = spot,
            None => self.places.push(spot),
        }
    }

    fn with_copy<T>(&self, one: &Stored, read: impl FnOnce(&SavedCopy) -> T) -> T {
        let skips = one.skips();
        let about = self.shows.get(&one.show);
        let watched_at = about.and_then(|about| about.prefs.get(WATCHED_AT)).map_or("", String::as_str);
        read(&SavedCopy { start_at: one.start_at, saved_at: one.saved_at, watched_at, skips: &skips })
    }

    pub fn resume(&self, one: &Stored) -> f64 {
        self.resume_after(one, None, 0)
    }

    pub fn resume_after(&self, one: &Stored, there: Option<&SavedPlace>, answered: i64) -> f64 {
        let kept = self.spot(one.key()).map(|spot| &spot.place);
        self.with_copy(one, |copy| copy.resume(kept, there, answered))
    }

    pub fn seen(&self, one: &Stored) -> (bool, f64) {
        let since = |place: &&Offline| place.duration > 0. && place.at >= one.saved_at;
        let Some(place) = self.spot(one.key()).map(|spot| &spot.place).filter(since) else { return (false, 0.) };
        let finished = self.with_copy(one, |copy| copy.finished(place.position, place.duration));
        (finished, (place.position / place.duration).clamp(0., 1.))
    }

    pub fn watched(&mut self, at: &At, now: i64) {
        let key = (at.anime_id, at.episode);
        let skips = self.find(key).map(Stored::skips).unwrap_or_default();
        let before = self.spot(key).map(Spot::kept).unwrap_or_default();
        let pc = self.pc_of_place(key);
        self.set_spot(Spot::of(before.add(at, &skips, now), pc));
    }

    fn pc_of_place(&self, key: Key) -> String {
        let unsent = self.spot(key).filter(|spot| spot.unsent && !spot.pc.is_empty());
        unsent.map_or_else(|| self.pc.clone(), |spot| spot.pc.clone())
    }

    pub fn moved_online(&mut self, at: &At, now: i64) -> bool {
        let key = (at.anime_id, at.episode);
        if self.find(key).is_none() || at.duration <= 0. {
            return false;
        }
        let before = self.spot(key).map(Spot::kept).unwrap_or_default();
        let place = Offline { position: at.position, ..before.finished_online(at, now).place };
        let pc = self.pc_of_place(key);
        self.set_spot(Spot { place, unsent: before.unsent, pc });
        true
    }

    pub fn unsent(&self) -> Vec<Offline> {
        let owed = self.places.iter().filter(|spot| spot.unsent && self.is_ours(&spot.pc));
        owed.map(|spot| spot.place.clone()).collect()
    }

    pub fn sent(&mut self, items: &[Offline], failed: &[Offline]) {
        let key = |place: &Offline| (place.anime_id, place.episode);
        for item in items.iter().filter(|item| failed.iter().all(|one| key(one) != key(item))) {
            if let Some(spot) = self.places.iter_mut().find(|spot| spot.key() == key(item)) {
                *spot = Spot::of(spot.kept().sent(item), std::mem::take(&mut spot.pc));
            }
        }
        self.tidy();
    }

    pub fn put(&mut self, one: Stored, about: About) -> Option<Stored> {
        self.shows.insert(one.show, about);
        self.line.retain(|wish| wish.key() != one.key());
        let at = self.episodes.iter().position(|own| own.key() == one.key());
        let old = at.map(|at| self.episodes.remove(at));
        self.episodes.push(one);
        self.episodes.sort_by_key(Stored::key);
        old
    }

    pub fn take(&mut self, key: Key) -> Option<Taken> {
        let at = self.episodes.iter().position(|one| one.key() == key)?;
        let one = self.episodes.remove(at);
        let about = self.shows.get(&one.show).cloned().unwrap_or_default();
        let spot = self.spot(key).cloned();
        self.tidy();
        Some(Taken { one, about, spot })
    }

    pub fn put_back(&mut self, taken: Taken) {
        let key = taken.one.key();
        if self.find(key).is_some() {
            return;
        }
        self.put(taken.one, taken.about);
        if self.spot(key).is_none()
            && let Some(spot) = taken.spot
        {
            self.set_spot(spot);
        }
    }

    pub fn finished(&self) -> Vec<&Stored> {
        self.episodes.iter().filter(|one| self.seen(one).0).collect()
    }

    pub fn old(&self, now: i64) -> Vec<Key> {
        let at = |key: Key| self.spot(key).map_or(now, |spot| spot.place.at);
        let keys = self.finished().into_iter().map(Stored::key);
        keys.filter(|key| tidies_away(true, at(*key), now)).collect()
    }

    fn tidy(&mut self) {
        let (episodes, shows) = (&self.episodes, &mut self.shows);
        shows.retain(|show, _| episodes.iter().any(|one| one.show == *show));
        self.places.retain(|spot| spot.unsent || episodes.iter().any(|one| one.key() == spot.key()));
    }

    pub fn wish(&mut self, key: Key, title: &str, quality: &str) -> bool {
        if self.find(key).is_some() {
            return false;
        }
        let (title, quality, pc) = (title.into(), quality.into(), self.pc.clone());
        let fresh = Wish { show: key.0, episode: key.1, title, quality, pc, ..Wish::default() };
        let held = self.held_for_another(key);
        match self.line.iter_mut().find(|wish| wish.key() == key) {
            Some(wish) if wish.failed.is_empty() && !held => {
                let planned = std::mem::take(&mut wish.after) != 0;
                return std::mem::take(&mut wish.paused) || planned;
            }
            Some(wish) => *wish = fresh,
            None => self.line.push(fresh),
        }
        true
    }

    pub fn plan(&mut self, key: Key, title: &str, quality: &str, after: i64) -> bool {
        let busy = self.line.iter().any(|wish| wish.key() == key && wish.failed.is_empty() && !wish.planned());
        if busy && !self.held_for_another(key) || self.find(key).is_some() {
            return false;
        }
        self.wish(key, title, quality);
        self.line.iter_mut().filter(|wish| wish.key() == key).for_each(|wish| wish.after = after);
        true
    }

    pub fn join(&mut self, begun: Self) {
        for wish in begun.line {
            match wish.after {
                0 => self.wish(wish.key(), &wish.title, &wish.quality),
                after => self.plan(wish.key(), &wish.title, &wish.quality, after),
            };
        }
        for spot in begun.places {
            self.set_spot(spot);
        }
    }

    pub fn title(&self, show: i64) -> String {
        let saved = self.shows.get(&show).map(|about| about.title.clone());
        let waiting = || self.line.iter().find(|wish| wish.show == show).map(|wish| wish.title.clone());
        saved.or_else(waiting).unwrap_or_default()
    }

    pub fn unbroken(&self, key: Key) -> (Vec<&Stored>, Option<i64>) {
        let mut last = key.1;
        let mut gap = None;
        let mut run = Vec::new();
        for one in self.episodes.iter().filter(|one| one.show == key.0) {
            if one.episode > key.1 {
                if one.episode != last + 1 {
                    gap = (last == key.1).then_some(one.episode);
                    break;
                }
                last = one.episode;
            }
            run.push(one);
        }
        (run, gap)
    }
}

pub fn file_name(key: Key, made: i64) -> String {
    format!("{}-{}-{made}{VIDEO}", key.0, key.1)
}

pub fn side_name(key: Key, made: i64, number: i64) -> String {
    format!("{}.{number}", file_name(key, made))
}

pub fn steps_name(part: &str) -> String {
    format!("{}.0{PART}", part.strip_suffix(PART).unwrap_or(part))
}

pub fn part_name(key: Key, release: &[&str]) -> String {
    let bytes = release.iter().flat_map(|word| word.bytes().chain([0]));
    let tag = bytes.fold(0xcbf2_9ce4_8422_2325_u64, |tag, byte| (tag ^ u64::from(byte)).wrapping_mul(0x100_0000_01b3));
    format!("{}-{}-{tag}{VIDEO}{PART}", key.0, key.1)
}

fn part_of(name: &str, key: Key) -> bool {
    ours(name) && name.ends_with(PART) && name.starts_with(&format!("{}-{}-", key.0, key.1))
}

pub fn drop_parts(folder: &Path, key: Key, but: &[&str]) {
    let Ok(inside) = fs::read_dir(folder) else { return };
    for file in inside.flatten() {
        if file.file_name().to_str().is_some_and(|name| !but.contains(&name) && part_of(name, key))
            && let Err(error) = fs::remove_file(file.path())
        {
            eprintln!("removing half of a saved episode: {error}");
        }
    }
}

fn ours(name: &str) -> bool {
    let Some((stem, side)) = name.strip_suffix(PART).unwrap_or(name).split_once(VIDEO) else { return false };
    let number = |side: &str| !side.is_empty() && side.chars().all(|c| c.is_ascii_digit());
    let known = side.is_empty() || side.strip_prefix('.').is_some_and(number);
    known && !stem.is_empty() && stem.chars().all(|c| c.is_ascii_digit() || c == '-')
}

fn left_over<'a>(names: &'a [String], list: &List) -> Vec<&'a String> {
    let known: Vec<String> = list.episodes.iter().flat_map(Stored::files).collect();
    let goes_on = |name: &str| list.line.iter().any(|wish| part_of(name, wish.key()));
    names.iter().filter(|name| ours(name) && !known.contains(name) && !goes_on(name)).collect()
}

fn read_list(folder: &Path) -> io::Result<List> {
    serde_json::from_slice(&fs::read(folder.join(LIST))?).map_err(io::Error::other)
}

fn write_list(folder: &Path, list: &List) -> io::Result<()> {
    let bytes = serde_json::to_vec(list).map_err(io::Error::other)?;
    fs::create_dir_all(folder)?;
    let fresh = folder.join(FRESH);
    let mut file = File::create(&fresh)?;
    file.write_all(&bytes)?;
    file.sync_all()?;
    drop(file);
    fs::rename(fresh, folder.join(LIST))
}

fn locked<T>(lock: &Mutex<T>) -> MutexGuard<'_, T> {
    lock.lock().unwrap_or_else(PoisonError::into_inner)
}

pub struct Shelf {
    pub folder: PathBuf,
    next: Mutex<Option<List>>,
    writing: Mutex<()>,
}

impl Shelf {
    pub fn new(folder: PathBuf) -> Self {
        Self { folder, next: Mutex::new(None), writing: Mutex::new(()) }
    }

    pub fn open(&self) -> List {
        let list = match read_list(&self.folder) {
            Ok(list) => list,
            Err(error) => {
                if error.kind() != io::ErrorKind::NotFound {
                    eprintln!("the list of saved episodes: {error}");
                    if let Err(error) = fs::rename(self.path(LIST), self.path(BROKEN)) {
                        eprintln!("setting the list of saved episodes aside: {error}");
                    }
                }
                return List::default();
            }
        };
        let Ok(inside) = fs::read_dir(&self.folder) else { return list };
        let names: Vec<String> = inside.flatten().filter_map(|file| file.file_name().into_string().ok()).collect();
        let unsure = names.iter().any(|name| name == BROKEN);
        for name in left_over(&names, &list).into_iter().filter(|_| !unsure) {
            self.remove(name);
        }
        let there = |one: &Stored| names.contains(&one.file());
        let mut list = list;
        list.episodes.retain(there);
        for one in &mut list.episodes {
            let (key, made) = (one.key(), one.made);
            let side = |number: i64| names.contains(&side_name(key, made, number));
            one.titles.retain(|title| side(title.file));
            one.fonts &= side(FONTS);
            if !side(OWN) {
                one.own.clear();
            }
        }
        list.tidy();
        list
    }

    pub fn keep(&self, list: List) {
        *locked(&self.next) = Some(list);
    }

    pub fn write(&self) -> io::Result<()> {
        let _turn = locked(&self.writing);
        let Some(list) = locked(&self.next).take() else { return Ok(()) };
        let wrote = write_list(&self.folder, &list);
        if wrote.is_err() {
            locked(&self.next).get_or_insert(list);
        }
        wrote
    }

    pub fn path(&self, name: &str) -> PathBuf {
        self.folder.join(name)
    }

    pub fn forget(&self, one: &Stored) {
        for name in one.files() {
            self.remove(&name);
        }
    }

    fn remove(&self, name: &str) {
        if let Err(error) = fs::remove_file(self.path(name))
            && error.kind() != io::ErrorKind::NotFound
        {
            eprintln!("removing a saved episode: {error}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Self {
            let path = std::env::temp_dir().join(format!("yoru-saved-{name}-{}", std::process::id()));
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn stored(show: i64, episode: i64) -> Stored {
        Stored { show, episode, shown: episode, made: 5, saved_at: 100, start_at: 30., ..Stored::default() }
    }

    fn holding(episodes: &[i64]) -> List {
        let mut list = List::default();
        for episode in episodes {
            list.put(stored(7, *episode), About { title: "Show".into(), ..About::default() });
        }
        list
    }

    fn at(episode: i64, position: f64, played: f64) -> At {
        At { anime_id: 7, episode, position, duration: 1000., played, ..At::default() }
    }

    #[test]
    fn the_list_is_read_back_as_it_was_written() {
        let folder = Folder::new("list");
        let shelf = Shelf::new(folder.0.clone());
        assert_eq!(shelf.open(), List::default());
        let mut list = holding(&[1, 2]);
        list.shows.get_mut(&7).unwrap().prefs.insert(WATCHED_AT.into(), "0.9".into());
        list.wish((-4, 3), "Waiting", "720");
        list.watched(&at(2, 400., 20.), 200);
        for one in &list.episodes {
            fs::write(shelf.path(&one.file()), b"video").unwrap();
        }
        shelf.keep(list.clone());
        shelf.write().unwrap();
        assert_eq!(shelf.open(), list);
        assert!(!shelf.path(FRESH).exists());
    }

    #[test]
    fn half_files_go_and_other_files_stay() {
        let folder = Folder::new("tidy");
        let shelf = Shelf::new(folder.0.clone());
        let list = holding(&[1, 2]);
        let whole = list.episodes[0].file();
        let names = [whole.as_str(), "7-9-5.video.part", "7-8-5.video", "holiday.video", "notes.txt"];
        for name in names {
            fs::write(shelf.path(name), b"x").unwrap();
        }
        shelf.keep(list);
        shelf.write().unwrap();
        let read = shelf.open();
        assert_eq!(read.episodes.iter().map(Stored::key).collect::<Vec<_>>(), [(7, 1)]);
        assert_eq!(names.map(|name| shelf.path(name).exists()), [true, false, false, true, true]);
    }

    #[test]
    fn half_a_file_stays_while_its_episode_is_in_line() {
        let folder = Folder::new("half");
        let shelf = Shelf::new(folder.0.clone());
        let (own, other) = (part_name((7, 1), &["nyaa", "a"]), part_name((7, 1), &["nyaa", "b"]));
        let far = part_name((7, 11), &["nyaa", "a"]);
        assert_eq!(own, part_name((7, 1), &["nyaa", "a"]));
        assert_ne!(part_name((7, 1), &["a", "b"]), part_name((7, 1), &["ab", ""]));
        for name in [&own, &other, &far] {
            fs::write(shelf.path(name), b"x").unwrap();
        }
        let mut list = List::default();
        list.wish((7, 1), "Show", "");
        shelf.keep(list);
        shelf.write().unwrap();
        shelf.open();
        assert_eq!([&own, &other, &far].map(|name| shelf.path(name).exists()), [true, true, false]);
        fs::write(shelf.path(&steps_name(&own)), b"1\n").unwrap();
        drop_parts(&folder.0, (7, 1), &[&own, &steps_name(&own)]);
        let there = [&own, &steps_name(&own), &other].map(|name| shelf.path(name).exists());
        assert_eq!(there, [true, true, false]);
        drop_parts(&folder.0, (7, 1), &[]);
        assert!(!shelf.path(&own).exists() && !shelf.path(&steps_name(&own)).exists());
    }

    #[test]
    fn subtitles_beside_the_video_stay_and_go_with_their_episode() {
        let folder = Folder::new("sides");
        let shelf = Shelf::new(folder.0.clone());
        let title = |file| Title { index: file, file, ..Title::default() };
        let sided = Stored {
            quality: "720".into(),
            titles: vec![title(3), title(4)],
            fonts: true,
            own: "mine.ass".into(),
            ..stored(7, 1)
        };
        let mut list = List::default();
        list.put(sided.clone(), About::default());
        let names = sided.files();
        assert_eq!(names, ["7-1-5.video", "7-1-5.video.1", "7-1-5.video.2", "7-1-5.video.3", "7-1-5.video.4"]);
        for name in names.iter().map(String::as_str).chain(["7-1-4.video.3", "7-1-5.video.9", "7-1-5.video.x"]) {
            fs::write(shelf.path(name), b"x").unwrap();
        }
        fs::remove_file(shelf.path("7-1-5.video.4")).unwrap();
        shelf.keep(list);
        shelf.write().unwrap();
        let read = shelf.open();
        assert_eq!(read.episodes[0], Stored { titles: vec![title(3)], ..sided });
        let there = ["7-1-4.video.3", "7-1-5.video.9", "7-1-5.video.x"].map(|name| shelf.path(name).exists());
        assert_eq!(there, [false, false, true]);
        shelf.forget(&read.episodes[0]);
        assert!(names.iter().all(|name| !shelf.path(name).exists()));
    }

    #[test]
    fn a_waiting_episode_keeps_the_quality_it_was_asked_in() {
        let mut list = List::default();
        list.wish((7, 1), "Show", "720");
        list.line[0].paused = true;
        assert!(list.wish((7, 1), "Show", "") && list.line[0].quality == "720");
        list.line[0].failed = "No".into();
        assert!(list.wish((7, 1), "Show", "") && list.line[0].quality.is_empty());
    }

    #[test]
    fn saving_a_paused_episode_again_carries_on() {
        let mut list = List::default();
        list.wish((7, 2), "Show", "");
        list.line[0].paused = true;
        assert!(list.wish((7, 2), "Show", "") && !list.line[0].paused && !list.wish((7, 2), "Show", ""));
    }

    #[test]
    fn a_finished_episode_is_old_a_day_later() {
        const DAY: i64 = 86_400_000;
        let mut list = holding(&[1, 2]);
        list.watched(&at(1, 990., 900.), 200);
        list.watched(&at(2, 400., 300.), 200);
        assert_eq!(list.finished().into_iter().map(Stored::key).collect::<Vec<_>>(), [(7, 1)]);
        assert!(list.old(DAY).is_empty());
        assert_eq!(list.old(DAY + 200), [(7, 1)]);
    }

    #[test]
    fn taking_it_back_keeps_the_place() {
        let mut list = holding(&[1]);
        list.watched(&at(1, 400., 30.), 200);
        let items = list.unsent();
        list.sent(&items, &[]);
        let before = list.clone();
        let taken = list.take((7, 1)).unwrap();
        assert!(list.episodes.is_empty() && list.places.is_empty());
        list.put_back(taken);
        assert_eq!(list, before);
    }

    #[test]
    fn a_broken_list_removes_nothing() {
        let folder = Folder::new("broken");
        let shelf = Shelf::new(folder.0.clone());
        fs::write(shelf.path(LIST), b"{oops").unwrap();
        fs::write(shelf.path("7-1-5.video"), b"x").unwrap();
        assert_eq!(shelf.open(), List::default());
        assert!(shelf.path("7-1-5.video").exists());
        shelf.keep(List::default());
        shelf.write().unwrap();
        shelf.open();
        assert!(shelf.path("7-1-5.video").exists());
    }

    #[test]
    fn a_list_that_was_not_written_is_written_later() {
        let folder = Folder::new("unwritten");
        let shelf = Shelf::new(folder.0.join("sub"));
        fs::write(&shelf.folder, b"in the way").unwrap();
        shelf.keep(holding(&[1]));
        assert!(shelf.write().is_err());
        fs::remove_file(&shelf.folder).unwrap();
        shelf.write().unwrap();
        assert_eq!(read_list(&shelf.folder).unwrap().episodes.len(), 1);
    }

    #[test]
    fn a_place_kept_here_is_sent_once() {
        let mut list = holding(&[1]);
        assert_eq!(list.resume(&list.episodes[0]), 30.);
        list.watched(&at(1, 300., 20.), 200);
        list.watched(&at(1, 400., 30.), 210);
        assert_eq!((list.resume(&list.episodes[0]), list.unsent()[0].played), (400., 50.));
        let items = list.unsent();
        list.sent(&items, &items);
        assert_eq!(list.unsent().len(), 1);
        list.sent(&items, &[]);
        assert!(list.unsent().is_empty());
        assert_eq!(list.resume(&list.episodes[0]), 400.);
        assert!(list.moved_online(&at(1, 950., 0.), 300) && list.unsent().is_empty());
        assert_eq!((list.seen(&list.episodes[0]).0, list.resume(&list.episodes[0])), (true, 0.));
        assert!(!list.moved_online(&at(2, 950., 0.), 300));
    }

    #[test]
    fn a_newer_place_on_the_pc_wins() {
        let mut list = holding(&[1]);
        list.watched(&at(1, 300., 20.), 2000);
        let there = SavedPlace { position: Some(700.), ago: 500 };
        let from = |list: &List, answered| list.resume_after(&list.episodes[0], Some(&there), answered);
        assert_eq!((from(&list, 2400), from(&list, 2600)), (300., 700.));
        assert_eq!(list.resume_after(&list.episodes[0], Some(&SavedPlace::default()), 9000), 300.);
        assert_eq!(list.resume(&list.episodes[0]), 300.);
    }

    #[test]
    fn an_unsent_place_outlives_its_episode() {
        let mut list = holding(&[1]);
        list.watched(&at(1, 300., 20.), 200);
        assert!(list.take((7, 1)).is_some() && list.shows.is_empty());
        let items = list.unsent();
        assert_eq!(items.len(), 1);
        list.sent(&items, &[]);
        assert!(list.places.is_empty());
    }

    #[test]
    fn another_pc_is_not_told_what_belongs_to_the_first() {
        let mut list = holding(&[1, 2]);
        list.watched(&at(1, 300., 20.), 200);
        list.wish((7, 5), "Show", "");
        list.belongs("first");
        list.wish((7, 6), "Show", "");
        assert!(list.owes() && !list.held_for_another((7, 5)) && !list.held_for_another((7, 6)));
        let text = serde_json::to_vec(&list).unwrap();
        let mut list: List = serde_json::from_slice(&text).unwrap();
        list.belongs("second");
        assert!(!list.owes() && list.held_for_another((7, 5)) && list.held_for_another((7, 6)));
        list.watched(&at(1, 400., 20.), 300);
        list.watched(&at(2, 400., 20.), 300);
        assert_eq!(list.unsent().iter().map(|place| place.episode).collect::<Vec<_>>(), [2]);
        assert!(list.wish((7, 5), "Show", "") && !list.held_for_another((7, 5)));
        list.belongs("first");
        assert_eq!(list.unsent().iter().map(|place| (place.episode, place.played)).collect::<Vec<_>>(), [(1, 40.)]);
        assert!(list.held_for_another((7, 5)) && !list.held_for_another((7, 6)));
    }

    #[test]
    fn an_episode_waits_in_line_once() {
        let mut list = holding(&[1]);
        assert!(!list.wish((7, 1), "Show", "") && list.wish((7, 2), "Show", "") && !list.wish((7, 2), "Show", ""));
        list.line[0].failed = "No room".into();
        assert!(list.wish((7, 2), "Show", "") && list.line[0].failed.is_empty());
        list.put(stored(7, 2), About::default());
        assert!(list.line.is_empty());
    }

    #[test]
    fn playing_on_stops_before_a_missing_episode() {
        let list = holding(&[1, 2, 3, 5]);
        let run = |episode| {
            let (run, gap) = list.unbroken((7, episode));
            (run.iter().map(|one| one.episode).collect::<Vec<_>>(), gap)
        };
        assert_eq!(run(1), (vec![1, 2, 3], None));
        assert_eq!(run(3), (vec![1, 2, 3], Some(5)));
        assert_eq!(run(5), (vec![1, 2, 3, 5], None));
    }

    #[test]
    fn file_names_are_made_from_numbers() {
        assert_eq!(file_name((-12, 3), 9), "-12-3-9.video");
        assert!(ours("-12-3-9.video") && ours("12-3-9.video.part"));
        assert!(ours("12-3-9.video.14") && ours("12-3-9.video.0.part"));
        assert!(!ours("12-3-9.video.") && !ours("12-3-9.video.ass") && !ours("12-3-9.video14"));
        assert!(!ours("../3.video") && !ours(".video") && !ours("list.json"));
    }
}
