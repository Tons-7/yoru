use std::collections::VecDeque;
use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::{Builder, JoinHandle};
use std::time::{Duration, Instant};

use anyhow::{Context as _, Error, Result, bail, ensure};
use log::{info, warn};

use super::State;
use super::av::{Decoder, Fed, Feed, Kind, Media, Mixer, Packet, Read, TitleDecoder, Track};
use super::choose::{self, Voice, Wanted, WithDub};
use super::letters::{Letters, Script};
use super::phone::{Codec, Phone, Taken};
use super::rules::{self, Fill, FilmShape, Step};
use super::sound::{Shared, Speaker};
use super::tones::Tones;

const NAP: Duration = Duration::from_millis(4);
const REST: Duration = Duration::from_millis(60);
const READ_REST: Duration = Duration::from_millis(40);
const LET_GO: Duration = Duration::from_millis(800);
const SPEAKER_AGAIN: Duration = Duration::from_secs(2);
const SPEAKER_WAKES: Duration = Duration::from_secs(5);
const SPEAKER_TRIES: u32 = 2;
const READ_AGAIN: Duration = Duration::from_millis(700);
const READ_TRIES: u32 = 4;
const CODEC_TRIES: usize = 3;
const OWN_AFTER: usize = 2;
const CODEC_MEMORY: Duration = Duration::from_secs(20);
const REPORT: Duration = Duration::from_secs(10);
const PLAIN_RATE: u32 = 48000;
const ROUNDS: usize = 64;
const SILENCE: f64 = 0.5;
const STANDARD: u32 = 576;

struct Inside<W> {
    quit: bool,
    playing: bool,
    resting: bool,
    turn: u64,
    target: f64,
    shape: Option<Arc<FilmShape>>,
    sound: bool,
    packets: VecDeque<Fed>,
    weight: usize,
    read_to: f64,
    read_over: bool,
    sound_over: bool,
    landed: bool,
    dry: bool,
    ended: bool,
    window: Option<W>,
    window_turn: u64,
    window_seen: u64,
    length: f64,
    title: String,
    trouble: Option<String>,
    late: u64,
    dropped: u64,
}

pub(super) struct Core<P: Phone> {
    inside: Mutex<Inside<P::Window>>,
    change: Condvar,
    pub(super) sound: Arc<Shared>,
    stop: Arc<AtomicI32>,
    letters: Arc<Letters<P>>,
}

pub struct Film<P: Phone> {
    pub(super) core: Arc<Core<P>>,
    threads: Vec<JoinHandle<()>>,
}

struct Ears {
    track: i32,
    decoder: Decoder,
    mixer: Mixer,
    speaker: Option<Speaker>,
    tried: Instant,
    asleep: bool,
    next: f64,
}

struct Reader {
    source: Source,
    media: Media,
    film: i32,
    feed: Feed,
    ears: Option<Ears>,
    titles: Option<(i32, TitleDecoder)>,
    turn: u64,
    failed: u32,
}

struct Eyes<C> {
    codec: Option<C>,
    turn: u64,
    window_turn: u64,
    used: bool,
    held: Option<(usize, f64)>,
    fed_all: bool,
    seen_all: bool,
    seen_until: f64,
    shown: Instant,
    failures: Vec<Instant>,
    own: bool,
    silent: Option<Instant>,
    deaf: u32,
}

fn wanted() -> Wanted {
    Wanted { languages: vec!["en".to_string()], with_dub: WithDub::Signs, voice: Voice::Sub }
}

fn film_track(tracks: &[Track]) -> Option<i32> {
    let films = || tracks.iter().filter(|track| track.kind == Kind::Video);
    films().find(|track| track.default).or_else(|| films().next()).map(|track| track.index)
}

fn file_name(source: &str) -> String {
    if source.starts_with("http") {
        return String::new();
    }
    let name = source.rsplit(['/', '\\']).next().unwrap_or(source);
    name.rsplit_once('.').map_or(name, |(name, _)| name).to_string()
}

impl<P: Phone> Core<P> {
    fn lock(&self) -> MutexGuard<'_, Inside<P::Window>> {
        self.inside.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn nap(&self, inside: MutexGuard<'_, Inside<P::Window>>, most: Duration) {
        drop(self.change.wait_timeout(inside, most).unwrap_or_else(PoisonError::into_inner));
    }

