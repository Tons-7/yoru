use std::fs::{self, File};
use std::io::{self, Read as _, Seek as _, SeekFrom, Write as _};
use std::path::{Path, PathBuf};
use std::time::Duration;

use super::fetch::{News, Order, release_words};
use super::list::{
    FIRST_TITLE, FONTS, Heard, Key, OWN, Span, Stored, Title, drop_parts, part_name, side_name, steps_name,
};
use crate::player::core::{converted, titles_from};
use crate::player::link;
use crate::server::episodes::Audio;
use crate::server::settings::Prefs;
use crate::server::stream::{Open, OwnSubtitle, Stream, Subtitle, Track};
use crate::server::watching::Session;
use crate::server::{Client, Fault, Reply, Trouble};
use crate::video::WithDub;
use crate::video::files::read;

const NO_CONVERTER: u16 = 503;
const BAD_FILE: u16 = 422;
const PIECE_WAIT: u64 = 80;
const TITLE_WAIT: u64 = 80;
const TITLE_TRIES: usize = 3;
const TITLE_AGAIN: Duration = Duration::from_secs(5);
const YOUR_FILE: &str = "Your file";
const SURELY_LARGER: f64 = 1.1;

pub enum Way {
    Copy(Box<Copied>),
    Waits,
    Original { for_subtitles: bool },
    NoConverter,
}

#[derive(Debug, Default)]
pub struct Copied {
    pub bytes: u64,
    pub heard: Heard,
    pub titles: Vec<Title>,
    pub fonts: bool,
    pub own: String,
    pub skips: Vec<Span>,
}

pub struct Sides<'a> {
    folder: &'a Path,
    key: Key,
    made: i64,
    wrote: Vec<PathBuf>,
    bytes: u64,
}

impl<'a> Sides<'a> {
    pub fn new(folder: &'a Path, key: Key, made: i64) -> Self {
        Self { folder, key, made, wrote: Vec::new(), bytes: 0 }
    }

    pub fn add(&mut self, number: i64, bytes: &[u8]) -> Reply<()> {
        let path = self.folder.join(side_name(self.key, self.made, number));
        self.wrote.push(path.clone());
        fs::write(path, bytes).map_err(|error| Fault::own_file(&error))?;
        self.bytes += bytes.len() as u64;
        Ok(())
    }

    pub fn add_own(&mut self, own: Option<&OwnSubtitle>) -> Reply<String> {
        let Some(own) = own else { return Ok(String::new()) };
        self.add(OWN, own.ass.as_bytes())?;
        Ok(if own.name.is_empty() { YOUR_FILE.into() } else { own.name.clone() })
    }

    pub fn keep(mut self) -> u64 {
        self.wrote.clear();
        self.bytes
    }
}

impl Drop for Sides<'_> {
    fn drop(&mut self) {
        for path in &self.wrote {
            let _ = fs::remove_file(path);
        }
    }
}

fn pieces(playlist: &str) -> Vec<&str> {
    let number =
        |name: &str| name.strip_suffix(".mp4").is_some_and(|stem| !stem.is_empty() && stem.parse::<u32>().is_ok());
    playlist.lines().map(str::trim).filter(|line| number(line)).collect()
}

fn is_whole(bytes: &[u8]) -> bool {
    let mut at = 0_usize;
    while at < bytes.len() {
        let word = |from: usize| bytes.get(from..from + 4)?.try_into().ok().map(u32::from_be_bytes);
        let size = match (word(at), word(at + 8), word(at + 12)) {
            (Some(1), Some(high), Some(low)) => u64::from(high) << 32 | u64::from(low),
            (Some(size), ..) => u64::from(size),
            _ => return false,
        };
        let Some(next) = usize::try_from(size).ok().filter(|size| *size >= 8).and_then(|size| at.checked_add(size))
        else {
            return false;
        };
        at = next;
    }
    at > 0 && at == bytes.len()
}

