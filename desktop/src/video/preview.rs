use std::fs::File;
use std::io::{Read as _, Seek, SeekFrom};
use std::path::PathBuf;
use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result, anyhow, ensure};

use super::av::{Decoder, Frame, Kind, Look, Media, Read, Track};

const MOST_STILLS: usize = 32 << 20;
const WIDEST: u32 = 960;
const BESIDE: usize = 6;
const PAUSE: Duration = Duration::from_millis(30);
const REST: Duration = Duration::from_secs(20);
const AGAIN: Duration = Duration::from_secs(10);
const ANSWER: Duration = Duration::from_secs(10);
const NEAR: f64 = 20.;
const STEP: f64 = 10.;
const SAME: f64 = 0.0005;
const LATEST_START: f64 = 1.;
const FETCH: u64 = 128 << 10;
const STREAM_AHEAD: u64 = 16 << 20;
const MOST_HEAD: u64 = 4 << 20;
const MOST_INDEX: u64 = 16 << 20;
const MOST_PICTURE: u64 = 32 << 20;
const MOST_PACKETS: usize = 300;
const MOST_PARTS: usize = 100_000;
const TAKEN: usize = 6;

const EBML: u64 = 0x1A45DFA3;
const SEGMENT: u64 = 0x18538067;
const SEEK_HEAD: u64 = 0x114D9B74;
const SEEK: u64 = 0x4DBB;
const SEEK_ID: u64 = 0x53AB;
const SEEK_POSITION: u64 = 0x53AC;
const INFO: u64 = 0x1549A966;
const TIME_SCALE: u64 = 0x2AD7B1;
const TRACKS: u64 = 0x1654AE6B;
const TRACK: u64 = 0xAE;
const TRACK_NUMBER: u64 = 0xD7;
const TRACK_TYPE: u64 = 0x83;
const TRACK_DEFAULT: u64 = 0x88;
const CUES: u64 = 0x1C53BB6B;
const CUE: u64 = 0xBB;
const CUE_TIME: u64 = 0xB3;
const CUE_PLACES: u64 = 0xB7;
const CUE_TRACK: u64 = 0xF7;
const CUE_CLUSTER: u64 = 0xF1;
const CUE_INSIDE: u64 = 0xF0;
const CLUSTER: u64 = 0x1F43B675;
const TIMESTAMP: u64 = 0xE7;
const SIMPLE_BLOCK: u64 = 0xA3;
const BLOCK_GROUP: u64 = 0xA0;
const BLOCK: u64 = 0xA1;
const REFERENCE: u64 = 0xFB;
const KEY_FLAG: u8 = 0x80;

const PQ: i32 = 16;
const HLG: i32 = 18;
const OTHER_COLORS: [i32; 2] = [14, 15];
const PAPER: f32 = 203. / 10000.;
const SOFT: f32 = 0.1;
const GRAZE: f32 = 1.01;
const DIMMING: f32 = 0.7;
const HALVINGS: usize = 8;
const BLINKS: f64 = 0.00005;

type Rows = [[f32; 3]; 3];

const TO_CONES: Rows = [
    [1688. / 4096., 2146. / 4096., 262. / 4096.],
    [683. / 4096., 2951. / 4096., 462. / 4096.],
    [99. / 4096., 309. / 4096., 3688. / 4096.],
];
const FROM_CONES: Rows =
    [[3.4366067, -2.506452, 0.06984542], [-0.79132956, 1.9836005, -0.1922709], [-0.0259499, -0.09891371, 1.1248636]];
const TO_TINT: Rows =
    [[0.5, 0.5, 0.], [6610. / 4096., -13613. / 4096., 7003. / 4096.], [17933. / 4096., -17390. / 4096., -543. / 4096.]];
const FROM_TINT: Rows = [[1., 0.008609037, 0.11102963], [1., -0.008609037, -0.11102963], [1., 0.56003134, -0.32062717]];
const TO_PLAIN: Rows = [[1.6605, -0.5876, -0.0728], [-0.1246, 1.1329, -0.0083], [-0.0182, -0.1006, 1.1187]];

