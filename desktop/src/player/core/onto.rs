use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use gpui::{App, Context, Global};

use super::{Core, Evening, LAST_ERRANDS, NEVER, OWN_FILE, Run, Said, Start, Step, away, clock, converted};
use crate::rules::watching::{Ended, Sleep, Unattended};
use crate::server::live::{Stale, Topic};
use crate::server::stream::{Stream, Subtitle};
use crate::server::tv::{Do, Phase, PlayOnTv, Tv};
use crate::server::{Fault, Reply};
use crate::state::fetching::SkipTimes;
use crate::state::places::Watch as Place;
use crate::state::store::{Change, make_old, watch};
use crate::state::undo;
use crate::video::{Stage, Status};

const LOOKS_EVERY: i64 = 1000;
const LOST_LOOKS_EVERY: i64 = 5000;
const FORGIVES: u32 = 8;
const GUESSES_FOR: f64 = 25.;
const DELAY_SETTLES: i64 = 1500;
const STOP_TRIES: u32 = 10;
const STOPS_AGAIN: Duration = Duration::from_secs(3);
const FIRST_LOUD: f64 = 0.2;
const AUTO: &str = "auto";
const LOADED_STAY: &str = "The TV shows the episode's own subtitles. The ones you loaded stay here.";
pub const ORIGINAL: &str = "This TV gets the original file. Choose subtitles with its own remote.";

#[derive(Clone, Debug, Default, PartialEq)]
struct Picks {
    at: (i64, i64),
    sub: String,
    track: Option<i64>,
    sound: Option<i64>,
    delay: f64,
    loaded: Option<i32>,
}

impl Picks {
    fn of(tv: &Tv, sub: &str) -> Self {
        let sound = tv.sound.and_then(|sound| tv.sounds.iter().position(|one| one.index == sound));
        Self {
            at: (tv.anime_id, tv.episode),
            sub: sub.to_string(),
            track: tv.word,
            sound: sound.and_then(|sound| i64::try_from(sound).ok()),
            delay: tv.delay,
            loaded: None,
        }
    }

    fn later(&self, at: (i64, i64)) -> Self {
        if self.at == at { self.clone() } else { Self { at, sub: self.sub.clone(), ..Self::default() } }
    }
}

pub struct Onto {
    id: String,
    name: String,
    picks: Picks,
    joins: bool,
    heard: i64,
    missed: u32,
    lost: bool,
    loud: f64,
    settles: i64,
    acts: u64,
    busy: bool,
    wishes: Vec<Do>,
    stopped: Arc<AtomicBool>,
}

impl Onto {
    fn new(tv: &Tv, picks: Picks) -> Self {
        Self {
            id: tv.id.clone(),
            name: tv.name.clone(),
            picks,
            joins: false,
            heard: clock(),
            missed: 0,
            lost: false,
            loud: if tv.volume > 0. { tv.volume } else { FIRST_LOUD },
            settles: NEVER,
            acts: 0,
            busy: false,
            wishes: Vec::new(),
            stopped: Arc::default(),
        }
    }
}

#[derive(Clone)]
struct Away {
    tv: Tv,
    picks: Picks,
}

#[derive(Default)]
struct StillOn(Option<Away>);

impl Global for StillOn {}

pub fn still_on(cx: &App) -> Option<(String, String)> {
    let away = cx.try_global::<StillOn>()?.0.as_ref()?;
    Some((away.tv.id.clone(), away.tv.name.clone()))
}

pub fn stop(id: String, cx: &mut App) {
    cx.default_global::<StillOn>().0 = None;
    Change::<Tv>::new(move |yoru| yoru.drive_tv(&id, Do::Stop)).failing("Couldn't stop the TV").send(cx);
}

fn reached(tv: &Tv, heard: i64, now: i64) -> f64 {
    let passed = if tv.phase == Phase::Playing { (now - heard).max(0) as f64 / 1000. } else { 0. };
    let passed = passed.min(GUESSES_FOR);
    let at = tv.at + passed;
    if tv.length > 0. { at.min(tv.length) } else { at }
}

