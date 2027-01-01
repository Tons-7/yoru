use gpui::{App, Context, Global};

use super::{Core, Evening, LAST_ERRANDS, NEVER, Step, clock};
use crate::rules::watching::Sleep;
use crate::server::live::{Stale, Topic};
use crate::server::tv::{Do, Phase, PlayOnTv, Tv};
use crate::server::{Fault, Reply};
use crate::state::places::Watch as Place;
use crate::state::store::{Change, make_old};
use crate::state::undo;
use crate::video::{Stage, Status};

const LOOKS_EVERY: i64 = 1000;
const FORGIVES: u32 = 8;

pub struct Onto {
    id: String,
    name: String,
    sub: String,
    joins: bool,
    heard: i64,
    missed: u32,
    acts: u64,
    busy: bool,
    wishes: Vec<Do>,
}

impl Onto {
    pub fn new(tv: &Tv, sub: String) -> Self {
        Self {
            id: tv.id.clone(),
            name: tv.name.clone(),
            sub,
            joins: false,
            heard: clock(),
            missed: 0,
            acts: 0,
            busy: false,
            wishes: Vec::new(),
        }
    }
}

#[derive(Clone)]
struct Away {
    tv: Tv,
    sub: String,
}

#[derive(Default)]
struct StillOn(Option<Away>);

impl Global for StillOn {}

pub fn stop(id: String, cx: &mut App) {
    cx.default_global::<StillOn>().0 = None;
    Change::<Tv>::new(move |yoru| yoru.drive_tv(&id, Do::Stop)).failing("Couldn't stop the TV").send(cx);
}

fn reached(tv: &Tv, heard: i64, now: i64) -> f64 {
    let passed = if tv.phase == Phase::Playing { (now - heard).max(0) as f64 / 1000. } else { 0. };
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
            ..Status::default()
        })
    }

    pub fn words_on_tv(&self) -> String {
        let Some(track) = self.titles() else {
            return if self.run.settled { String::new() } else { "auto".into() };
        };
        let language = self.status().tracks.into_iter().find(|one| one.index == track).map(|one| one.language);
        language.filter(|language| !language.is_empty()).unwrap_or_else(|| "auto".into())
    }

    pub fn cast_to(&mut self, tv: &Tv, cx: &mut Context<Self>) {
        let sub = match &self.onto {
            Some(onto) => onto.sub.clone(),
            None => self.words_on_tv(),
        };
        let here = self.place().map(|place| (place.show, place.episode));
        let joins = tv.phase.lives() && here == Some((tv.anime_id, tv.episode));
        let before = self.tv().filter(|now| now.id != tv.id && now.phase.lives()).map(|now| now.id.clone());
        self.turns = Some(Some(Onto { joins, ..Onto::new(tv, sub) }));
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
            self.onto = Some(Onto { joins: true, ..Onto::new(&away.tv, away.sub) });
        }
    }

    pub(super) fn put_on_tv(&mut self, place: &Place, cx: &mut Context<Self>) {
        let wish = self.wish(cx);
        let look = self.prefs(cx).map(|prefs| prefs.word("subtitle.look").to_string()).unwrap_or_default();
        let ends_here = cx.default_global::<Evening>().sleep == Sleep::EndOfEpisode;
        let from = self.run.from.take();
        let Some(onto) = &mut self.onto else { return };
        let (id, joins) = (onto.id.clone(), std::mem::take(&mut onto.joins));
        (onto.heard, onto.missed, onto.busy) = (clock(), 0, false);
        onto.wishes.clear();
        let play = PlayOnTv {
            anime_id: place.show,
            episode: place.episode,
            at: from,
            sub: onto.sub.clone(),
            look,
            scale: wish.scale,
            next: !ends_here,
        };
        #[cfg(target_os = "macos")]
        if id == crate::server::tv::AIRPLAY && !joins {
            crate::player::airplay::runs(cx);
        }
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
        let here = (place.show, place.episode);
        let waits = self.errands.done();
        let then = move |core: &mut Self, told: Reply<Tv>, cx: &mut Context<Self>| match told {
            Ok(tv) if joins && (!tv.phase.lives() || (tv.anime_id, tv.episode) != here) => core.off_tv(cx),
            Ok(tv) => core.heard_tv(tv, cx),
            Err(_) if joins => core.off_tv(cx),
            Err(fault) => core.tv_failed(&fault, cx),
        };
        let ask = move |yoru: &crate::server::Client| {
            if joins {
                return yoru.tv_now(&id);
            }
            let _ = waits.recv_timeout(LAST_ERRANDS);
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
        (onto.heard, onto.missed) = (clock(), 0);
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
            self.go(Place::new(tv.anime_id, tv.episode), true, cx);
            return;
        }
        if tv.phase.over() {
            cx.default_global::<StillOn>().0 = None;
            if !was_over {
                refresh(place.show, cx);
                if tv.phase == Phase::Ended {
                    cx.default_global::<Evening>().sleep.episode_ended();
                }
            }
        } else {
            cx.default_global::<StillOn>().0 = Some(Away { tv: tv.clone(), sub: onto.sub.clone() });
        }
        if !tv.phase.opens() {
            self.run.wants_play = tv.phase == Phase::Playing;
        }
        self.run.due.again = if tv.phase.over() { NEVER } else { clock() + LOOKS_EVERY };
        self.run.step = Step::Tv(Box::new(tv));
        cx.notify();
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
                    if onto.missed >= FORGIVES {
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
            onto.wishes.retain(|earlier| !what.replaces(*earlier));
            onto.wishes.push(what);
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
        let on = self.tv().filter(|tv| tv.phase.lives()).map(|tv| tv.id.clone());
        cx.default_global::<StillOn>().0 = None;
        self.turns = Some(None);
        self.restart(None, |run| run.arrival = "open", true, cx);
        if let Some(id) = on {
            self.errands.run(move |yoru| drop(yoru.drive_tv(&id, Do::Stop)));
        }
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