fn kept_ends(steps: &str, length: u64, most: usize) -> Vec<u64> {
    let mut ends: Vec<u64> = Vec::new();
    for line in steps.split_inclusive('\n').take(most) {
        let end = line.strip_suffix('\n').and_then(|line| line.parse().ok());
        match end.filter(|end| *end <= length && ends.last().is_none_or(|last| end > last)) {
            Some(end) => ends.push(end),
            None => break,
        }
    }
    ends
}

fn begins_with(part: &Path, first: &[u8]) -> bool {
    let mut had = vec![0; first.len()];
    File::open(part).and_then(|mut file| file.read_exact(&mut had)).is_ok() && had == first
}

struct Joined {
    file: File,
    steps: File,
    end: u64,
    done: usize,
}

impl Joined {
    fn open(part: &Path, steps: &Path, init: &[u8], most: usize) -> io::Result<Self> {
        let length = fs::metadata(part).map_or(0, |file| file.len());
        let told = fs::read_to_string(steps).unwrap_or_default();
        let ends = kept_ends(&told, length, most + 1);
        let first = init.len() as u64;
        let goes_on = ends.first() == Some(&first) && begins_with(part, init);
        let ends = if goes_on { ends } else { vec![first] };
        let end = ends.last().copied().unwrap_or(first);
        let mut log = File::create(steps)?;
        let mut file = File::options().write(true).create(true).truncate(!goes_on).open(part)?;
        if goes_on {
            file.set_len(end)?;
            file.seek(SeekFrom::Start(end))?;
        } else {
            file.write_all(init)?;
            file.sync_data()?;
        }
        log.write_all(ends.iter().map(|end| format!("{end}\n")).collect::<String>().as_bytes())?;
        Ok(Self { file, steps: log, end, done: ends.len() - 1 })
    }

    fn add(&mut self, piece: &[u8]) -> io::Result<()> {
        self.file.write_all(piece)?;
        self.file.sync_data()?;
        self.end += piece.len() as u64;
        self.done += 1;
        writeln!(self.steps, "{}", self.end)
    }
}

fn needs_original(made: &Stream, languages: &[String], with_dub: WithDub) -> bool {
    let text = made.subtitles.iter().any(|track| !track.pictures);
    let others = made.subtitles.iter().any(|track| track.pictures) || !made.unshown_subtitles.is_empty();
    !text && others || converted::best(made, languages, with_dub).is_some_and(|track| track.pictures)
}

fn no_smaller([done, all]: [usize; 2], bytes: u64, original: i64) -> bool {
    if original <= 0 || done * 4 < all {
        return false;
    }
    let (bytes, original) = (bytes as f64, original as f64);
    bytes >= original || bytes / done.max(1) as f64 * all as f64 >= original * SURELY_LARGER
}

fn heard(made: &Stream) -> Heard {
    let track = usize::try_from(made.audio_track).ok().and_then(|at| made.audio.get(at));
    track.map_or_else(Heard::default, |track| Heard {
        index: track.index,
        language: track.language.clone(),
        title: track.title.clone(),
    })
}

fn whole_piece(yoru: &Client, url: &str) -> Reply<Vec<u8>> {
    let bytes = yoru.within(PIECE_WAIT).raw(url)?.bytes;
    if is_whole(&bytes) { Ok(bytes) } else { Err(Fault::cut("half a piece of the video")) }
}

impl Order {
    pub(super) fn own_subtitle(&self) -> Reply<Option<OwnSubtitle>> {
        let (show, number) = self.wish.key();
        match self.yoru.own_subtitle(show, number) {
            Err(fault) if !fault.passes() => Ok(None),
            told => told,
        }
    }