pub struct Episode {
    pub url: String,
    pub headers: String,
    pub path: Option<PathBuf>,
    pub room: (u32, u32),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub enum Arrived {
    #[default]
    Unknown,
    Parts {
        spans: Vec<(u64, u64)>,
        playing: f64,
    },
    Whole,
}

#[derive(Debug, PartialEq)]
pub struct Still {
    pub at: f64,
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Preview {
    Ready(Arc<Still>),
    Soon(Option<Arc<Still>>),
    Away(Option<Arc<Still>>),
}

pub struct Previews {
    shared: Arc<Shared>,
}

struct Shared {
    state: Mutex<State>,
    change: Condvar,
    stop: Arc<AtomicI32>,
}

#[derive(Default)]
struct State {
    turn: u64,
    wish: Option<f64>,
    arrived: Arrived,
    plan: Plan,
    stills: Stills,
    failed: Vec<(f64, Instant)>,
    away: Vec<f64>,
    trouble: Option<(String, Instant)>,
    calm: bool,
    rough: bool,
    quit: bool,
}

#[derive(Clone, Default)]
enum Plan {
    #[default]
    Unknown,
    Keys(Arc<Index>),
    Steps(f64),
}

#[derive(Default)]
struct Stills(Vec<Kept>);

struct Kept {
    from: f64,
    to: f64,
    still: Arc<Still>,
}

#[derive(Debug)]
enum Miss {
    Away,
    Broken(anyhow::Error),
}

type Got<T> = std::result::Result<T, Miss>;

enum Bytes {
    Disk(File, u64),
    Web { agent: ureq::Agent, url: String, headers: Vec<(String, String)>, length: u64 },
}

struct Window<'a> {
    bytes: &'a Bytes,
    may: &'a dyn Fn(u64, u64) -> bool,
    from: u64,
    held: Vec<u8>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Element {
    id: u64,
    head: u64,
    from: u64,
    to: Option<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Key {
    at: f64,
    ticks: u64,
    cluster: u64,
    inside: Option<u64>,
}

#[derive(Debug)]
struct Index {
    head: Vec<u8>,
    track: u64,
    keys: Vec<Key>,
    length: u64,
}

struct Reel {
    media: Media,
    track: i32,
    decoder: Decoder,
    rough: bool,
}

enum Source {
    Pieces(Bytes, Arc<Index>),
    Whole(String),
}

impl From<anyhow::Error> for Miss {
    fn from(error: anyhow::Error) -> Self {
        Self::Broken(error)
    }
}

impl Previews {
    pub fn open(episode: Episode, ready: impl Fn() + Send + 'static) -> Result<Self> {
        let whole = episode.path.is_some();
        let shared = Arc::new(Shared {
            state: Mutex::new(State {
                arrived: if whole { Arrived::Whole } else { Arrived::Unknown },
                ..State::default()
            }),
            change: Condvar::new(),
            stop: Arc::new(AtomicI32::new(0)),
        });
        std::thread::Builder::new().name("seek pictures".into()).spawn({
            let shared = shared.clone();
            move || {
                step_back();
                shared.work(&episode, &ready);
            }
        })?;
        Ok(Self { shared })
    }

    pub fn want(&self, seconds: f64) -> Preview {
        let mut state = self.shared.lock();
        if state.wish != Some(seconds) {
            state.wish = Some(seconds);
            state.turn += 1;
        }
        self.shared.change.notify_all();
        state.answer(seconds)
    }

    pub fn rest(&self) {
        let mut state = self.shared.lock();
        state.wish = None;
        state.turn += 1;
    }

    pub fn set_arrived(&self, arrived: Arrived) {
        let mut state = self.shared.lock();
        if state.arrived == arrived || state.arrived == Arrived::Whole {
            return;
        }
        state.arrived = arrived;
        state.away.clear();
        state.turn += 1;
        self.shared.change.notify_all();
    }

    pub fn set_calm(&self, calm: bool) {
        self.shared.lock().calm = calm;
    }

    pub fn trouble(&self) -> Option<String> {
        self.shared.lock().trouble.as_ref().map(|(why, _)| why.clone())
    }
}

impl Drop for Previews {
    fn drop(&mut self) {
        self.shared.lock().quit = true;
        self.shared.stop.store(1, Ordering::Release);
        self.shared.change.notify_all();
    }
}

fn near(one: f64, two: f64) -> bool {
    (one - two).abs() < SAME
}

impl Plan {
    fn aim(&self, seconds: f64) -> Option<f64> {
        match self {
            Self::Unknown => None,
            Self::Keys(index) => Some(index.keys[index.nearest(seconds)].at),
            Self::Steps(length) => Some(if *length > 0. { seconds.clamp(0., *length) } else { seconds.max(0.) }),
        }
    }

    fn beside(&self, seconds: f64) -> Vec<f64> {
        match self {
            Self::Unknown => Vec::new(),
            Self::Keys(index) => {
                let at = index.nearest(seconds);
                (1..=BESIDE)
                    .flat_map(|far| [at.checked_add(far), at.checked_sub(far)])
                    .filter_map(|at| Some(index.keys.get(at?)?.at))
                    .collect()
            }
            Self::Steps(length) => (1..=BESIDE)
                .flat_map(|far| [seconds + far as f64 * STEP, seconds - far as f64 * STEP])
                .filter(|at| (0. ..*length).contains(at))
                .collect(),
        }
    }

    fn may(&self, aim: f64, arrived: &Arrived) -> bool {
        match (self, arrived) {
            (_, Arrived::Whole) => true,
            (Self::Keys(index), Arrived::Parts { .. }) => {
                let key = &index.keys[index.nearest(aim)];
                let place = key.cluster + key.inside.unwrap_or(0);
                index.may(arrived, place, (place + 1).min(index.length))
            }
            _ => false,
        }
    }
}

impl Stills {
    fn get(&self, aim: f64) -> Option<Arc<Still>> {
        let holds = |kept: &&Kept| kept.from - SAME < aim && aim < kept.to + SAME;
        self.0.iter().find(holds).map(|kept| kept.still.clone())
    }

    fn closest(&self, seconds: f64) -> Option<Arc<Still>> {
        let far = |still: &Still| (still.at - seconds).abs();
        self.0
            .iter()
            .map(|kept| &kept.still)
            .filter(|still| far(still) < NEAR)
            .min_by(|one, two| far(one).total_cmp(&far(two)))
            .cloned()
    }

    fn keep(&mut self, aim: f64, still: Still, wish: f64) {
        if let Some(kept) = self.0.iter_mut().find(|kept| near(kept.still.at, still.at)) {
            kept.from = kept.from.min(aim);
            kept.to = kept.to.max(aim);
            return;
        }
        let (from, to) = (aim.min(still.at), aim.max(still.at));
        self.0.push(Kept { from, to, still: Arc::new(still) });
        while self.0.len() > 1 && self.0.iter().map(|kept| kept.still.pixels.len()).sum::<usize>() > MOST_STILLS {
            let far = |kept: &Kept| (kept.still.at - wish).abs();
            let gone = (0..self.0.len()).max_by(|one, two| far(&self.0[*one]).total_cmp(&far(&self.0[*two])));
            self.0.swap_remove(gone.unwrap_or(0));
        }
    }
}

impl State {
    fn answer(&self, seconds: f64) -> Preview {
        let Some(aim) = self.plan.aim(seconds) else {
            let hopeless = self.stuck() || !self.away.is_empty() || self.arrived == Arrived::Unknown;
            return if hopeless { Preview::Away(None) } else { Preview::Soon(None) };
        };
        match self.stills.get(aim) {
            Some(still) => Preview::Ready(still),
            None if self.can(aim) => Preview::Soon(self.stills.closest(seconds)),
            None => Preview::Away(self.stills.closest(seconds)),
        }
    }

    fn stuck(&self) -> bool {
        self.trouble.as_ref().is_some_and(|(_, since)| since.elapsed() < AGAIN)
    }

    fn can(&self, aim: f64) -> bool {
        let failed = self.failed.iter().any(|(at, since)| near(*at, aim) && since.elapsed() < AGAIN);
        !failed && !self.away.iter().any(|at| near(*at, aim)) && self.plan.may(aim, &self.arrived)
    }

    fn next(&self) -> Option<(f64, bool)> {
        let wish = self.wish?;
        let open = |aim: &f64| self.stills.get(*aim).is_none() && self.can(*aim);
        if let Some(aim) = self.plan.aim(wish).filter(open) {
            return Some((aim, true));
        }
        if self.calm || self.rough {
            return None;
        }
        self.plan.beside(wish).into_iter().find(open).map(|aim| (aim, false))
    }

    fn wants_plan(&self) -> bool {
        let known = !matches!(self.plan, Plan::Unknown);
        !known && self.wish.is_some() && !self.stuck() && self.away.is_empty()
    }
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().expect("seek pictures")
    }

    fn work(&self, episode: &Episode, ready: &dyn Fn()) {
        let mut source = None;
        let (mut eye, mut reel) = (None, None);
        let mut used = Instant::now();
        loop {
            let mut state = self.lock();
            let task = loop {
                if state.quit {
                    return;
                }
                if state.wants_plan() && state.arrived != Arrived::Unknown {
                    break None;
                }
                match state.next() {
                    Some((aim, true)) => break Some(aim),
                    Some((aim, false)) => {
                        let turn = state.turn;
                        state = self.change.wait_timeout(state, PAUSE).expect("seek pictures").0;
                        if state.turn == turn && !state.quit {
                            break Some(aim);
                        }
                    }
                    None if (eye.is_some() || reel.is_some()) && used.elapsed() < REST => {
                        let left = REST.saturating_sub(used.elapsed());
                        state = self.change.wait_timeout(state, left).expect("seek pictures").0;
                    }
                    None => {
                        (eye, reel) = (None, None);
                        state = self.change.wait(state).expect("seek pictures");
                    }
                }
            };
            let (arrived, turn) = (state.arrived.clone(), state.turn);
            drop(state);
            used = Instant::now();
            let Some(aim) = task else {
                match self.plan(episode, &arrived) {
                    Ok((found, plan, opened)) => {
                        source = Some(found);
                        reel = opened;
                        self.lock().plan = plan;
                    }
                    Err(miss) => self.missed(0., miss, turn, true),
                }
                ready();
                continue;
            };
            let Some(source) = &source else { return };
            let made = match source {
                Source::Pieces(bytes, index) => self.piece(bytes, index, aim, &arrived, &mut eye),
                Source::Whole(place) => self.far(place, &episode.headers, aim, &mut reel).map_err(Miss::from),
            };
            let still = made.and_then(|(_frame, look, at)| Ok(paint(&look, at, episode.room)?));
            let wished = match still {
                Ok(still) => {
                    let mut state = self.lock();
                    state.trouble = None;
                    state.rough = reel.as_ref().is_some_and(|reel| reel.rough);
                    let wish = state.wish.unwrap_or(aim);
                    state.stills.keep(aim, still, wish);
                    state.plan.aim(wish).is_some_and(|wish| near(wish, aim))
                }
                Err(miss) => {
                    self.missed(aim, miss, turn, false);
                    true
                }
            };
            if wished {
                ready();
            }
        }
    }

    fn missed(&self, aim: f64, miss: Miss, turn: u64, opening: bool) {
        let mut state = self.lock();
        match miss {
            Miss::Away if state.turn == turn || !matches!(state.arrived, Arrived::Whole) => state.away.push(aim),
            Miss::Away => {}
            Miss::Broken(error) => {
                if !opening {
                    state.failed.retain(|(_, since)| since.elapsed() < AGAIN);
                    state.failed.push((aim, Instant::now()));
                }
                state.trouble = Some((format!("{error:#}"), Instant::now()));
            }
        }
    }

    fn plan(&self, episode: &Episode, arrived: &Arrived) -> Got<(Source, Plan, Option<Reel>)> {
        let place = match &episode.path {
            Some(path) => path.to_string_lossy().into_owned(),
            None => episode.url.clone(),
        };
        let bytes = Bytes::open(episode, arrived)?;
        let may = |from: u64, to: u64| holds(arrived, from, to);
        let found = match read_index(&mut Window::new(&bytes, &may)) {
            Err(Miss::Broken(_)) if *arrived == Arrived::Whole => None,
            found => found?,
        };
        if let Some(index) = found.map(Arc::new) {
            return Ok((Source::Pieces(bytes, index.clone()), Plan::Keys(index), None));
        }
        if *arrived != Arrived::Whole {
            return Err(Miss::Away);
        }
        let reel = Reel::open(&place, &episode.headers, self.stop.clone())?;
        let length = reel.media.length();
        Ok((Source::Whole(place), Plan::Steps(length), Some(reel)))
    }

    fn piece(
        &self,
        bytes: &Bytes,
        index: &Index,
        aim: f64,
        arrived: &Arrived,
        eye: &mut Option<Decoder>,
    ) -> Got<(Frame, Look, f64)> {
        let key = index.keys[index.nearest(aim)];
        let may = |from: u64, to: u64| index.may(arrived, from, to);
        let file = index.cut(&mut Window::new(bytes, &may), &key)?;
        let mut media = Media::open(&as_address(&file), "", self.stop.clone())?;
        media.want(0, true);
        let Read::Packet(packet, _) = media.read()? else {
            return Err(anyhow!("this picture is empty").into());
        };
        if eye.is_none() {
            *eye = Some(media.decoder(0, None)?);
        }
        let decoder = eye.as_mut().context("no decoder")?;
        decoder.send(Some(&packet));
        decoder.send(None);
        let frame = decoder.receive().and_then(|frame| decoder.look(frame));
        decoder.flush();
        let (frame, look) = frame.context("this picture can't be shown")?;
        Ok((frame, look, key.at))
    }

    fn far(&self, place: &str, headers: &str, aim: f64, reel: &mut Option<Reel>) -> Result<(Frame, Look, f64)> {
        if reel.is_none() {
            *reel = Some(Reel::open(place, headers, self.stop.clone())?);
        }
        let reel = reel.as_mut().context("no video")?;
        reel.first(aim)
    }
}

impl Reel {
    fn open(place: &str, headers: &str, stop: Arc<AtomicI32>) -> Result<Self> {
        let mut media = Media::open(place, headers, stop)?;
        let tracks = media.tracks();
        let films = || tracks.iter().filter(|track: &&Track| track.kind == Kind::Video);
        let track = films().find(|track| track.default).or_else(|| films().next()).context("no video")?.index;
        media.want(track, true);
        let decoder = media.decoder(track, None)?;
        Ok(Self { media, track, decoder, rough: false })
    }