fn after(tv: &Tv, what: Do) -> Tv {
    let mut tv = tv.clone();
    match what {
        Do::Play => tv.phase = Phase::Playing,
        Do::Pause => tv.phase = Phase::Paused,
        Do::Seek(to) => tv.at = to,
        Do::Volume(to) => tv.volume = to,
        Do::Stop => tv.phase = Phase::Left,
    }
    tv
}

fn went_on(tv: &Tv, place: &Place) -> bool {
    tv.phase.lives() && tv.anime_id != 0 && (tv.anime_id, tv.episode) != (place.show, place.episode)
}

impl Core {
    pub fn tv(&self) -> Option<&Tv> {
        if let Step::Tv(tv) = &self.run.step { Some(tv) } else { None }
    }

    pub(super) fn tv_status(&self) -> Option<Status> {
        let (tv, onto) = (self.tv()?, self.onto.as_ref()?);
        let opens = tv.phase.opens();
        Some(Status {
            stage: if opens { Stage::default() } else { Stage::Ready },
            seconds: reached(tv, onto.heard, clock()),
            length: tv.length,
            playing: tv.phase == Phase::Playing,
            waiting: opens,
            ready: !opens,
            ..Status::default()
        })
    }

    pub fn lost_tv(&self) -> bool {
        self.onto.as_ref().is_some_and(|onto| onto.lost) && self.tv().is_some_and(|tv| tv.phase.lives())
    }

    pub fn tracks_on_tv(&self) -> Option<Stream> {
        let tv = self.tv().filter(|tv| !tv.sounds.is_empty())?;
        let sound = tv.sound.and_then(|sound| tv.sounds.iter().position(|one| one.index == sound));
        let word = |one: &crate::server::stream::Track| Subtitle {
            index: one.index,
            language: one.language.clone(),
            title: one.title.clone(),
            codec: one.codec.clone(),
            default: one.default,
            forced: one.forced,
            ..Subtitle::default()
        };
        Some(Stream {
            audio: tv.sounds.clone(),
            audio_track: sound.and_then(|sound| i64::try_from(sound).ok()).unwrap_or(-1),
            subtitles: tv.words.iter().map(word).collect(),
            ..Stream::default()
        })
    }

    fn spot(&self) -> (i64, i64) {
        self.place().map_or((0, 0), |place| (place.show, place.episode))
    }

    fn picked_here(&self) -> Picks {
        let status = self.status();
        let made = self.run.made.as_deref();
        let sound = match made {
            Some(made) => Some(made.audio_track).filter(|_| made.audio.len() > 1),
            None => {
                let sounds: Vec<_> = status.tracks.iter().filter(|track| converted::is_sound(track)).collect();
                let at = sounds.iter().position(|track| Some(track.index) == status.picked.1);
                at.filter(|_| sounds.len() > 1).and_then(|at| i64::try_from(at).ok())
            }
        };
        let picks = Picks { at: self.spot(), sub: AUTO.into(), sound, delay: self.delay, ..Picks::default() };
        let Some(track) = self.titles() else {
            return Picks { sub: if self.run.settled { String::new() } else { AUTO.into() }, ..picks };
        };
        if track >= OWN_FILE {
            return Picks { loaded: Some(track), ..picks };
        }
        let language = match made {
            Some(made) => made.subtitles.iter().find(|one| one.index == i64::from(track)).map(|one| &one.language),
            None => status.tracks.iter().find(|one| one.index == track).map(|one| &one.language),
        };
        let known = language.filter(|language| !language.is_empty()).cloned();
        Picks { sub: known.unwrap_or_else(|| AUTO.into()), track: Some(track.into()), ..picks }
    }

    pub(super) fn picked_on_tv(&self) -> Option<(Option<i32>, f64)> {
        let (tv, onto) = (self.tv()?, self.onto.as_ref()?);
        let picks = if onto.picks.at == self.spot() { onto.picks.clone() } else { Picks::of(tv, &onto.picks.sub) };
        let track = if picks.sub.is_empty() { None } else { picks.track.or(tv.word) };
        Some((track.and_then(|track| i32::try_from(track).ok()), picks.delay))
    }