    fn ahead(&self) -> f64 {
        self.sound.ring.lock().unwrap_or_else(PoisonError::into_inner).seconds()
    }

    fn held_back(&self) -> Option<f64> {
        if self.sound.absent.load(Ordering::Acquire) || self.sound.lost.load(Ordering::Acquire) {
            return None;
        }
        let ring = self.sound.ring.lock().unwrap_or_else(PoisonError::into_inner);
        let ahead = ring.seconds();
        rules::held_back(self.sound.clock.now(), ring.end() - ahead, ahead)
    }

    fn now(&self) -> f64 {
        self.held_back().unwrap_or_else(|| self.sound.clock.now())
    }

    fn go(&self, inside: &mut Inside<P::Window>, seconds: f64) {
        let target = rules::place(seconds, inside.length);
        inside.turn += 1;
        inside.target = target;
        inside.packets.clear();
        (inside.weight, inside.read_to) = (0, target);
        (inside.read_over, inside.sound_over) = (false, false);
        (inside.landed, inside.dry, inside.ended) = (false, false, false);
        if inside.shape.is_some() {
            self.stop.store(1, Ordering::Release);
        }
        self.sound.ring.lock().unwrap_or_else(PoisonError::into_inner).clear(target);
        self.sound.clock.jump(target);
        self.change.notify_all();
    }

    fn place(&self, inside: &Inside<P::Window>) -> f64 {
        if inside.ended && inside.length > 0. {
            inside.length
        } else if !inside.landed {
            inside.target
        } else {
            rules::place(self.now(), inside.length)
        }
    }

    fn fail(&self, why: String) {
        let mut inside = self.lock();
        if inside.quit || inside.trouble.is_some() {
            return;
        }
        warn!("{why}");
        inside.trouble = Some(why);
        inside.playing = false;
        self.sound.clock.run(false);
        self.change.notify_all();
        drop(inside);
        P::changed();
    }

    fn state(&self) -> State {
        let inside = self.lock();
        let still = !self.sound.clock.running() || self.held_back().is_some();
        let stuck = !inside.landed || (inside.playing && still);
        State {
            open: true,
            playing: inside.playing,
            waiting: stuck && inside.trouble.is_none() && !inside.ended,
            at_ms: (self.place(&inside) * 1000.).round() as i64,
            length_ms: (inside.length * 1000.).round() as i64,
            late: inside.late,
            dropped: inside.dropped,
            title: inside.title.clone(),
            trouble: inside.trouble.clone(),
        }
    }

    fn read_film(&self, source: Source) {
        let read = Reader::open(self, source).and_then(|mut reader| reader.run(self));
        if let Err(error) = read {
            self.fail(format!("{error:#}"));
        }
    }

    fn show_film(&self) {
        let mut eyes = Eyes::<P::Codec> {
            codec: None,
            turn: 0,
            window_turn: 0,
            used: false,
            held: None,
            fed_all: false,
            seen_all: false,
            seen_until: 0.,
            shown: Instant::now(),
            failures: Vec::new(),
            own: false,
            silent: None,
            deaf: 0,
        };
        let mut told = (false, false, false);
        let mut reported = Instant::now();
        while let Some(rest) = eyes.turn(self) {
            let inside = self.lock();
            let now = (inside.playing, self.sound.clock.running(), inside.landed);
            if reported.elapsed() > REPORT && now.1 {
                reported = Instant::now();
                info!(
                    "at {:.1} s, {} late, {} dropped, sound {:.2} s ahead, picture {:.2} s ahead",
                    self.now(),
                    inside.late,
                    inside.dropped,
                    self.ahead(),
                    inside.read_to - self.now()
                );
            }
            if now != told {
                told = now;
                drop(inside);
                P::changed();
            } else if !rest.is_zero() && !inside.quit {
                self.nap(inside, rest);
            }
        }
    }
}

impl<C: Codec> Eyes<C> {
    fn begin(&mut self, turn: u64, target: f64) {
        self.turn = turn;
        self.held = None;
        self.seen_until = target;
        (self.used, self.fed_all, self.seen_all) = (false, false, false);
    }