    fn first(&mut self, aim: f64) -> Result<(Frame, Look, f64)> {
        for alone in [true, false] {
            if alone && self.rough {
                continue;
            }
            self.rough = !alone;
            self.media.seek(if alone { aim } else { (aim - STEP).max(0.) })?;
            self.decoder.flush();
            let found = self.feed(alone);
            self.decoder.flush();
            if let Some((frame, look)) = found? {
                let at = look.at.max(0.);
                return Ok((frame, look, at));
            }
        }
        Err(anyhow!("this picture can't be shown"))
    }

    fn feed(&mut self, finish: bool) -> Result<Option<(Frame, Look)>> {
        for _ in 0..if finish { 1 } else { MOST_PACKETS } {
            let Read::Packet(packet, track) = self.media.read()? else { break };
            if track != self.track {
                continue;
            }
            self.decoder.send(Some(&packet));
            if finish {
                self.decoder.send(None);
            }
            if let Some(frame) = self.decoder.receive() {
                return Ok(self.decoder.look(frame));
            }
        }
        Ok(None)
    }
}

fn holds(arrived: &Arrived, from: u64, to: u64) -> bool {
    match arrived {
        Arrived::Unknown => false,
        Arrived::Whole => true,
        Arrived::Parts { spans, .. } => spans.iter().any(|span| span.0 <= from && to <= span.1),
    }
}

impl Bytes {
    fn open(episode: &Episode, arrived: &Arrived) -> Got<Self> {
        if let Some(path) = &episode.path {
            let file = File::open(path).context("opening the episode")?;
            let length = file.metadata().context("opening the episode")?.len();
            return Ok(Self::Disk(file, length));
        }
        if !holds(arrived, 0, 1) {
            return Err(Miss::Away);
        }
        let agent = ureq::Agent::config_builder()
            .timeout_global(Some(ANSWER))
            .http_status_as_error(false)
            .user_agent("Yoru")
            .proxy(None)
            .build()
            .into();
        let headers = episode.headers.lines().filter_map(|line| line.split_once(':'));
        let headers = headers.map(|(name, value)| (name.trim().to_string(), value.trim().to_string())).collect();
        let mut web = Self::Web { agent, url: quiet(&episode.url), headers, length: 0 };
        let (_, whole) = web.ask(0, 1)?;
        if let Self::Web { length, .. } = &mut web {
            *length = whole;
        }
        Ok(web)
    }

    fn length(&self) -> u64 {
        match self {
            Self::Disk(_, length) | Self::Web { length, .. } => *length,
        }
    }

    fn read(&self, from: u64, to: u64) -> Result<Vec<u8>> {
        match self {
            Self::Disk(file, _) => {
                let mut file = file;
                let mut read = vec![0; (to - from) as usize];
                file.seek(SeekFrom::Start(from))?;
                file.read_exact(&mut read)?;
                Ok(read)
            }
            Self::Web { .. } => Ok(self.ask(from, to)?.0),
        }
    }