    fn picks_on_tv(&mut self, cx: &mut Context<Self>) -> Option<&mut Picks> {
        let spot = self.spot();
        let tv = self.tv()?;
        if tv.original {
            cx.emit(Said::Notice(ORIGINAL.into()));
            return None;
        }
        let fresh = Picks { at: spot, ..Picks::of(tv, "") };
        let onto = self.onto.as_mut()?;
        if onto.picks.at != spot {
            onto.picks = Picks { sub: std::mem::take(&mut onto.picks.sub), ..fresh };
        }
        Some(&mut onto.picks)
    }

    pub(super) fn titles_on_tv(&mut self, track: Option<i32>, cx: &mut Context<Self>) -> bool {
        let Some(tv) = self.tv() else { return false };
        let named =
            |track: i32| tv.words.iter().find(|one| one.index == i64::from(track)).map(|one| one.language.clone());
        let language = track.map(|track| named(track).filter(|known| !known.is_empty()).unwrap_or_else(|| AUTO.into()));
        if track.is_some_and(|track| track >= OWN_FILE) {
            cx.emit(Said::Notice(LOADED_STAY.into()));
            return true;
        }
        let Some(picks) = self.picks_on_tv(cx) else { return true };
        let wanted =
            Picks { sub: language.unwrap_or_default(), track: track.map(i64::from), loaded: None, ..picks.clone() };
        if *picks != wanted {
            *picks = wanted;
            self.again_on_tv(cx);
        }
        true
    }

    pub(super) fn sound_on_tv(&mut self, track: i32, cx: &mut Context<Self>) -> bool {
        let Some(tv) = self.tv() else { return false };
        let at = tv.sounds.iter().position(|one| one.index == i64::from(track)).and_then(|at| i64::try_from(at).ok());
        let Some(picks) = self.picks_on_tv(cx).filter(|picks| at.is_some() && picks.sound != at) else { return true };
        picks.sound = at;
        self.again_on_tv(cx);
        true
    }

    pub(super) fn delay_on_tv(&mut self, delay: f64, cx: &mut Context<Self>) -> bool {
        if self.tv().is_none() {
            return false;
        }
        let Some(picks) = self.picks_on_tv(cx).filter(|picks| picks.delay != delay) else { return true };
        picks.delay = delay;
        if let Some(onto) = &mut self.onto {
            onto.settles = clock() + DELAY_SETTLES;
        }
        cx.notify();
        true
    }

    pub(super) fn settles_on_tv(&mut self, now: i64, cx: &mut Context<Self>) {
        let Some(onto) = self.onto.as_mut().filter(|onto| now >= onto.settles) else { return };
        onto.settles = NEVER;
        if self.tv().is_some_and(|tv| tv.phase.lives()) {
            self.again_on_tv(cx);
        }
    }

    pub(super) fn another_voice(&mut self) {
        if let Some(onto) = &mut self.onto {
            (onto.picks.track, onto.picks.sound) = (None, None);
        }
    }

    pub fn cast_to(&mut self, tv: &Tv, cx: &mut Context<Self>) {
        let picks = match &self.onto {
            Some(onto) => onto.picks.clone(),
            None => self.picked_here(),
        };
        if self.onto.is_none() && picks.loaded.is_some() {
            cx.emit(Said::Notice(LOADED_STAY.into()));
        }
        if let Some((_, over)) = self.stopping.take_if(|(id, _)| *id == tv.id) {
            over.store(true, Ordering::Release);
        }
        let joins = tv.phase.lives() && self.place().is_some() && self.spot() == (tv.anime_id, tv.episode);
        let before = self.tv().filter(|now| now.id != tv.id && now.phase.lives()).map(|now| now.id.clone());
        self.turns = Some(Some(Onto { joins, ..Onto::new(tv, picks) }));
        self.restart(None, |_| {}, true, cx);
        if let Some(before) = before {
            self.errands.run(move |yoru| drop(yoru.drive_tv(&before, Do::Stop)));
        }
    }