    fn turn<P: Phone<Codec = C, Window = C::Window>>(&mut self, core: &Core<P>) -> Option<Duration> {
        let mut inside = core.lock();
        if inside.quit {
            return None;
        }
        if inside.window_turn != self.window_turn {
            self.window_turn = inside.window_turn;
            drop(inside);
            self.held = None;
            self.codec = None;
            inside = core.lock();
            inside.window_seen = self.window_turn;
            core.sound.clock.run(false);
            core.change.notify_all();
            return Some(Duration::ZERO);
        }
        if inside.trouble.is_some() {
            core.sound.clock.run(false);
            drop(inside);
            self.held = None;
            self.codec = None;
            return Some(REST);
        }
        if inside.turn != self.turn {
            self.begin(inside.turn, inside.target);
            drop(inside);
            let flushed = self.codec.as_mut().map_or(Ok(()), C::flush);
            self.heal(core, flushed);
            return Some(Duration::ZERO);
        }
        if self.codec.is_none() {
            let (Some(window), Some(shape)) = (inside.window.clone(), inside.shape.clone()) else {
                core.sound.clock.run(false);
                return Some(REST);
            };
            if self.used {
                let place = core.place(&inside);
                core.go(&mut inside, place);
                return Some(Duration::ZERO);
            }
            drop(inside);
            let own = shape.needs_own() || (self.own && shape.can_be_own());
            match C::open(&shape, &window, own) {
                Ok(codec) => self.codec = Some(codec),
                Err(why) => core.fail(why),
            }
            return Some(Duration::ZERO);
        }
        drop(inside);
        let worked = self.feed(core).and_then(|fed| Ok(self.look(core)? || fed));
        let busy = matches!(worked, Ok(true));
        self.heal(core, worked.map(drop));
        let inside = &mut core.lock();
        if inside.turn != self.turn || inside.window_turn != self.window_turn {
            return Some(Duration::ZERO);
        }
        self.conduct(core, inside);
        let calm = inside.landed && !inside.playing;
        Some(if busy {
            Duration::ZERO
        } else if calm {
            REST
        } else {
            NAP
        })
    }

    fn heal<P: Phone<Codec = C, Window = C::Window>>(&mut self, core: &Core<P>, worked: Result<(), String>) {
        let Err(why) = worked else { return };
        warn!("the decoder failed: {why}");
        self.codec = None;
        self.held = None;
        self.used = true;
        self.failures.retain(|failure| failure.elapsed() < CODEC_MEMORY);
        self.failures.push(Instant::now());
        self.own |= self.failures.len() >= OWN_AFTER;
        if self.failures.len() > CODEC_TRIES {
            core.fail("The phone's video decoder stopped working. Try again.".to_string());
        }
    }

    fn feed<P: Phone<Codec = C, Window = C::Window>>(&mut self, core: &Core<P>) -> Result<bool, String> {
        let Some(codec) = &mut self.codec else { return Ok(false) };
        let mut fed_some = false;
        while !self.fed_all {
            let mut inside = core.lock();
            if inside.turn != self.turn {
                break;
            }
            let Some(fed) = inside.packets.pop_front() else {
                if inside.read_over {
                    drop(inside);
                    self.fed_all = codec.finish()?;
                    fed_some |= self.fed_all;
                }
                break;
            };
            inside.weight -= fed.bytes.len();
            drop(inside);
            if codec.feed(&fed)? {
                (self.used, fed_some) = (true, true);
                core.change.notify_all();
                continue;
            }
            let mut inside = core.lock();
            if inside.turn == self.turn {
                inside.weight += fed.bytes.len();
                inside.packets.push_front(fed);
            }
            break;
        }
        Ok(fed_some)
    }