    fn ask(&self, from: u64, to: u64) -> Result<(Vec<u8>, u64)> {
        let Self::Web { agent, url, headers, .. } = self else {
            return Err(anyhow!("this file is on the disk"));
        };
        let mut request = agent.get(url).header("Range", format!("bytes={from}-{}", to - 1));
        for (name, value) in headers {
            request = request.header(name, value);
        }
        let mut answer = request.call()?;
        ensure!(answer.status() == 206, "Yoru answered {} for a part of the episode", answer.status());
        let said = answer.headers().get("Content-Range").and_then(|said| said.to_str().ok());
        let whole = said.and_then(|said| said.rsplit('/').next()).and_then(|whole| whole.parse().ok());
        let read = answer.body_mut().with_config().limit(to - from + 1).read_to_vec()?;
        ensure!(read.len() as u64 == to - from, "a part of the episode came incomplete");
        Ok((read, whole.context("Yoru didn't say how long the episode is")?))
    }
}

#[cfg(windows)]
fn step_back() {
    use windows::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL};
    unsafe {
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
    }
}

#[cfg(not(windows))]
fn step_back() {}

fn quiet(url: &str) -> String {
    format!("{url}{}warm=1", if url.contains('?') { '&' } else { '?' })
}

impl<'a> Window<'a> {
    fn new(bytes: &'a Bytes, may: &'a dyn Fn(u64, u64) -> bool) -> Self {
        Self { bytes, may, from: 0, held: Vec::new() }
    }

    fn take(&mut self, from: u64, to: u64) -> Got<&[u8]> {
        let held = self.from + self.held.len() as u64;
        if from < self.from || to > held {
            if from > to || to > self.bytes.length() {
                return Err(anyhow!("the episode's list of pictures is broken").into());
            }
            if !(self.may)(from, to) {
                return Err(Miss::Away);
            }
            let more = to.max(from + FETCH).min(self.bytes.length());
            let end = if (self.may)(from, more) { more } else { to };
            self.held = self.bytes.read(from, end)?;
            self.from = from;
        }
        Ok(&self.held[(from - self.from) as usize..(to - self.from) as usize])
    }

    fn element(&mut self, at: u64) -> Got<Element> {
        let end = at.saturating_add(12).min(self.bytes.length());
        let bytes = self.take(at, end.max(at))?;
        Ok(element(bytes, at).context("the episode's list of pictures is broken")?)
    }

    fn body(&mut self, of: &Element, most: u64) -> Got<Vec<u8>> {
        let to = of.to.filter(|to| to - of.from <= most).context("a part of the episode is too large")?;
        Ok(self.take(of.from, to)?.to_vec())
    }

    fn all(&mut self, of: &Element, most: u64) -> Got<Vec<u8>> {
        self.body(&Element { from: of.head, ..*of }, most)
    }

    fn clock(&mut self, cluster: &Element) -> Got<(u64, u64)> {
        let length = self.bytes.length();
        let end = cluster.to.unwrap_or(length).min(length);
        let mut at = cluster.from;
        while at < end {
            let next = self.element(at)?;
            at = next.to.context("a part of the episode is broken")?;
            if next.id == TIMESTAMP {
                return Ok((count(&self.body(&next, 8)?), at));
            }
        }
        Err(anyhow!("a part of the episode has no time").into())
    }
}

fn number(bytes: &[u8], marked: bool) -> Option<(u64, usize)> {
    let first = *bytes.first()?;
    let size = first.leading_zeros() as usize + 1;
    if size > 8 || bytes.len() < size {
        return None;
    }
    let start = if marked { first as u64 } else { first as u64 & ((1 << (8 - size)) - 1) };
    Some((bytes[1..size].iter().fold(start, |sum, byte| sum << 8 | *byte as u64), size))
}

fn element(bytes: &[u8], at: u64) -> Option<Element> {
    let (id, first) = number(bytes, true)?;
    let (length, second) = number(&bytes[first..], false)?;
    let from = at + (first + second) as u64;
    let endless = length == (1 << (7 * second)) - 1;
    let to = if endless { None } else { Some(from.checked_add(length)?) };
    Some(Element { id, head: at, from, to })
}

fn parts(bytes: &[u8]) -> impl Iterator<Item = (u64, &[u8])> {
    let mut left = bytes;
    std::iter::from_fn(move || {
        let part = element(left, 0)?;
        let to = part.to.map_or(left.len(), |to| to as usize);
        let body = left.get(part.from as usize..to)?;
        left = &left[to..];
        Some((part.id, body))
    })
}

fn part(bytes: &[u8], id: u64) -> Option<&[u8]> {
    parts(bytes).find(|(found, _)| *found == id).map(|(_, body)| body)
}

fn count(bytes: &[u8]) -> u64 {
    bytes.iter().take(8).fold(0, |sum, byte| sum << 8 | *byte as u64)
}

fn wrapped(id: u64, body: &[u8]) -> Vec<u8> {
    let name = id.to_be_bytes();
    let from = name.iter().position(|byte| *byte != 0).unwrap_or(7);
    let mut made = name[from..].to_vec();
    made.extend((body.len() as u64 | 1 << 56).to_be_bytes());
    made.extend(body);
    made
}

fn places(window: &mut Window, start: u64) -> Got<Vec<(u64, u64)>> {
    let mut found: Vec<(u64, u64)> = Vec::new();
    let mut lists = Vec::new();
    let mut at = start;
    while at < window.bytes.length() && found.len() < MOST_PARTS {
        let next = window.element(at)?;
        found.push((next.id, at));
        if next.id == SEEK_HEAD {
            lists.push(at);
            if lists.len() == 1 {
                found.extend(listed(window, at, start)?);
                if [INFO, TRACKS, CUES].iter().all(|id| found.iter().any(|(other, _)| other == id)) {
                    return Ok(found);
                }
            }
        }
        match next.to.filter(|_| next.id != CLUSTER) {
            Some(to) => at = to,
            None => break,
        }
    }
    let second = found.iter().find(|(id, at)| *id == SEEK_HEAD && !lists.contains(at)).copied();
    if let Some((_, at)) = second {
        found.extend(listed(window, at, start)?);
    }
    Ok(found)
}

fn listed(window: &mut Window, at: u64, start: u64) -> Got<Vec<(u64, u64)>> {
    let list = window.element(at)?;
    let body = window.body(&list, MOST_HEAD)?;
    let entries = parts(&body).filter(|(id, _)| *id == SEEK);
    let read = |entry: &[u8]| {
        let (id, place) = (count(part(entry, SEEK_ID)?), count(part(entry, SEEK_POSITION)?));
        Some((id, start.checked_add(place)?))
    };
    let length = window.bytes.length();
    Ok(entries.filter_map(|(_, entry)| read(entry)).filter(|(_, at)| *at < length).collect())
}

fn film(tracks: &[u8]) -> Option<(u64, &[u8])> {
    let films = || {
        parts(tracks)
            .filter(|(id, _)| *id == TRACK)
            .map(|(_, body)| body)
            .filter(|body| part(body, TRACK_TYPE).map(count) == Some(1))
    };
    let chosen = films().find(|body| part(body, TRACK_DEFAULT).is_none_or(|flag| count(flag) != 0));
    let body = chosen.or_else(|| films().next())?;
    Some((count(part(body, TRACK_NUMBER)?), body))
}

fn read_index(window: &mut Window) -> Got<Option<Index>> {
    let length = window.bytes.length();
    let mark = window.element(0).ok().filter(|mark| mark.id == EBML);
    let Some(mark) = mark else { return Ok(None) };
    let mut head = window.all(&mark, MOST_HEAD)?;
    let segment = window.element(mark.to.context("the episode's start is broken")?)?;
    if segment.id != SEGMENT {
        return Ok(None);
    }
    let start = segment.from;
    let places = places(window, start)?;
    let place = |id: u64| places.iter().find(|(other, _)| *other == id).map(|(_, at)| *at);
    let (Some(info), Some(tracks), Some(cues)) = (place(INFO), place(TRACKS), place(CUES)) else {
        return Ok(None);
    };
    let info = window.element(info)?;
    let info = window.body(&info, MOST_HEAD)?;
    let scale = part(&info, TIME_SCALE).map(count).filter(|scale| *scale > 0).unwrap_or(1_000_000);
    let tracks = window.element(tracks)?;
    let tracks = window.body(&tracks, MOST_HEAD)?;
    let Some((track, about)) = film(&tracks) else { return Ok(None) };
    let cues = window.element(cues)?;
    if cues.id != CUES {
        return Ok(None);
    }
    let cues = window.body(&cues, MOST_INDEX)?;
    let mut keys = keys(&cues, track, scale, start);
    keys.retain(|key| key.cluster.checked_add(key.inside.unwrap_or(0)).is_some_and(|place| place < length));
    let Some(first) = keys.first() else { return Ok(None) };
    if first.at > LATEST_START {
        let began = began(window, start)? as f64 * scale as f64 / 1e9;
        keys.iter_mut().for_each(|key| key.at = (key.at - began).max(0.));
    }
    head.extend([0x18, 0x53, 0x80, 0x67, 0x01, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF]);
    head.extend(wrapped(INFO, &info));
    head.extend(wrapped(TRACKS, &wrapped(TRACK, about)));
    Ok(Some(Index { head, track, keys, length }))
}

fn began(window: &mut Window, start: u64) -> Got<u64> {
    let mut at = start;
    for _ in 0..MOST_PARTS {
        let next = window.element(at)?;
        if next.id == CLUSTER {
            return Ok(window.clock(&next)?.0);
        }
        at = next.to.context("the episode's start is broken")?;
    }
    Err(anyhow!("the episode's start is broken").into())
}

fn keys(cues: &[u8], track: u64, scale: u64, start: u64) -> Vec<Key> {
    let cue = |body: &[u8]| {
        let ticks = count(part(body, CUE_TIME)?);
        let (_, place) = parts(body)
            .filter(|(id, _)| *id == CUE_PLACES)
            .find(|(_, place)| part(place, CUE_TRACK).map(count) == Some(track))?;
        Some(Key {
            at: ticks as f64 * scale as f64 / 1e9,
            ticks,
            cluster: start.checked_add(count(part(place, CUE_CLUSTER)?))?,
            inside: part(place, CUE_INSIDE).map(count).filter(|inside| *inside < MOST_PICTURE * 4),
        })
    };
    let mut keys: Vec<Key> =
        parts(cues).filter(|(id, _)| *id == CUE).filter_map(|(_, body)| cue(body)).take(MOST_PARTS).collect();
    keys.sort_by_key(|key| key.ticks);
    keys.dedup_by_key(|key| key.ticks);
    keys
}

fn block(bytes: &[u8], track: u64) -> Option<(i64, u8)> {
    let (own, size) = number(bytes, false)?;
    let after = bytes.get(size..size + 3)?;
    (own == track).then(|| (i16::from_be_bytes([after[0], after[1]]) as i64, after[2]))
}

impl Index {
    fn nearest(&self, seconds: f64) -> usize {
        let after = self.keys.partition_point(|key| key.at < seconds).min(self.keys.len() - 1);
        let before = after.saturating_sub(1);
        let far = |at: usize| (self.keys[at].at - seconds).abs();
        if far(before) <= far(after) { before } else { after }
    }