    pub(super) fn joins_tv(&mut self, cx: &mut Context<Self>) {
        let Some(here) = self.place().map(|place| (place.show, place.episode)) else { return };
        let away = cx.default_global::<StillOn>().0.clone();
        let known = away.filter(|away| (away.tv.anime_id, away.tv.episode) == here);
        if let Some(away) = known.filter(|_| self.onto.is_none()) {
            self.onto = Some(Onto { joins: true, ..Onto::new(&away.tv, away.picks) });
        }
    }

    pub(super) fn put_on_tv(&mut self, place: &Place, cx: &mut Context<Self>) {
        let wish = self.wish(cx);
        let look = self.prefs(cx).map(|prefs| prefs.word("subtitle.look").to_string()).unwrap_or_default();
        let ends_here = cx.default_global::<Evening>().sleep == Sleep::EndOfEpisode;
        let from = self.run.from.take();
        let here = (place.show, place.episode);
        let length = self.lasts.filter(|(spot, _)| *spot == here).map(|(_, length)| length);
        let Some(onto) = &mut self.onto else { return };
        let (id, joins) = (onto.id.clone(), std::mem::take(&mut onto.joins));
        (onto.heard, onto.missed, onto.busy, onto.lost, onto.settles) = (clock(), 0, false, false, NEVER);
        onto.wishes.clear();
        onto.stopped = Arc::default();
        let (stopped, stops) = (onto.stopped.clone(), onto.stopped.clone());
        let picks = onto.picks.later(here);
        let play = PlayOnTv {
            anime_id: place.show,
            episode: place.episode,
            at: from,
            sub: picks.sub.clone(),
            look,
            scale: wish.scale,
            next: !ends_here,
            length,
            track: picks.track,
            sound: picks.sound,
            delay: Some(picks.delay).filter(|delay| *delay != 0.),
        };
        self.run.wants_play = true;
        self.run.step = Step::Tv(Box::new(Tv {
            id: id.clone(),
            name: onto.name.clone(),
            phase: Phase::Connecting,
            anime_id: place.show,
            episode: place.episode,
            at: from.unwrap_or_default(),
            volume: -1.,
            ..Tv::default()
        }));
        let waits = self.errands.done();
        let then = move |core: &mut Self, told: Reply<Tv>, cx: &mut Context<Self>| match told {
            Ok(tv) if stopped.load(Ordering::Acquire) => {
                if tv.phase.lives() {
                    core.errands.run(move |yoru| drop(yoru.drive_tv(&tv.id, Do::Stop)));
                }
            }
            Err(_) if stopped.load(Ordering::Acquire) => {}
            Ok(tv) if joins && (!tv.phase.lives() || (tv.anime_id, tv.episode) != here) => core.off_tv(cx),
            Ok(tv) => {
                #[cfg(target_os = "macos")]
                if tv.id == crate::server::tv::AIRPLAY && !joins {
                    crate::player::airplay::runs(cx);
                }
                core.heard_tv(tv, cx)
            }
            Err(_) if joins => core.off_tv(cx),
            Err(fault) => core.tv_failed(&fault, cx),
        };
        let ask = move |yoru: &crate::server::Client| {
            if joins {
                return yoru.tv_now(&id);
            }
            let _ = waits.recv_timeout(LAST_ERRANDS);
            if stops.load(Ordering::Acquire) {
                return yoru.tv_now(&id);
            }
            yoru.play_on_tv(&id, &play)
        };
        self.poll(ask, then, cx);
        cx.notify();
    }

    fn off_tv(&mut self, cx: &mut Context<Self>) {
        self.onto = None;
        cx.default_global::<StillOn>().0 = None;
        self.run.step = Step::Settings;
        self.find(cx);
        cx.notify();
    }