    fn look<P: Phone<Codec = C, Window = C::Window>>(&mut self, core: &Core<P>) -> Result<bool, String> {
        let Some(codec) = &mut self.codec else { return Ok(false) };
        let (landed, target, lasts) = {
            let inside = core.lock();
            if inside.turn != self.turn {
                return Ok(true);
            }
            (inside.landed, inside.target, inside.shape.as_ref().map_or(0., |shape| shape.lasts()))
        };
        let mut worked = false;
        if (self.held.is_none() || !landed) && !self.seen_all {
            match codec.take(Duration::ZERO)? {
                Taken::Nothing => {}
                Taken::Picture { id, at } => {
                    if let Some((before, _)) = self.held.replace((id, at)) {
                        codec.skip(before)?;
                    }
                    worked = true;
                }
                Taken::End => (self.seen_all, worked) = (true, true),
            }
        }
        if !landed {
            let ready = self.held.is_some_and(|(_, at)| rules::reached(at, lasts, target)) || self.seen_all;
            if !ready {
                return Ok(worked);
            }
            if let Some((id, at)) = self.held.take() {
                codec.show(id, 0.)?;
                (self.seen_until, self.shown) = (at + lasts, Instant::now());
                core.letters.show(at.max(target));
            }
            let mut inside = core.lock();
            if inside.turn == self.turn {
                inside.landed = true;
            }
            return Ok(true);
        }
        let Some((id, at)) = self.held.filter(|_| core.sound.clock.running()) else { return Ok(worked) };
        let early = at - core.now();
        let next = rules::step(early, self.shown.elapsed().as_secs_f64());
        match next {
            Step::Wait(_) => return Ok(worked),
            Step::Show(after) => {
                codec.show(id, after)?;
                self.shown = Instant::now();
                core.letters.show(at);
            }
            Step::Drop => codec.skip(id)?,
        }
        self.held = None;
        self.seen_until = at + lasts;
        let mut inside = core.lock();
        inside.dropped += (next == Step::Drop) as u64;
        inside.late += (next != Step::Drop && rules::is_late(early)) as u64;
        Ok(true)
    }

    fn listen<P: Phone<Codec = C, Window = C::Window>>(&mut self, core: &Core<P>) {
        let clock = &core.sound.clock;
        let Some(place) = core.held_back().filter(|_| clock.running()) else {
            self.silent = None;
            return;
        };
        if self.silent.get_or_insert_with(Instant::now).elapsed() < SPEAKER_WAKES {
            return;
        }
        self.silent = None;
        self.deaf += 1;
        warn!("the speaker takes no sound");
        clock.jump(place);
        let sign = if self.deaf < SPEAKER_TRIES { &core.sound.lost } else { &core.sound.absent };
        sign.store(true, Ordering::Release);
    }

    fn conduct<P: Phone<Codec = C, Window = C::Window>>(&mut self, core: &Core<P>, inside: &mut Inside<P::Window>) {
        let clock = &core.sound.clock;
        self.listen(core);
        core.sound.pass(1.);
        let now = core.now();
        let fill = Fill {
            landed: inside.landed,
            pictures: self.held.is_some() || !inside.packets.is_empty(),
            pictures_over: self.seen_all && self.held.is_none(),
            seen_until: self.seen_until,
            sound: inside.sound,
            sound_over: inside.sound_over,
            sound_ahead: core.ahead(),
            read_ahead: inside.read_to - now,
            all_read: inside.read_over,
            full: rules::is_full(inside.weight),
            dry: inside.dry,
        };
        if !inside.playing || self.codec.is_none() {
            clock.run(false);
        } else if fill.is_over(now) {
            (inside.ended, inside.playing) = (true, false);
            clock.run(false);
        } else if !clock.running() {
            if fill.can_start() {
                inside.dry = false;
                clock.run(true);
            }
        } else if fill.is_starved(now) {
            inside.dry = true;
            clock.run(false);
        }
    }
}

impl Ears {
    fn open<P: Phone>(core: &Core<P>, media: &mut Media, track: i32) -> Result<Self> {
        let decoder = media.decoder(track)?;
        let mixer = Mixer::new(PLAIN_RATE)?;
        let mut ears = Self { track, decoder, mixer, speaker: None, tried: Instant::now(), asleep: false, next: 0. };
        ears.find_speaker(core)?;
        Ok(ears)
    }

    fn find_speaker<P: Phone>(&mut self, core: &Core<P>) -> Result<bool> {
        self.speaker = None;
        self.tried = Instant::now();
        if P::SPEAKER {
            match Speaker::open(&core.sound) {
                Ok(speaker) => self.speaker = Some(speaker),
                Err(error) => warn!("playing without sound: {error:#}"),
            }
        }
        let rate = self.speaker.as_ref().map_or(PLAIN_RATE, |speaker| speaker.rate);
        self.mixer = Mixer::new(rate)?;
        core.sound.absent.store(self.speaker.is_none(), Ordering::Release);
        core.sound.lost.store(false, Ordering::Release);
        Ok(self.speaker.is_some())
    }