    fn may(&self, arrived: &Arrived, from: u64, to: u64) -> bool {
        let Arrived::Parts { spans, playing } = arrived else {
            return holds(arrived, from, to);
        };
        let front = self.keys[self.keys.partition_point(|key| key.at <= *playing).saturating_sub(1)].cluster;
        let far = (to + STREAM_AHEAD).min(self.length);
        spans.iter().any(|span| {
            let inside = |from: u64, to: u64| span.0 <= from && to <= span.1;
            inside(from, far) || (inside(from, to) && inside(front, front + 1))
        })
    }

    fn cut(&self, window: &mut Window, key: &Key) -> Got<Vec<u8>> {
        let cluster = window.element(key.cluster)?;
        if cluster.id != CLUSTER {
            return Err(anyhow!("the episode's list of pictures is wrong").into());
        }
        let end = cluster.to.unwrap_or(self.length).min(self.length);
        let (clock, mut at) = window.clock(&cluster)?;
        let told = key.inside.map(|inside| cluster.from + inside).filter(|told| *told < end);
        let mut found = None;
        if let Some(told) = told {
            found = self.key_block(window, told, clock, key)?;
        }
        while found.is_none() && at < end {
            found = self.key_block(window, at, clock, key)?;
            let next = window.element(at)?;
            if next.id == CLUSTER {
                break;
            }
            at = next.to.context("a part of the episode is broken")?;
        }
        let found = window.all(&found.context("this picture isn't where it should be")?, MOST_PICTURE)?;
        let mut inner = wrapped(TIMESTAMP, &clock.to_be_bytes());
        inner.extend(found);
        let mut file = self.head.clone();
        file.extend(wrapped(CLUSTER, &inner));
        Ok(file)
    }

    fn key_block(&self, window: &mut Window, at: u64, clock: u64, key: &Key) -> Got<Option<Element>> {
        let next = window.element(at)?;
        let due = |shift: i64| clock.saturating_add_signed(shift) >= key.ticks;
        let Some(to) = next.to else { return Ok(None) };
        if next.id == SIMPLE_BLOCK {
            let start = window.take(next.from, to.min(next.from + 12))?;
            let whole = block(start, self.track).is_some_and(|(shift, flags)| due(shift) && flags & KEY_FLAG != 0);
            return Ok(whole.then_some(next));
        }
        if next.id == BLOCK_GROUP {
            let body = window.body(&next, MOST_PICTURE)?;
            let whole = part(&body, REFERENCE).is_none()
                && part(&body, BLOCK).and_then(|body| block(body, self.track)).is_some_and(|(shift, _)| due(shift));
            return Ok(whole.then_some(next));
        }
        Ok(None)
    }
}

fn as_address(file: &[u8]) -> String {
    const LETTERS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut text = String::with_capacity(file.len() / 3 * 4 + 40);
    text.push_str("data:video/x-matroska;base64,");
    for three in file.chunks(3) {
        let byte = |at: usize| three.get(at).copied().unwrap_or(0) as u32;
        let all = byte(0) << 16 | byte(1) << 8 | byte(2);
        for at in 0..4 {
            let letter = LETTERS[(all >> (18 - 6 * at) & 63) as usize];
            text.push(if at <= three.len() { letter as char } else { '=' });
        }
    }
    text
}

struct Sheet<'a> {
    bytes: &'a [u8],
    stride: usize,
    wide: bool,
}