    fn tv_failed(&mut self, fault: &Fault, cx: &mut Context<Self>) {
        if let Step::Tv(tv) = &mut self.run.step {
            (tv.phase, tv.problem) = (Phase::Failed, fault.words.clone());
        }
        self.run.due.again = NEVER;
        cx.notify();
    }

    fn heard_tv(&mut self, tv: Tv, cx: &mut Context<Self>) {
        let Some(place) = self.place().cloned() else { return };
        let was_over = self.tv().is_some_and(|tv| tv.phase.over());
        let Some(onto) = &mut self.onto else { return };
        (onto.heard, onto.missed, onto.lost) = (clock(), 0, false);
        if tv.volume > 0. {
            onto.loud = tv.volume;
        }
        let refresh = |show: i64, cx: &mut Context<Self>| {
            make_old(Stale::after_list_change().and(Stale::show(show, &[Topic::Show, Topic::Episodes])), cx);
        };
        if went_on(&tv, &place) {
            onto.joins = true;
            refresh(place.show, cx);
            let evening = cx.default_global::<Evening>();
            let stops = evening.sleep == Sleep::EndOfEpisode;
            evening.sleep.episode_ended();
            if stops {
                let id = tv.id.clone();
                self.errands.run(move |yoru| drop(yoru.drive_tv(&id, Do::Pause)));
            }
            self.go(Place::new(tv.anime_id, tv.episode), Start { carried: true, ..Start::default() }, cx);
            return;
        }
        let picks = onto.picks.later((place.show, place.episode));
        if tv.phase.over() {
            cx.default_global::<StillOn>().0 = None;
            if !was_over {
                refresh(place.show, cx);
                if tv.phase == Phase::Ended {
                    cx.default_global::<Evening>().sleep.episode_ended();
                }
            }
        } else {
            cx.default_global::<StillOn>().0 = Some(Away { tv: tv.clone(), picks });
        }
        if tv.length > 0. {
            self.lasts = Some(((place.show, place.episode), tv.length));
            if let Some(follow) = self.follow.as_mut().filter(|follow| follow.skips.is_none()) {
                follow.skips = Some(watch(SkipTimes(place.show, place.episode, tv.length.round() as i64), cx));
            }
        }
        if !tv.phase.opens() {
            self.run.wants_play = tv.phase == Phase::Playing;
        }
        self.run.due.again = if tv.phase.over() { NEVER } else { clock() + LOOKS_EVERY };
        let ends = !was_over && tv.phase == Phase::Ended;
        self.run.step = Step::Tv(Box::new(tv));
        if ends {
            self.last_on_tv(cx);
        }
        cx.notify();
    }

    fn last_on_tv(&mut self, cx: &mut Context<Self>) {
        let (habits, scored) = (self.habits(cx), self.facts.scored);
        let last = self.with_ahead(cx, |ahead| {
            ahead.over(None).map(|_| Ended::new(ahead, &habits, false, scored, &Unattended::default(), clock()))
        });
        if let Some(ended) = last.flatten() {
            (self.run.ended, self.run.dismissed) = (Some(ended), false);
            cx.emit(Said::Ended);
        }
    }

    pub(super) fn look_at_tv(&mut self, cx: &mut Context<Self>) {
        let Some(onto) = &self.onto else { return };
        let (id, acts) = (onto.id.clone(), onto.acts);
        let then = move |core: &mut Self, told: Reply<Tv>, cx: &mut Context<Self>| {
            core.run.due.again = clock() + LOOKS_EVERY;
            let Some(onto) = &mut core.onto else { return };
            match told {
                Ok(_) if onto.acts != acts || onto.busy => {}
                Ok(tv) => core.heard_tv(tv, cx),
                Err(fault) => {
                    onto.missed += 1;
                    if onto.missed >= FORGIVES && fault.away() {
                        onto.lost = true;
                        core.run.due.again = clock() + LOST_LOOKS_EVERY;
                        cx.notify();
                    } else if onto.missed >= FORGIVES {
                        core.tv_failed(&fault, cx);
                    }
                }
            }
        };
        self.poll(move |yoru| yoru.tv_now(&id), then, cx);
    }