    fn title(&self, url: &str) -> Reply<Option<Vec<u8>>> {
        let yoru = self.yoru.within(TITLE_WAIT);
        let mut tries = 1;
        loop {
            let told = match yoru.raw(url) {
                Err(fault) if fault.status == BAD_FILE => return Ok(None),
                told => told?,
            };
            if told.whole || tries == TITLE_TRIES || self.left() {
                let reads = read("These subtitles", &told.bytes).is_ok();
                return Ok(reads.then_some(told.bytes));
            }
            tries += 1;
            std::thread::sleep(TITLE_AGAIN);
        }
    }

    fn titles(&self, made: &Stream, sides: &mut Sides) -> Reply<Vec<Title>> {
        let mut titles = Vec::new();
        for (track, file) in made.subtitles.iter().filter(|track| !track.pictures).zip(FIRST_TITLE..) {
            if self.left() {
                return Err(Fault::stopped());
            }
            let Some(text) = self.title(&track.url)? else { continue };
            sides.add(file, &text)?;
            titles.push(Title {
                index: track.index,
                language: track.language.clone(),
                title: track.title.clone(),
                codec: track.codec.clone(),
                default: track.default,
                forced: track.forced,
                file,
            });
        }
        Ok(titles)
    }

    fn fonts(&self, made: &Stream, sides: &mut Sides, tell: &dyn Fn(News)) -> Reply<bool> {
        if made.fonts_url.is_empty() {
            return Ok(false);
        }
        let beat = || tell(News::Finishing);
        let Some(fonts) = converted::fonts(&self.yoru, &made.id, &self.stop, &beat) else {
            if self.left() {
                return Err(Fault::stopped());
            }
            return self.yoru.fonts(&made.id).map(|_| false);
        };
        if fonts.is_empty() {
            return Ok(false);
        }
        sides.add(FONTS, &fonts).map(|()| true)
    }

    fn join(
        &self,
        folder: &str,
        names: &[&str],
        [part, steps]: [&Path; 2],
        original: i64,
        tell: &dyn Fn(News),
    ) -> Reply<Option<u64>> {
        let init = whole_piece(&self.yoru, &format!("{folder}init.mp4"))?;
        let own = |error: io::Error| Fault::own_file(&error);
        let mut joined = Joined::open(part, steps, &init, names.len()).map_err(own)?;
        let told = |joined: &Joined| tell(News::Joined { done: joined.done as i64, bytes: joined.end as i64 });
        told(&joined);
        for name in names.iter().skip(joined.done) {
            if self.left() {
                return Err(Fault::stopped());
            }
            if self.make_room() {
                told(&joined);
            }
            joined.add(&whole_piece(&self.yoru, &format!("{folder}{name}"))?).map_err(own)?;
            told(&joined);
            if no_smaller([joined.done, names.len()], joined.end, original) {
                return Ok(None);
            }
        }
        Ok(Some(joined.end))
    }