impl Sheet<'_> {
    fn at(&self, x: usize, y: usize) -> u32 {
        if self.wide {
            let at = y * self.stride + x * 2;
            u16::from_le_bytes([self.bytes[at], self.bytes[at + 1]]) as u32
        } else {
            self.bytes[y * self.stride + x] as u32
        }
    }
}

fn shares(from: usize, size: usize, into: usize) -> Vec<(usize, usize, usize)> {
    (0..into)
        .map(|at| {
            let first = from + at * size / into;
            let last = (from + (at + 1) * size / into).max(first + 1);
            (first, last, (last - first).div_ceil(TAKEN))
        })
        .collect()
}

fn shrink(sheet: &Sheet, area: [usize; 4], size: (u32, u32), top: f32) -> Vec<f32> {
    let across = shares(area[0], area[2], size.0 as usize);
    let down = shares(area[1], area[3], size.1 as usize);
    let mut made = Vec::with_capacity(across.len() * down.len());
    for (first, last, step) in &down {
        for (left, right, stride) in &across {
            let (mut sum, mut seen) = (0, 0);
            for y in (*first..*last).step_by(*step) {
                for x in (*left..*right).step_by(*stride) {
                    sum += sheet.at(x, y);
                    seen += 1;
                }
            }
            made.push(sum as f32 / (seen as f32 * top));
        }
    }
    made
}

fn fitted(shape: f64, room: (u32, u32)) -> (u32, u32) {
    let (width, height) = (room.0.clamp(16, WIDEST) as f64, room.1.clamp(16, WIDEST) as f64);
    let (wide, high) = if width / height > shape { (height * shape, height) } else { (width, width / shape) };
    (wide.round().max(1.) as u32, high.round().max(1.) as u32)
}

fn weights(look: &Look) -> (f32, f32) {
    let bright = matches!(look.transfer, PQ | HLG);
    match look.matrix {
        1 => (0.2126, 0.0722),
        4 => (0.30, 0.11),
        5 | 6 => (0.299, 0.114),
        7 => (0.212, 0.087),
        9 | 10 => (0.2627, 0.0593),
        _ if bright => (0.2627, 0.0593),
        _ if look.shown_height > 576 || look.shown_width > 1024 => (0.2126, 0.0722),
        _ => (0.299, 0.114),
    }
}

fn paint(look: &Look, at: f64, room: (u32, u32)) -> Result<Still> {
    ensure!(look.dolby_only == 0 && !OTHER_COLORS.contains(&look.matrix), "these colours can't be shown");
    ensure!(look.texture.is_null() && look.shown_width > 0 && look.shown_height > 0, "the picture has no size");
    ensure!((8..=16).contains(&look.depth), "this picture can't be shown");
    let size = fitted(look.shown_width as f64 * look.shape / look.shown_height as f64, room);
    let top = ((1u32 << look.depth) - 1) as f32;
    let mut planes = Vec::with_capacity(3);
    for plane in 0..3 {
        let (x, y) = if plane == 0 { (0, 0) } else { (look.chroma_x, look.chroma_y) };
        ensure!(!look.planes[plane].is_null() && look.strides[plane] > 0, "the picture is incomplete");
        let halved = |side: i32, by: i32| ((side + (1 << by) - 1) >> by).max(1) as usize;
        let (left, up) = ((look.left >> x) as usize, (look.top >> y) as usize);
        let (width, height) = (halved(look.shown_width, x), halved(look.shown_height, y));
        let (wide, stride) = (look.depth > 8, look.strides[plane] as usize);
        let row = (left + width) * if wide { 2 } else { 1 };
        ensure!(row <= stride, "the picture is incomplete");
        let length = (up + height - 1) * stride + row;
        let bytes = unsafe { std::slice::from_raw_parts(look.planes[plane], length) };
        planes.push(shrink(&Sheet { bytes, stride, wide }, [left, up, width, height], size, top));
    }
    let unit = (1u32 << (look.depth - 8)) as f32;
    let (black, light, tint) = match look.full_range {
        0 => (16. * unit / top, top / (219. * unit), top / (224. * unit)),
        _ => (0., 1., 1.),
    };
    let middle = 128. * unit / top;
    let (red, blue) = weights(look);
    let green = 1. - red - blue;
    let glow = matches!(look.transfer, PQ | HLG).then(|| Glow::new(look.transfer == HLG));
    let mut colors: Vec<[f32; 3]> = (0..planes[0].len())
        .map(|at| {
            let y = (planes[0][at] - black) * light;
            let (u, v) = ((planes[1][at] - middle) * tint, (planes[2][at] - middle) * tint);
            let (r, b) = (y + 2. * (1. - red) * v, y + 2. * (1. - blue) * u);
            [r, (y - red * r - blue * b) / green, b].map(|part| part.clamp(0., 1.))
        })
        .collect();
    if let Some(glow) = glow {
        glow.flatten(&mut colors, limit(look));
    }
    let pixels = colors.iter().flat_map(|[r, g, b]| {
        let byte = |part: f32| (part * 255. + 0.5) as u8;
        [byte(*b), byte(*g), byte(*r), 255]
    });
    Ok(Still { at, width: size.0, height: size.1, pixels: pixels.collect() })
}

struct Glow {
    lights: Vec<f32>,
    curve: Vec<f32>,
    hlg: bool,
}

fn limit(look: &Look) -> f32 {
    let nits = if look.transfer == HLG { 1000. } else { 10000. };
    to_pq(nits / 10000.)
}

fn to_pq(light: f32) -> f32 {
    let p = light.clamp(0., 1.).powf(2610. / 16384.);
    ((3424. / 4096. + 2413. / 128. * p) / (1. + 2392. / 128. * p)).powf(2523. / 32.)
}

fn from_pq(code: f32) -> f32 {
    let p = code.clamp(0., 1.).powf(32. / 2523.);
    ((p - 3424. / 4096.).max(0.) / (2413. / 128. - 2392. / 128. * p)).powf(16384. / 2610.)
}

fn from_hlg(code: f32) -> f32 {
    if code <= 0.5 { code * code / 3. } else { (((code - 0.5599107) / 0.17883277).exp() + 0.28466892) / 12. }
}

fn eased(code: f32, top: f32, most: f32) -> f32 {
    let knee = 2. * most - top;
    if top <= most || code <= knee {
        return code.min(most);
    }
    let room = top - knee;
    let x = ((code - knee) / room).min(1.);
    (knee + room * (x - x * x / 2.)).clamp(0., most)
}

fn across(rows: &Rows, part: [f32; 3]) -> [f32; 3] {
    rows.map(|row| row[0] * part[0] + row[1] * part[1] + row[2] * part[2])
}

fn to_tint(light: [f32; 3]) -> [f32; 3] {
    across(&TO_TINT, across(&TO_CONES, light).map(to_pq))
}

fn hull(code: f32) -> f32 {
    code * (code - 3.) * (code - 3.)
}

fn recoded(tint: [f32; 3], code: f32) -> [f32; 3] {
    let scale = hull(code) / hull(tint[0]).max(1e-6);
    [code, tint[1] * scale, tint[2] * scale]
}

fn highest(light: [f32; 3]) -> f32 {
    light[0].max(light[1]).max(light[2])
}