    pub(super) fn drives_tv(&mut self, what: Do, cx: &mut Context<Self>) -> bool {
        let Some(tv) = self.tv() else { return false };
        let early = tv.phase == Phase::Connecting || tv.phase == Phase::Loading && tv.length <= 0.;
        if tv.phase.over() || early && what != Do::Stop {
            return true;
        }
        let seen = Tv { at: self.status().seconds, ..tv.clone() };
        match what {
            Do::Play => self.run.wants_play = true,
            Do::Pause | Do::Stop => self.run.wants_play = false,
            _ => {}
        }
        self.run.step = Step::Tv(Box::new(after(&seen, what)));
        if let Some(onto) = &mut self.onto {
            onto.heard = clock();
            onto.acts += 1;
            if what == Do::Stop {
                onto.stopped.store(true, Ordering::Release);
            }
            onto.wishes.retain(|earlier| !what.replaces(*earlier));
            onto.wishes.push(what);
            if let Do::Volume(to) = what
                && to > 0.
            {
                onto.loud = to;
            }
        }
        self.tell_tv(cx);
        cx.notify();
        true
    }

    fn tell_tv(&mut self, cx: &mut Context<Self>) {
        let Some(onto) = self.onto.as_mut().filter(|onto| !onto.busy && !onto.wishes.is_empty()) else { return };
        let what = onto.wishes.remove(0);
        onto.busy = true;
        let id = onto.id.clone();
        let then = move |core: &mut Self, told: Reply<Tv>, cx: &mut Context<Self>| {
            let Some(onto) = &mut core.onto else { return };
            onto.busy = false;
            let more = !onto.wishes.is_empty();
            match told {
                Ok(tv) if !more => core.heard_tv(tv, cx),
                Ok(_) => {}
                Err(fault) if what == Do::Stop && fault.status == 404 => {}
                Err(fault) => {
                    undo::warn(fault.words, None, cx);
                    core.run.due.again = clock();
                }
            }
            core.tell_tv(cx);
        };
        self.poll(move |yoru| yoru.drive_tv(&id, what), then, cx);
    }

    pub fn stop_tv(&mut self, cx: &mut Context<Self>) {
        cx.default_global::<StillOn>().0 = None;
        self.drives_tv(Do::Stop, cx);
    }

    pub fn again_on_tv(&mut self, cx: &mut Context<Self>) {
        self.restart(None, |_| {}, true, cx);
    }

    pub fn play_here_from_tv(&mut self, cx: &mut Context<Self>) {
        self.play_from_tv(|run| run.arrival = "open", cx);
    }

    pub(super) fn play_from_tv(&mut self, change: impl FnOnce(&mut Run), cx: &mut Context<Self>) {
        let on = self.tv().filter(|tv| tv.phase.lives()).map(|tv| tv.id.clone());
        cx.default_global::<StillOn>().0 = None;
        self.keep_picks();
        self.turns = Some(None);
        self.restart(None, change, true, cx);
        if let Some(id) = on {
            self.stop_far(id, cx);
        }
    }

    fn keep_picks(&mut self) {
        let Some(picks) = self.onto.as_ref().map(|onto| onto.picks.later(self.spot())) else { return };
        let sounds = self.tv().map(|tv| tv.sounds.clone()).unwrap_or_default();
        (self.delay, self.picks_kept) = (picks.delay, true);
        let shown = picks.loaded.or(picks.track.and_then(|track| i32::try_from(track).ok()));
        if picks.sub.is_empty() || shown.is_some() {
            self.quality.titles = Some(shown);
        }
        if let Some(at) = picks.sound
            && let Some(sound) = usize::try_from(at).ok().and_then(|at| sounds.get(at))
            && let Ok(track) = i32::try_from(sound.index)
        {
            self.quality.sound = Some((at, track));
        }
    }