    fn check<P: Phone>(&mut self, core: &Core<P>) -> Result<()> {
        let inside = core.lock();
        let resting = inside.resting && !inside.playing;
        drop(inside);
        if resting {
            if self.speaker.take().is_some() {
                self.asleep = true;
                core.sound.absent.store(true, Ordering::Release);
                info!("the speaker rests");
            }
            return Ok(());
        }
        let lost = core.sound.lost.load(Ordering::Acquire);
        let waited = self.asleep || self.tried.elapsed() > SPEAKER_AGAIN;
        let again = P::SPEAKER && self.speaker.is_none() && waited;
        if !lost && !again {
            return Ok(());
        }
        self.asleep = false;
        let found = self.find_speaker(core)?;
        info!("the speaker was gone, one is {}", if found { "open" } else { "missing" });
        if found {
            let mut inside = core.lock();
            if !inside.ended {
                let place = core.place(&inside);
                core.go(&mut inside, place);
            }
        }
        Ok(())
    }

    fn begin(&mut self, at: f64) {
        self.decoder.flush();
        self.mixer.clear();
        self.next = at;
    }

    fn hear<P: Phone>(&mut self, core: &Core<P>, packet: Option<&Packet>, turn: u64) {
        for _ in 0..ROUNDS {
            let taken = self.decoder.send(packet);
            while let Some(frame) = self.decoder.receive() {
                let Some(stereo) = self.mixer.mix(&frame) else { continue };
                let at = self.decoder.time_of(&frame).unwrap_or(self.next);
                let inside = core.lock();
                if inside.turn != turn {
                    return;
                }
                let mut ring = core.sound.ring.lock().unwrap_or_else(PoisonError::into_inner);
                self.next = at + ring.lasting(stereo.len());
                ring.push(Some(at), &stereo);
            }
            if taken {
                break;
            }
        }
    }
}

impl Reader {
    fn open<P: Phone>(core: &Core<P>, source: Source) -> Result<Self> {
        let opened = Media::open(&source.place.address, &source.place.pass, core.stop.clone());
        let mut media = opened.context("The video didn't open")?;
        let tracks = media.tracks();
        let film = film_track(&tracks).context("This file has no video")?;
        let mut shape = media.shape(film)?;
        if let Some(why) = shape.refused() {
            bail!(why);
        }
        let feed = media.feed(film)?;
        shape.setup = feed.setup();
        info!("{} {}x{} at {:.3} frames a second", shape.name(), shape.size.0, shape.size.1, shape.rate);
        media.want(film);
        let sound = choose::sound(&tracks, Voice::Sub);
        let ears = sound.and_then(|track| {
            let ears = Ears::open(core, &mut media, track);
            ears.inspect_err(|error| warn!("this sound can't be played: {error:#}")).ok()
        });
        if let Some(ears) = &ears {
            media.want(ears.track);
        }
        let titles = choose::titles(&tracks, sound, &wanted()).and_then(|track| {
            let titles = media.titles(track).inspect_err(|error| warn!("no subtitles: {error:#}")).ok()?;
            (!titles.pictures()).then_some((track, titles))
        });
        if let Some((track, titles)) = &titles {
            let language = tracks.iter().find(|one| one.index == *track).map_or("", |one| one.language.as_str());
            media.want(*track);
            core.letters.start(Script {
                header: titles.header(),
                own_order: titles.own_order(),
                japanese: language.starts_with("ja") || language.starts_with("jp"),
                fonts: media.fonts(),
                film: (shape.size.1 > STANDARD && !shape.bt2020).then(Tones::hd),
                size: shape.size,
                shown: shape.shown,
            });
        }
        P::shape(shape.shown.0, shape.shown.1);
        let mut inside = core.lock();
        inside.length = media.length();
        inside.title = media.name().unwrap_or_else(|| file_name(&source.place.address));
        inside.sound = ears.is_some();
        inside.shape = Some(Arc::new(shape));
        core.change.notify_all();
        drop(inside);
        Ok(Self { source, media, film, feed, ears, titles, turn: 1, failed: 0 })
    }

    fn open_again<P: Phone>(&mut self, core: &Core<P>) -> Result<()> {
        let Some(place) = (self.source.again)().filter(|place| *place != self.source.place) else { return Ok(()) };
        let mut media = Media::open(&place.address, &place.pass, core.stop.clone())?;
        let feed = media.feed(self.film)?;
        media.want(self.film);
        let heard = self.ears.as_ref().map(|ears| media.decoder(ears.track)).transpose()?;
        let read = self.titles.as_ref().map(|(track, _)| media.titles(*track)).transpose()?;
        if let Some((ears, decoder)) = self.ears.as_mut().zip(heard) {
            media.want(ears.track);
            ears.decoder = decoder;
        }
        if let Some(((track, titles), decoder)) = self.titles.as_mut().zip(read) {
            media.want(*track);
            *titles = decoder;
        }
        info!("the film was opened again");
        (self.media, self.feed, self.source.place) = (media, feed, place);
        Ok(())
    }