fn outside(light: [f32; 3]) -> f32 {
    (highest(light) - GRAZE).max(-light[0].min(light[1]).min(light[2]))
}

impl Glow {
    const CODES: usize = 1023;
    const STEPS: usize = 4096;

    fn new(hlg: bool) -> Self {
        let curve = if hlg { from_hlg } else { from_pq };
        let list = |curve: fn(f32) -> f32, last: usize| (0..=last).map(|at| curve(at as f32 / last as f32)).collect();
        Self { lights: list(curve, Self::CODES), curve: list(from_pq, Self::STEPS), hlg }
    }

    fn light(&self, color: [f32; 3]) -> [f32; 3] {
        let light = color.map(|code| self.lights[(code * Self::CODES as f32 + 0.5) as usize]);
        if !self.hlg {
            return light;
        }
        let whole = 0.2627 * light[0] + 0.6780 * light[1] + 0.0593 * light[2];
        light.map(|part| 0.1 * part * whole.max(1e-9).powf(0.2))
    }

    fn unpacked(&self, code: f32) -> f32 {
        let place = code.clamp(0., 1.) * Self::STEPS as f32;
        let at = (place as usize).min(Self::STEPS - 1);
        self.curve[at] + (self.curve[at + 1] - self.curve[at]) * (place - at as f32)
    }

    fn shown(&self, tint: [f32; 3], amount: f32) -> [f32; 3] {
        let cones = across(&FROM_TINT, [tint[0], tint[1] * amount, tint[2] * amount]);
        let light = across(&FROM_CONES, cones.map(|code| self.unpacked(code)));
        across(&TO_PLAIN, light).map(|part| part / PAPER)
    }

    fn dimmed(&self, tint: [f32; 3]) -> [f32; 3] {
        let over = highest(self.shown(tint, 1.));
        if over <= 1. {
            return tint;
        }
        let lower = to_pq(self.unpacked(tint[0]) / over);
        recoded(tint, tint[0] + (lower - tint[0]) * DIMMING)
    }

    fn within(&self, tint: [f32; 3]) -> [f32; 3] {
        let (mut low, mut high) = (0., 1. / (1. - SOFT));
        let mut over = outside(self.shown(tint, high));
        if over <= 0. {
            return self.shown(tint, 1.);
        }
        let mut under = outside(self.shown(tint, 0.)).min(0.);
        for _ in 0..HALVINGS {
            let middle = (low + high) / 2.;
            let there = outside(self.shown(tint, middle));
            if there > 0. {
                (high, over) = (middle, there);
            } else {
                (low, under) = (middle, there);
            }
        }
        let edge = low + (high - low) * under / (under - over);
        let far = (1. / edge.max(1e-4) - 1. + SOFT).max(0.);
        self.shown(tint, ((1. - SOFT + SOFT * far / (SOFT + far)) * edge).min(1.))
    }