    fn stop_far(&mut self, id: String, cx: &mut Context<Self>) {
        let over = Arc::new(AtomicBool::new(false));
        self.stopping = Some((id.clone(), over.clone()));
        let yoru = self.yoru.clone();
        let told = away("stopping the TV", move || {
            for _ in 0..STOP_TRIES {
                if over.load(Ordering::Acquire) {
                    return None;
                }
                match yoru.drive_tv(&id, Do::Stop) {
                    Ok(_) => return None,
                    Err(fault) if fault.away() => std::thread::sleep(STOPS_AGAIN),
                    Err(fault) => return Some(fault.words),
                }
            }
            None
        });
        cx.spawn(async move |_, cx| {
            if let Ok(Some(words)) = told.await {
                cx.update(|cx| undo::warn(words, None, cx));
            }
        })
        .detach();
    }

    pub fn loud_on_tv(&self) -> Option<f32> {
        self.tv().filter(|tv| tv.volume >= 0.)?;
        self.onto.as_ref().map(|onto| onto.loud as f32)
    }

    pub(super) fn lets_go_of_tv(&mut self) {
        if self.tv().is_some_and(|tv| matches!(tv.phase, Phase::Left | Phase::Failed)) {
            self.onto = None;
        }
    }

    pub(super) fn goes_to_tv(&self, place: &Place) -> bool {
        self.onto.is_some() && !self.room.on && place.room.is_none()
    }

    pub(super) fn tv_volume(&self) -> Option<f32> {
        self.tv().map(|tv| tv.volume).filter(|volume| *volume >= 0.).map(|volume| volume as f32)
    }

    pub(super) fn leaves_tv(&self, cx: &mut App) {
        let Some(tv) = self.tv().filter(|tv| tv.phase.lives()) else { return };
        let id = tv.id.clone();
        undo::suggest(format!("Still playing on {}", tv.name), "Stop", move |cx| stop(id, cx), cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tv(phase: Phase) -> Tv {
        Tv { phase, anime_id: 7, episode: 3, at: 100., length: 1400., volume: 0.4, ..Tv::default() }
    }

    #[test]
    fn the_time_runs_on_between_two_looks() {
        assert_eq!(reached(&tv(Phase::Playing), 1000, 3500), 102.5);
        assert_eq!(reached(&tv(Phase::Paused), 1000, 3500), 100.);
        assert_eq!(reached(&Tv { at: 1399., ..tv(Phase::Playing) }, 0, 9000), 1400.);
        assert_eq!(reached(&Tv { length: 0., ..tv(Phase::Playing) }, 0, 9000), 109.);
        assert_eq!(reached(&tv(Phase::Playing), 0, 600_000), 125.);
    }

    #[test]
    fn picks_stay_with_their_episode_and_the_language_goes_on() {
        let track = |index| crate::server::stream::Track { index, ..Default::default() };
        let shown =
            Tv { sounds: vec![track(1), track(2)], sound: Some(2), word: Some(4), delay: 1.5, ..tv(Phase::Playing) };
        let picks = Picks::of(&shown, "eng");
        assert_eq!((picks.track, picks.sound, picks.delay), (Some(4), Some(1), 1.5));
        assert_eq!(picks.later((7, 3)), picks);
        assert_eq!(picks.later((7, 4)), Picks { at: (7, 4), sub: "eng".into(), ..Picks::default() });
    }

    #[test]
    fn a_press_shows_at_once() {
        let playing = tv(Phase::Playing);
        assert_eq!(after(&playing, Do::Pause).phase, Phase::Paused);
        assert_eq!(after(&playing, Do::Seek(20.)).at, 20.);
        assert_eq!(after(&playing, Do::Volume(0.9)).volume, 0.9);
        assert_eq!(after(&playing, Do::Stop).phase, Phase::Left);
    }

    #[test]
    fn the_player_follows_the_tv_to_the_next_episode() {
        assert!(went_on(&tv(Phase::Loading), &Place::new(7, 2)));
        assert!(!went_on(&tv(Phase::Playing), &Place::new(7, 3)));
        assert!(!went_on(&tv(Phase::Left), &Place::new(7, 2)));
    }
}