    fn run<P: Phone>(&mut self, core: &Core<P>) -> Result<()> {
        loop {
            if let Some(ears) = &mut self.ears {
                ears.check(core)?;
            }
            let inside = core.lock();
            if inside.quit || inside.trouble.is_some() {
                return Ok(());
            }
            if inside.turn != self.turn {
                core.stop.store(0, Ordering::Release);
                let target = inside.target;
                self.turn = inside.turn;
                drop(inside);
                self.jump(core, target)?;
                continue;
            }
            let ahead = core.ahead();
            if inside.sound && !inside.sound_over && ahead < SILENCE {
                let mut ring = core.sound.ring.lock().unwrap_or_else(PoisonError::into_inner);
                let end = ring.end();
                if rules::is_quiet(inside.read_to, end) {
                    ring.push(Some(end + SILENCE), &[]);
                }
            }
            let picture_ahead = inside.read_to - core.now();
            let sound_ahead = inside.sound.then_some(ahead);
            if inside.read_over || rules::has_enough(picture_ahead, sound_ahead, inside.weight) {
                core.nap(inside, READ_REST);
                continue;
            }
            drop(inside);
            self.next(core)?;
        }
    }

    fn jump<P: Phone>(&mut self, core: &Core<P>, target: f64) -> Result<()> {
        if let Err(error) = self.media.seek(target) {
            return self.stumble(core, error);
        }
        self.feed.flush();
        if let Some(ears) = &mut self.ears {
            ears.begin(target);
        }
        if let Some((_, titles)) = &mut self.titles {
            titles.flush();
        }
        Ok(())
    }

    fn next<P: Phone>(&mut self, core: &Core<P>) -> Result<()> {
        match self.media.read() {
            Ok(Read::Packet(packet, track)) => {
                self.failed = 0;
                self.give(core, &packet, track);
            }
            Ok(Read::End) => {
                self.failed = 0;
                self.feed.send(None);
                self.hand_over(core);
                if let Some(ears) = &mut self.ears {
                    ears.hear(core, None, self.turn);
                }
                let mut inside = core.lock();
                if inside.turn == self.turn {
                    (inside.read_over, inside.sound_over) = (true, true);
                    core.change.notify_all();
                }
            }
            Ok(Read::Interrupted) => {
                let inside = core.lock();
                if inside.turn == self.turn && !inside.quit {
                    core.nap(inside, NAP);
                }
            }
            Err(error) => self.stumble(core, error)?,
        }
        Ok(())
    }

    fn stumble<P: Phone>(&mut self, core: &Core<P>, error: Error) -> Result<()> {
        self.failed += 1;
        warn!("reading failed: {error:#}");
        ensure!(self.failed <= READ_TRIES, "The film stopped loading. Go back and open it again.");
        let until = Instant::now() + READ_AGAIN;
        loop {
            let mut inside = core.lock();
            if inside.turn != self.turn || inside.quit {
                return Ok(());
            }
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                drop(inside);
                if let Err(error) = self.open_again(core) {
                    warn!("the film didn't open again: {error:#}");
                }
                inside = core.lock();
                if inside.turn != self.turn || inside.quit {
                    return Ok(());
                }
                let place = core.place(&inside);
                core.go(&mut inside, place);
                return Ok(());
            }
            core.nap(inside, left);
        }
    }

    fn give<P: Phone>(&mut self, core: &Core<P>, packet: &Packet, track: i32) {
        if track == self.film {
            for _ in 0..ROUNDS {
                let taken = self.feed.send(Some(packet));
                self.hand_over(core);
                if taken {
                    break;
                }
            }
        } else if let Some(ears) = self.ears.as_mut().filter(|ears| ears.track == track) {
            ears.hear(core, Some(packet), self.turn);
        } else if let Some((_, titles)) = self.titles.as_mut().filter(|titles| titles.0 == track) {
            core.letters.add(titles.decode(packet));
        }
    }

    fn hand_over<P: Phone>(&mut self, core: &Core<P>) {
        while let Some(fed) = self.feed.next() {
            let mut inside = core.lock();
            if inside.turn != self.turn {
                continue;
            }
            inside.read_to = inside.read_to.max(fed.at);
            inside.weight += fed.bytes.len();
            inside.packets.push_back(fed);
            if inside.packets.len() == 1 {
                core.change.notify_all();
            }
        }
    }
}