    fn copy(&self, session: &Session, made: &Stream, prefs: &Prefs, tell: &dyn Fn(News)) -> Reply<Way> {
        if !made.complete {
            return Ok(Way::Waits);
        }
        let (languages, with_dub) = titles_from(Some(prefs));
        if needs_original(made, &languages, with_dub) {
            return Ok(Way::Original { for_subtitles: true });
        }
        let (key, release) = (self.wish.key(), release_words(session));
        let begun = part_name(key, &release.each_ref().map(String::as_str));
        if made.plan.video_copy || self.folder.join(begun).exists() {
            return Ok(Way::Original { for_subtitles: false });
        }
        fs::create_dir_all(&self.folder).map_err(|error| Fault::own_file(&error))?;
        let own = self.own_subtitle()?;
        let mut sides = Sides::new(&self.folder, key, self.made);
        let titles = self.titles(made, &mut sides)?;
        let playlist = self.yoru.text(&made.playlist)?;
        let names = pieces(&playlist);
        let folder = made.playlist.rfind('/').map(|at| &made.playlist[..=at]).filter(|_| !names.is_empty());
        let folder = folder.ok_or_else(|| Fault::cut("the list of pieces is empty"))?;

        let shape = format!("{:?} {} {} {}", made.plan, made.duration, made.audio_track, self.wish.quality);
        let parts = release.iter().map(String::as_str).chain([shape.as_str(), playlist.as_str()]);
        let part = part_name(key, &parts.collect::<Vec<_>>());
        let steps = steps_name(&part);
        drop_parts(&self.folder, key, &[&part, &steps]);
        let [part, steps] = [part, steps].map(|name| self.folder.join(name));
        tell(News::Saving(names.len() as i64));
        let joined = self.join(folder, &names, [&part, &steps], session.size, tell);
        if joined.as_ref().is_err_and(|fault| fault.trouble == Trouble::OwnFile) {
            drop_parts(&self.folder, key, &[]);
        }
        let Some(bytes) = joined? else { return Ok(Way::Original { for_subtitles: false }) };
        tell(News::Finishing);
        let fonts = self.fonts(made, &mut sides, tell)?;
        let own = sides.add_own(own.as_ref())?;
        let to = self.folder.join(super::list::file_name(key, self.made));
        fs::rename(&part, to).map_err(|error| Fault::own_file(&error))?;
        drop_parts(&self.folder, key, &[]);
        let bytes = bytes + sides.keep();
        let skips = self.skips(made.duration);
        Ok(Way::Copy(Box::new(Copied { bytes, heard: heard(made), titles, fonts, own, skips })))
    }

    pub(super) fn smaller(&self, session: &Session, prefs: &Prefs, tell: &dyn Fn(News)) -> Reply<Way> {
        let (anime_id, episode) = self.wish.key();
        let open = Open {
            anime_id,
            episode,
            source: session.stream_url.clone(),
            audio: Some(Audio::from(prefs.word("audio.prefer"))),
            caps: link::CAPS.into(),
            quality: self.wish.quality.clone(),
            sound: Some(link::plain_sound()),
            keep: true,
            ..Open::default()
        };
        let made = match self.yoru.open_stream(&open) {
            Err(fault) if fault.status == NO_CONVERTER => return Ok(Way::NoConverter),
            told => told?,
        };
        let way = self.copy(session, &made, prefs, tell);
        drop(self.yoru.close_stream(&made.id));
        way
    }
}

pub fn made_of(stored: &Stored, path: impl Fn(&str) -> PathBuf) -> Stream {
    let Heard { index, language, title } = stored.heard.clone();
    let audio = vec![Track { index, language, title, ..Track::default() }];
    let subtitles = stored.titles.iter().map(|title| Subtitle {
        index: title.index,
        language: title.language.clone(),
        title: title.title.clone(),
        codec: title.codec.clone(),
        default: title.default,
        forced: title.forced,
        url: path(&stored.side(title.file)).to_string_lossy().into_owned(),
        pictures: false,
    });
    Stream { audio, subtitles: subtitles.collect(), complete: true, ..Stream::default() }
}