    fn flatten(&self, colors: &mut [[f32; 3]], limit: f32) {
        for color in colors.iter_mut() {
            *color = to_tint(self.light(*color));
        }
        let mut codes: Vec<f32> = colors.iter().map(|tint| tint[0]).collect();
        let place = (codes.len() as f64 * BLINKS) as usize;
        let top = codes.select_nth_unstable_by(place, |one, two| two.total_cmp(one)).1.min(limit);
        let most = to_pq(PAPER);
        for color in colors.iter_mut() {
            let tint = if top > most { recoded(*color, eased(color[0], top, most)) } else { *color };
            let tint = self.dimmed([tint[0].min(most), tint[1], tint[2]]);
            *color = self.within(tint).map(|part| part.clamp(0., 1.).powf(1. / 2.4));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn index(times: &[f64]) -> Arc<Index> {
        let keys = times.iter().enumerate().map(|(at, time)| Key {
            at: *time,
            ticks: (*time * 1000.) as u64,
            cluster: at as u64 * (10 << 20),
            inside: Some(0),
        });
        Arc::new(Index { head: Vec::new(), track: 1, keys: keys.collect(), length: times.len() as u64 * (10 << 20) })
    }

    fn still(at: f64, size: usize) -> Still {
        Still { at, width: 1, height: 1, pixels: vec![0; size] }
    }

    fn look(depth: i32, full: bool, matrix: i32) -> Look {
        let mut look: Look = unsafe { std::mem::zeroed() };
        (look.width, look.height, look.shown_width, look.shown_height) = (64, 36, 64, 36);
        (look.shape, look.depth, look.chroma_x, look.chroma_y) = (1., depth, 1, 1);
        (look.matrix, look.transfer, look.full_range) = (matrix, 1, full as i32);
        look
    }

    fn painted(mut look: Look, yuv: [u16; 3]) -> [u8; 3] {
        let wide = look.depth > 8;
        let sheets = yuv.map(|code| match wide {
            true => code.to_le_bytes().repeat(64 * 36),
            false => vec![code as u8; 64 * 36],
        });
        look.planes = [sheets[0].as_ptr(), sheets[1].as_ptr(), sheets[2].as_ptr()];
        look.strides = [if wide { 128 } else { 64 }; 3];
        let still = paint(&look, 0., (32, 32)).unwrap();
        assert_eq!((still.width, still.height, still.pixels.len()), (32, 18, 32 * 18 * 4));
        [still.pixels[2], still.pixels[1], still.pixels[0]]
    }

    fn close(got: [u8; 3], want: [u8; 3]) {
        assert!(got.iter().zip(want).all(|(got, want)| got.abs_diff(want) <= 1), "{got:?} is not {want:?}");
    }

    #[test]
    fn colours_come_out_right_in_every_format() {
        close(painted(look(8, false, 1), [16, 128, 128]), [0; 3]);
        close(painted(look(8, false, 1), [235, 128, 128]), [255; 3]);
        close(painted(look(8, false, 1), [63, 102, 240]), [255, 0, 0]);
        close(painted(look(8, false, 6), [81, 90, 240]), [255, 0, 0]);
        close(painted(look(10, false, 1), [940, 512, 512]), [255; 3]);
        close(painted(look(8, true, 1), [255, 128, 128]), [255; 3]);
        close(painted(look(8, true, 1), [0, 128, 128]), [0; 3]);
    }

    #[test]
    fn bright_films_are_brought_down_to_a_plain_screen() {
        let mut film = look(10, false, 9);
        film.transfer = PQ;
        let gray = |nits: f32| (64. + 876. * to_pq(nits / 10000.)).round() as u16;
        close(painted(film, [64, 512, 512]), [0; 3]);
        let [paper, _, _] = painted(film, [gray(203.), 512, 512]);
        assert!(paper >= 253, "{paper}");
        let [high, _, _] = painted(film, [gray(4000.), 512, 512]);
        assert!(high >= 250, "{high}");
        assert!((from_pq(to_pq(0.02)) - 0.02).abs() < 1e-4);
        assert_eq!((eased(0.9, 0.9, 0.6), eased(0.2, 0.9, 0.6)), (0.6, 0.2));
    }

    #[test]
    fn colours_too_strong_for_a_plain_screen_get_softer_and_keep_their_kind() {
        let glow = Glow::new(false);
        let mut colors = [[to_pq(PAPER), 0., 0.], [0., to_pq(PAPER / 4.), 0.], [to_pq(PAPER / 9.); 3]];
        glow.flatten(&mut colors, 1.);
        let [red, green, gray] = colors;
        assert!(red[0] > 0.8 && red[1] < 0.5 * red[0] && red[2] < 0.5 * red[0], "{red:?}");
        assert!(green[1] > green[0] && green[1] > green[2], "{green:?}");
        assert!(gray.iter().all(|part| (part - (1f32 / 9.).powf(1. / 2.4)).abs() < 0.01), "{gray:?}");
    }

    #[test]
    fn unknown_colours_are_refused() {
        assert!(paint(&look(10, false, 15), 0., (32, 32)).is_err());
        assert!(paint(&look(8, false, 1), 0., (32, 32)).is_err());
    }

    #[test]
    fn the_nearest_picture_may_come_later() {
        let index = index(&[0., 10., 20.]);
        assert_eq!([0., 4., 6., 14.9, 15.1, 99.].map(|at| index.nearest(at)), [0, 0, 1, 1, 2, 2]);
    }

    #[test]
    fn pictures_beside_the_pointer_come_closest_first() {
        let plan = Plan::Keys(index(&[0., 10., 20., 30.]));
        assert_eq!(plan.beside(11.), [20., 0., 30.]);
        assert_eq!(Plan::Steps(30.).beside(15.), [25., 5.]);
        assert!(Plan::Unknown.beside(15.).is_empty());
    }

    #[test]
    fn only_parts_that_arrived_are_read_and_nothing_after_them_is_asked_for() {
        let index = index(&[0., 10., 20., 30., 40., 50., 60., 70.]);
        let piece = 10 << 20;
        let parts = |spans: &[(u64, u64)], playing| Arrived::Parts { spans: spans.to_vec(), playing };
        let far = parts(&[(0, piece), (3 * piece, 6 * piece)], 0.);
        assert!(index.may(&far, 3 * piece, 4 * piece));
        assert!(!index.may(&far, 5 * piece, 5 * piece + 1));
        assert!(!index.may(&far, 2 * piece, 2 * piece + 1));
        assert!(index.may(&far, 0, 100));
        assert!(index.may(&parts(&[(3 * piece, 6 * piece)], 35.), 5 * piece, 6 * piece));
        assert!(index.may(&parts(&[(6 * piece, 8 * piece)], 0.), 7 * piece, 8 * piece));
        assert!(!index.may(&Arrived::Unknown, 0, 1) && index.may(&Arrived::Whole, 0, 1));
    }

    #[test]
    fn the_newest_wish_comes_first_and_calm_stops_the_rest() {
        let mut state = State { plan: Plan::Keys(index(&[0., 10., 20.])), arrived: Arrived::Whole, ..State::default() };
        assert_eq!(state.next(), None);
        state.wish = Some(11.);
        assert_eq!(state.next(), Some((10., true)));
        assert_eq!(state.answer(11.), Preview::Soon(None));
        state.stills.keep(10., still(10., 4), 11.);
        assert_eq!(state.next(), Some((20., false)));
        assert!(matches!(state.answer(11.), Preview::Ready(_)));
        assert!(matches!(state.answer(19.), Preview::Soon(Some(_))));
        state.failed.push((20., Instant::now()));
        assert_eq!(state.next(), Some((0., false)));
        assert!(matches!(state.answer(19.), Preview::Away(Some(_))));
        state.calm = true;
        assert_eq!(state.next(), None);
    }

    #[test]
    fn far_pictures_make_room_for_near_ones() {
        let mut stills = Stills::default();
        for at in 0..5 {
            stills.keep(at as f64, still(at as f64, MOST_STILLS / 3), at as f64);
        }
        assert_eq!(stills.0.len(), 3);
        assert!(stills.get(4.).is_some() && stills.get(0.).is_none());
        stills.keep(4.5, still(4., 1), 4.);
        assert!(stills.get(4.3).is_some() && stills.0.len() == 3);
    }

    #[test]
    fn numbers_and_parts_are_read_as_written() {
        assert_eq!(number(&[0x81], false), Some((1, 1)));
        assert_eq!(number(&[0x40, 0x02], false), Some((2, 2)));
        assert_eq!(number(&[0x1A, 0x45, 0xDF, 0xA3], true), Some((EBML, 4)));
        assert_eq!(number(&[0x40], false), None);
        assert_eq!(number(&[0], false), None);
        let made = [wrapped(CUE_TIME, &[1, 0]), wrapped(CUE_TRACK, &[7])].concat();
        let read: Vec<_> = parts(&made).map(|(id, body)| (id, count(body))).collect();
        assert_eq!(read, [(CUE_TIME, 256), (CUE_TRACK, 7)]);
        assert_eq!(parts(&made[..made.len() - 1]).count(), 1);
        assert_eq!(element(&[0x1F, 0x43, 0xB6, 0x75, 0xFF], 5).unwrap().to, None);
        assert_eq!(element(&[0xA3, 0x01, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF], 0).unwrap().to, None);
    }

    #[test]
    fn the_list_of_pictures_belongs_to_the_film() {
        let place = |track: u8, cluster: u8| {
            wrapped(CUE_PLACES, &[wrapped(CUE_TRACK, &[track]), wrapped(CUE_CLUSTER, &[cluster])].concat())
        };
        let cue = |time: u16, place: Vec<u8>| wrapped(CUE, &[wrapped(CUE_TIME, &time.to_be_bytes()), place].concat());
        let cues = [cue(9000, place(1, 9)), cue(4000, place(1, 5)), cue(5000, place(2, 6))].concat();
        let found = keys(&cues, 1, 1_000_000, 100);
        assert_eq!(found.iter().map(|key| (key.at, key.cluster)).collect::<Vec<_>>(), [(4., 105), (9., 109)]);
    }

    #[test]
    fn a_film_that_begins_late_is_measured_from_the_start_of_the_file() {
        let clock = wrapped(TIMESTAMP, &600_000u32.to_be_bytes());
        let file = [wrapped(INFO, &[]), wrapped(CLUSTER, &clock), wrapped(CLUSTER, &[])].concat();
        let place = std::env::temp_dir().join(format!("yoru-preview-{}", std::process::id()));
        std::fs::write(&place, &file).unwrap();
        let bytes = Bytes::Disk(File::open(&place).unwrap(), file.len() as u64);
        let found = began(&mut Window::new(&bytes, &|_, _| true), 0);
        drop(bytes);
        std::fs::remove_file(&place).unwrap();
        assert_eq!(found.unwrap(), 600_000);
    }

    #[test]
    fn addresses_carry_any_bytes() {
        let text = |bytes: &[u8]| as_address(bytes).split_once(',').unwrap().1.to_string();
        assert_eq!(text(b"Man"), "TWFu");
        assert_eq!(text(b"Ma"), "TWE=");
        assert_eq!(text(b"M"), "TQ==");
        assert_eq!(quiet("http://a/b"), "http://a/b?warm=1");
        assert_eq!(quiet("http://a/b?c=1"), "http://a/b?c=1&warm=1");
    }

    #[test]
    fn the_picture_fits_its_box() {
        assert_eq!(fitted(16. / 9., (320, 180)), (320, 180));
        assert_eq!(fitted(2.4, (320, 180)), (320, 133));
        assert_eq!(fitted(4. / 3., (320, 180)), (240, 180));
    }
}