#[derive(Clone, PartialEq)]
pub struct Place {
    pub address: String,
    pub pass: String,
}

pub struct Source {
    pub place: Place,
    pub again: Box<dyn Fn() -> Option<Place> + Send>,
}

impl From<String> for Source {
    fn from(address: String) -> Self {
        Self { place: Place { address, pass: String::new() }, again: Box::new(|| None) }
    }
}

impl<P: Phone> Film<P> {
    pub fn open(source: impl Into<Source>, film: Option<P::Window>, titles: Option<P::Window>) -> Self {
        let source = source.into();
        let inside = Inside {
            quit: false,
            playing: true,
            resting: false,
            turn: 1,
            target: 0.,
            shape: None,
            sound: false,
            packets: VecDeque::new(),
            weight: 0,
            read_to: 0.,
            read_over: false,
            sound_over: false,
            landed: false,
            dry: false,
            ended: false,
            window: film,
            window_turn: 1,
            window_seen: 0,
            length: 0.,
            title: file_name(&source.place.address),
            trouble: None,
            late: 0,
            dropped: 0,
        };
        let core = Arc::new(Core::<P> {
            inside: Mutex::new(inside),
            change: Condvar::new(),
            sound: Arc::new(Shared::new()),
            stop: Arc::new(AtomicI32::new(0)),
            letters: Letters::new(titles),
        });
        let (eyes, letters, reader) = (core.clone(), core.letters.clone(), core.clone());
        let mut film = Self { core, threads: Vec::new() };
        film.begin("film-picture", true, move || eyes.show_film());
        film.begin("film-titles", true, move || letters.work());
        film.begin("film-reader", false, move || reader.read_film(source));
        film
    }

    fn begin(&mut self, name: &str, joined: bool, work: impl FnOnce() + Send + 'static) {
        match Builder::new().name(name.to_string()).spawn(work) {
            Ok(thread) if joined => self.threads.push(thread),
            Ok(_) => {}
            Err(error) => self.core.fail(format!("The player didn't start: {error}")),
        }
    }

    pub fn set_film(&self, window: Option<P::Window>) {
        let mut inside = self.core.lock();
        if inside.window == window {
            return;
        }
        let gone = window.is_none();
        inside.window = window;
        inside.window_turn += 1;
        let turn = inside.window_turn;
        self.core.change.notify_all();
        let until = Instant::now() + LET_GO;
        while gone && inside.window_seen < turn {
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() || self.threads.iter().any(JoinHandle::is_finished) {
                warn!("the decoder kept a lost surface");
                break;
            }
            inside = self.core.change.wait_timeout(inside, left).unwrap_or_else(PoisonError::into_inner).0;
        }
    }

    pub fn set_titles(&self, window: Option<P::Window>) {
        self.core.letters.set_window(window);
    }

    pub fn play(&self, on: bool) {
        let mut inside = self.core.lock();
        if inside.trouble.is_some() {
            return;
        }
        inside.playing = on;
        if on && inside.ended {
            self.core.go(&mut inside, 0.);
        }
        if !on {
            self.core.sound.clock.run(false);
        }
        self.core.change.notify_all();
        drop(inside);
        P::changed();
    }

    pub fn rest(&self, on: bool) {
        self.core.lock().resting = on;
        self.core.change.notify_all();
    }

    pub fn seek(&self, ms: i64) {
        let mut inside = self.core.lock();
        if inside.trouble.is_none() {
            self.core.go(&mut inside, ms as f64 / 1000.);
        }
        drop(inside);
        P::changed();
    }

    pub fn state(&self) -> State {
        self.core.state()
    }
}

impl<P: Phone> Drop for Film<P> {
    fn drop(&mut self) {
        let mut inside = self.core.lock();
        inside.quit = true;
        inside.playing = false;
        self.core.stop.store(1, Ordering::Release);
        self.core.sound.clock.run(false);
        self.core.change.notify_all();
        drop(inside);
        self.core.letters.quit();
        for thread in self.threads.drain(..) {
            if thread.join().is_err() {
                warn!("a player thread panicked");
            }
        }
    }
}