#[cfg(test)]
mod tests {
    use std::net::TcpStream;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    use super::super::list::Wish;
    use super::*;
    use crate::server::Place;
    use crate::server::tests::{Fake, reply};

    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Self {
            let path = std::env::temp_dir().join(format!("yoru-smaller-{name}-{}", std::process::id()));
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn a_box(kind: &str, inside: &str) -> Vec<u8> {
        let size = u32::try_from(8 + inside.len()).unwrap();
        [&size.to_be_bytes(), kind.as_bytes(), inside.as_bytes()].concat()
    }

    fn track(index: i64, language: &str, pictures: bool) -> Subtitle {
        Subtitle { index, language: language.into(), pictures, ..Subtitle::default() }
    }

    #[test]
    fn only_numbered_pieces_are_taken_from_the_list() {
        let list =
            "#EXTM3U\n#EXT-X-MAP:URI=\"init.mp4\"\n#EXTINF:6.000,\n0.mp4\r\n#EXTINF:6,\n1.mp4\n../2.mp4\nx.mp4\n.mp4\n";
        assert_eq!(pieces(list), ["0.mp4", "1.mp4"]);
    }

    #[test]
    fn half_a_piece_is_seen() {
        let whole = [a_box("moof", "ab"), a_box("mdat", "cdef")].concat();
        assert!(is_whole(&whole));
        assert!(!is_whole(&whole[..whole.len() - 1]) && !is_whole(b"") && !is_whole(b"<html>no</html>"));
        let large = [&1_u32.to_be_bytes()[..], b"mdat", &18_u64.to_be_bytes(), b"xy"].concat();
        assert!(is_whole(&large) && !is_whole(&large[..17]));
    }

    #[test]
    fn joining_goes_on_after_the_last_whole_piece() {
        let folder = Folder::new("join");
        let [part, steps] = ["a", "b"].map(|name| folder.0.join(name));
        let mut joined = Joined::open(&part, &steps, b"init", 3).unwrap();
        assert_eq!(joined.done, 0);
        joined.add(b"one").unwrap();
        joined.add(b"two").unwrap();
        joined.file.write_all(b"ha").unwrap();
        drop(joined);
        let mut joined = Joined::open(&part, &steps, b"init", 3).unwrap();
        assert_eq!((joined.done, joined.end), (2, 10));
        joined.add(b"three").unwrap();
        drop(joined);
        assert_eq!(fs::read(&part).unwrap(), b"initonetwothree");
        assert_eq!(fs::read_to_string(&steps).unwrap(), "4\n7\n10\n15\n");

        fs::write(&part, b"initonet").unwrap();
        let joined = Joined::open(&part, &steps, b"init", 3).unwrap();
        assert_eq!((joined.done, joined.end), (1, 7));
        drop(joined);
        let joined = Joined::open(&part, &steps, b"INIT", 3).unwrap();
        assert_eq!((joined.done, joined.end), (0, 4));
        drop(joined);
        assert_eq!(fs::read(&part).unwrap(), b"INIT");
    }

    #[test]
    fn a_broken_step_ends_what_is_kept() {
        assert_eq!(kept_ends("4\n7\n1", 20, 9), [4, 7]);
        assert_eq!(kept_ends("4\n7\n7\n9\n", 20, 9), [4, 7]);
        assert_eq!(kept_ends("4\n7\n30\n", 20, 9), [4, 7]);
        assert_eq!(kept_ends("4\n7\n9\n", 20, 2), [4, 7]);
        assert!(kept_ends("x\n4\n", 20, 9).is_empty());
    }

    #[test]
    fn picture_subtitles_ask_for_the_original() {
        let english = ["en".to_string()];
        let needs = |subtitles: Vec<Subtitle>| {
            needs_original(&Stream { subtitles, ..Stream::default() }, &english, WithDub::Signs)
        };
        assert!(!needs(Vec::new()) && !needs(vec![track(2, "eng", false)]));
        assert!(needs(vec![track(2, "eng", true)]) && needs(vec![track(2, "eng", true), track(3, "spa", false)]));
        assert!(!needs(vec![track(2, "eng", true), track(3, "eng", false)]));
        let other = Stream { unshown_subtitles: vec!["eng".into()], ..Stream::default() };
        assert!(needs_original(&other, &english, WithDub::Signs));
    }

    const TEXT: &str = "1\n00:00:01,000 --> 00:00:02,000\nHello\n";

    fn order(fake: &Fake, folder: &Folder) -> Order {
        Order {
            yoru: Client::new(Place::at(&fake.base)).once(),
            folder: folder.0.clone(),
            wish: Wish { show: 7, episode: 1, quality: "720".into(), ..Wish::default() },
            made: 5,
            stop: Arc::default(),
        }
    }

    fn answer(asked: &str, subtitles: &str, half: bool, line: &mut TcpStream) {
        let piece = |words: &str| String::from_utf8(a_box("mdat", words)).unwrap();
        let open = format!(
            r#"{{"id":"s","playlist":"/api/stream/s/playlist.m3u8","duration":12,"complete":true,
            "plan":{{"videoCodec":"h264"}},"audio":[{{"index":1,"language":"jpn"}}],"subtitles":{subtitles}}}"#
        );
        let (status, body) = match asked {
            _ if asked.contains("/stream/open") => (200, open),
            _ if asked.contains("playlist.m3u8") => (200, "#EXTM3U\n0.mp4\n1.mp4\n".into()),
            _ if asked.contains("init.mp4") => (200, piece("init")),
            _ if asked.contains("/0.mp4") => (200, piece("zero")),
            _ if asked.contains("/1.mp4") && half => (200, piece("one")[..9].into()),
            _ if asked.contains("/1.mp4") => (200, piece("one")),
            _ if asked.contains("/subs/3") => (200, TEXT.into()),
            _ if asked.contains("/subs/4") => (422, r#"{"error":"bad","code":"bad-subtitle-file"}"#.into()),
            _ if asked.contains("own-subtitle") => (200, r#"{"name":"mine.ass","ass":"own words"}"#.into()),
            _ => (200, "{}".into()),
        };
        reply(line, status, "", &body);
    }

    #[test]
    fn a_smaller_copy_is_joined_after_it_was_cut_off() {
        let folder = Folder::new("whole");
        let half = Arc::new(AtomicBool::new(true));
        let cut = half.clone();
        let titles = r#"[{"index":3,"language":"eng","url":"/subs/3"},{"index":4,"language":"spa","url":"/subs/4"}]"#;
        let fake = Fake::start(move |_, asked, line| answer(asked, titles, cut.load(Ordering::Acquire), line));
        let order = order(&fake, &folder);
        let (session, prefs) = (Session::default(), Prefs::default());
        let first = order.smaller(&session, &prefs, &|_| ());
        assert!(first.is_err_and(|fault| fault.trouble == Trouble::Cut));
        let names = || {
            let mut names: Vec<String> =
                fs::read_dir(&folder.0).unwrap().map(|file| file.unwrap().file_name().into_string().unwrap()).collect();
            names.sort();
            names
        };
        assert!(names().len() == 2 && names().iter().all(|name| name.ends_with(".part")));

        half.store(false, Ordering::Release);
        let Ok(Way::Copy(copied)) = order.smaller(&session, &prefs, &|_| ()) else { panic!("no copy") };
        assert_eq!(fake.asked().iter().filter(|asked| asked.contains("/0.mp4")).count(), 1);
        assert_eq!(names(), ["7-1-5.video", "7-1-5.video.2", "7-1-5.video.3"]);
        let joined = [a_box("mdat", "init"), a_box("mdat", "zero"), a_box("mdat", "one")].concat();
        assert_eq!(fs::read(folder.0.join("7-1-5.video")).unwrap(), joined);
        assert_eq!(fs::read(folder.0.join("7-1-5.video.3")).unwrap(), TEXT.as_bytes());
        assert_eq!(copied.bytes as usize, joined.len() + TEXT.len() + "own words".len());
        assert_eq!((copied.own.as_str(), copied.heard.language.as_str()), ("mine.ass", "jpn"));
        assert_eq!(copied.titles.iter().map(|title| (title.index, title.file)).collect::<Vec<_>>(), [(3, 3)]);
    }

    #[test]
    fn a_copy_that_would_be_larger_gives_way_to_the_original() {
        assert!(!no_smaller([9, 40], 90, 100) && no_smaller([10, 40], 30, 100));
        assert!(!no_smaller([10, 40], 26, 100) && !no_smaller([40, 40], 99, 100) && no_smaller([40, 40], 100, 100));
        assert!(!no_smaller([10, 40], 500, 0));

        let folder = Folder::new("larger");
        let fake = Fake::start(|_, asked, line| answer(asked, "[]", false, line));
        let order = order(&fake, &folder);
        let (small, prefs) = (Session { size: 20, ..Session::default() }, Prefs::default());
        let pieces = || fake.asked().iter().filter(|asked| asked.contains(".mp4")).count();
        let gives_way = |way| matches!(way, Ok(Way::Original { for_subtitles: false }));
        assert!(gives_way(order.smaller(&small, &prefs, &|_| ())));
        assert_eq!(pieces(), 2);
        let words = release_words(&small);
        let begun = part_name((7, 1), &words.each_ref().map(String::as_str));
        fs::write(folder.0.join(begun), b"half of the original").unwrap();
        assert!(gives_way(order.smaller(&small, &prefs, &|_| ())));
        assert_eq!(pieces(), 2);
    }

    #[test]
    fn a_pc_without_a_converter_and_picture_subtitles_are_told_apart() {
        let folder = Folder::new("ways");
        let (session, prefs) = (Session::default(), Prefs::default());
        let none = Fake::start(|_, _, line| reply(line, 503, "", r#"{"error":"no","code":"no-transcoder"}"#));
        assert!(matches!(order(&none, &folder).smaller(&session, &prefs, &|_| ()), Ok(Way::NoConverter)));
        let pictures = r#"[{"index":3,"language":"eng","pictures":true}]"#;
        let fake = Fake::start(move |_, asked, line| answer(asked, pictures, false, line));
        let way = order(&fake, &folder).smaller(&session, &prefs, &|_| ());
        assert!(matches!(way, Ok(Way::Original { for_subtitles: true })));
    }

    #[test]
    fn files_of_a_copy_that_failed_go_away() {
        let folder = Folder::new("sides");
        let mut sides = Sides::new(&folder.0, (7, 1), 5);
        sides.add(3, b"text").unwrap();
        drop(sides);
        assert_eq!(fs::read_dir(&folder.0).unwrap().count(), 0);
        let mut sides = Sides::new(&folder.0, (7, 1), 5);
        sides.add(3, b"text").unwrap();
        let own = OwnSubtitle { name: String::new(), ass: "mine".into() };
        assert_eq!(sides.add_own(Some(&own)).unwrap(), YOUR_FILE);
        assert_eq!(sides.add_own(None).unwrap(), "");
        assert_eq!(sides.keep(), 8);
        assert_eq!(fs::read(folder.0.join("7-1-5.video.2")).unwrap(), b"mine");
    }

    #[test]
    fn a_held_copy_offers_the_same_subtitles_as_the_stream() {
        let given = Stream {
            audio: vec![
                Track { index: 1, language: "jpn".into(), ..Track::default() },
                Track { index: 2, language: "eng".into(), ..Track::default() },
            ],
            subtitles: vec![
                Subtitle { title: "Signs".into(), ..track(3, "eng", false) },
                Subtitle { title: "Full".into(), default: true, ..track(4, "eng", false) },
                track(5, "spa", false),
            ],
            ..Stream::default()
        };
        let titles = given.subtitles.iter().zip(FIRST_TITLE..).map(|(track, file)| Title {
            index: track.index,
            language: track.language.clone(),
            title: track.title.clone(),
            default: track.default,
            file,
            ..Title::default()
        });
        let stored = Stored {
            show: 7,
            episode: 1,
            made: 5,
            heard: heard(&given),
            titles: titles.collect(),
            ..Stored::default()
        };
        let held = made_of(&stored, |name| Path::new("there").join(name));
        assert_eq!(converted::words(&held), converted::words(&given));
        assert_eq!(converted::sounds(&held)[0].id, 1);
        for languages in [["en".to_string()], ["es".to_string()]] {
            let index = |made: &Stream| converted::best(made, &languages, WithDub::Signs).map(|track| track.index);
            assert_eq!(index(&held), index(&given));
        }
        assert!(held.subtitles[0].url.ends_with("7-1-5.video.3"));
    }
}
