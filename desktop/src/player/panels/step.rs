use std::time::{Duration, Instant};

use gpui::{App, Context, Entity, Task, Window};

use super::desk::{Desk, Did, Do, Moment, Track, Tracks};
use super::room::{self, Session};
use super::{stray, work};
use crate::parts::layers;
use crate::rules::room::{
    self as rules, DRIFT_EVERY, EPISODE_KEPT, Follower, InStep, Mine, Place, Side, Spot, audio_to_take,
};
use crate::server::episodes::Audio;
use crate::server::library::Pick;
use crate::server::room_board::Status;
use crate::server::rooms::{Act, RoomState, Switch};
use crate::state::undo;

const LANDS_IN: Duration = Duration::from_secs(4);
const NEAR: f64 = 1.;
const HEEDED_IN: Duration = Duration::from_secs(1);

#[derive(Default)]
struct Asked {
    playing: Option<(bool, Instant)>,
    place: Option<(f64, Instant)>,
}

impl Asked {
    fn over(&self, mine: Mine, now: Instant) -> Mine {
        let fresh = |at: Instant| now.duration_since(at) < HEEDED_IN;
        let playing = self.playing.filter(|(_, at)| fresh(*at));
        let place = self.place.filter(|(_, at)| fresh(*at));
        Mine {
            paused: playing.map_or(mine.paused, |(playing, _)| !playing),
            position: place.map_or(mine.position, |(to, _)| to),
            ..mine
        }
    }
}

pub struct Step {
    desk: Entity<Desk>,
    session: Entity<Session>,
    step: InStep,
    follower: Follower,
    together: bool,
    state: Option<RoomState>,
    was: Moment,
    asked: bool,
    going: Option<Pick>,
    given: String,
    audio: Option<Audio>,
    heeded: Option<(Pick, Option<Audio>, bool)>,
    asking: Option<u64>,
    landing: Option<Instant>,
    returning: Option<Instant>,
    told: Asked,
    _clock: Task<()>,
}

fn loaded(moment: &Moment) -> bool {
    moment.length > 0. && moment.ready && !moment.waiting && !moment.seeking
}

pub fn heard(chosen: Audio, tracks: &Tracks) -> Option<Audio> {
    if matches!(chosen, Audio::Sub | Audio::Dub) {
        return Some(chosen);
    }
    let playing = |track: &&Track| Some(track.id) == tracks.sound;
    let track = tracks.sounds.iter().find(playing)?;
    let english = work::language(&track.language).as_deref() == Some("English");
    Some(if english { Audio::Dub } else { Audio::Sub })
}

impl Step {
    pub fn new(desk: Entity<Desk>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let session = room::session(cx);
        cx.observe_in(&session, window, |step, _, window, cx| step.look(window, cx)).detach();
        cx.observe_in(&desk, window, |step, _, window, cx| step.look(window, cx)).detach();
        cx.subscribe(&desk, |step, _, did: &Did, cx| step.did(*did, cx)).detach();
        cx.subscribe(&desk, |step, _, order: &Do, _| {
            if let Do::AskAudio(word) | Do::PickAudio(word) = order {
                step.audio = Some(Audio::from(word.as_str()));
            }
        })
        .detach();
        let left = session.clone();
        cx.on_release(move |_, cx| left.update(cx, |session, cx| session.set_with_room(false, cx))).detach();
        let clock = cx.spawn(async move |step, cx| {
            loop {
                cx.background_executor().timer(DRIFT_EVERY).await;
                if step.update(cx, |step, cx| step.drift(cx)).is_err() {
                    return;
                }
            }
        });
        Self {
            desk,
            session,
            step: InStep::default(),
            follower: Follower::default(),
            together: false,
            state: None,
            was: Moment::default(),
            asked: false,
            going: None,
            given: String::new(),
            audio: None,
            heeded: None,
            asking: None,
            landing: None,
            returning: None,
            told: Asked::default(),
            _clock: clock,
        }
    }

    fn side(&self, cx: &App) -> Option<Side> {
        let session = self.session.read(cx);
        let state = &session.room()?.state;
        Some(Side {
            playing: state.playing,
            position: session.position(),
            host: session.hosting(),
            sleep: self.desk.read(cx).sleep,
        })
    }

    fn mine(&self, cx: &App) -> Mine {
        let desk = self.desk.read(cx);
        let moment = desk.moment;
        Mine {
            position: desk.now(),
            duration: moment.length,
            paused: !moment.playing,
            ended: moment.ended,
            seeking: moment.seeking,
            loaded: loaded(&moment) && !desk.jumped,
        }
    }

    fn spot(&self, cx: &App) -> Spot {
        let session = self.session.read(cx);
        let playing = &self.desk.read(cx).playing;
        let (page, picked) = (playing.pick(), &playing.picked);
        let live = session.board().is_some_and(|board| board.status == Status::In);
        let room = session.room().map(|room| &room.state);
        Spot {
            linked: session.seated(),
            in_room: live && room.is_some(),
            host: session.hosting(),
            can_pick: session.can_pick(),
            picked_release: !picked.is_empty() && *picked != self.given,
            ..Spot::new(&page, room)
        }
    }

    fn order(&self, order: Do, cx: &mut Context<Self>) {
        self.desk.update(cx, |_, cx| cx.emit(order));
    }

    fn jumps(&self, cx: &mut Context<Self>) {
        self.desk.update(cx, |desk, _| desk.jumped = true);
    }

    fn quietly(&self, act: Option<Act>, cx: &mut Context<Self>) {
        if let Some(act) = act {
            self.session.update(cx, |session, _| session.quietly(act));
        }
    }

    fn send(&self, act: Act, cx: &mut Context<Self>) {
        let step = cx.weak_entity();
        self.session.update(cx, |session, cx| {
            let then = move |arrived: bool, cx: &mut App| {
                let words = step.update(cx, |step, _| step.step.sent(arrived)).ok().flatten();
                if let Some(words) = words {
                    undo::warn(words, None, cx);
                }
            };
            session.tried(act, then, cx);
        });
    }

    fn carry_out(&mut self, all: impl IntoIterator<Item = rules::Do>, cx: &mut Context<Self>) {
        for one in all {
            match one {
                rules::Do::Seek(to) => {
                    self.landing = Some(Instant::now() + LANDS_IN);
                    self.told.place = Some((to, Instant::now()));
                    self.jumps(cx);
                    self.order(Do::Seek(to), cx);
                }
                rules::Do::Play => {
                    self.told.playing = Some((true, Instant::now()));
                    self.order(Do::Play, cx);
                }
                rules::Do::Pause => {
                    self.told.playing = Some((false, Instant::now()));
                    self.order(Do::Pause, cx);
                }
                rules::Do::Speed(rate) => self.order(Do::Pull(rate), cx),
                rules::Do::Tell(act @ (Act::Ready(_) | Act::Browsing(_))) => self.quietly(Some(act), cx),
                rules::Do::Tell(act) => self.send(act, cx),
            }
        }
    }

    fn look(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.session.read(cx).just_came() {
            self.session.update(cx, |session, _| session.welcomed());
            self.follower.invited();
        }
        let page = self.desk.read(cx).playing.pick();
        if page.anime_id == 0 {
            return;
        }
        let spot = self.spot(cx);
        let placed = self.follower.look(&spot);
        self.move_along(&spot, &placed.place, placed.use_room_release, cx);
        self.tell_release(&spot, &placed.place, cx);
        self.stray(&placed.place, window, cx);
        self.join_in(placed.place == Place::Together, cx);
        self.hear_audio(&spot, cx);
    }

    fn move_along(&mut self, spot: &Spot, place: &Place, use_release: bool, cx: &mut Context<Self>) {
        let hash = self.desk.read(cx).playing.hash.to_lowercase();
        let go = match place {
            Place::Moving(pick) if self.going.as_ref() != Some(pick) => Some(pick.clone()),
            Place::Together if use_release && hash != spot.room_release.to_lowercase() => Some(spot.page.clone()),
            _ => None,
        };
        if !matches!(place, Place::Moving(_)) {
            self.going = None;
        }
        let Some(pick) = go else { return };
        self.going = Some(pick.clone());
        let from = Some(self.session.read(cx).position());
        self.given = spot.room_release.clone();
        self.order(Do::Open { pick, release: spot.room_release.clone(), from }, cx);
    }

    fn tell_release(&mut self, spot: &Spot, place: &Place, cx: &mut Context<Self>) {
        let desk = self.desk.read(cx);
        let (playing, before) = (desk.playing.clone(), desk.sleep);
        let state = self.session.read(cx).room().and_then(|room| room.state.audio);
        let audio = heard(self.chosen(cx), &desk.tracks).or(state).or(Some(Audio::Sub));
        let release = Switch {
            anime_id: playing.show,
            episode: playing.episode,
            info_hash: playing.hash,
            title: playing.title.to_string(),
            audio,
            position: self.mine(cx).position,
        };
        let mut sleep = before;
        let act = self.follower.playing(spot, place, &release, &mut sleep);
        if sleep != before {
            self.desk.update(cx, |desk, cx| desk.set_sleep(sleep, cx));
        }
        match act {
            Some(act @ Act::Episode(_)) => self.session.update(cx, |session, cx| {
                let kept = |arrived: bool, cx: &mut App| {
                    if !arrived {
                        undo::warn(EPISODE_KEPT, None, cx);
                    }
                };
                session.tried(act, kept, cx);
            }),
            act => self.quietly(act, cx),
        }
    }

    fn stray(&mut self, place: &Place, window: &mut Window, cx: &mut Context<Self>) {
        if *place == Place::Strayed && self.returning.is_some_and(|until| Instant::now() < until) {
            return;
        }
        if *place == Place::Together {
            self.returning = None;
        }
        if *place != Place::Strayed {
            if let Some(id) = self.asking.take() {
                window.defer(cx, move |window, cx| {
                    layers::close_one(id, window, cx);
                });
            }
            return;
        }
        if self.desk.read(cx).moment.playing {
            self.order(Do::Pause, cx);
        }
        if self.asking.is_none() {
            self.asking = Some(0);
            let (step, desk) = (cx.entity(), self.desk.clone());
            window.defer(cx, move |window, cx| {
                if step.read(cx).asking.is_none() {
                    return;
                }
                let id = stray::ask(step.clone(), desk, window, cx);
                step.update(cx, |step, _| step.asking = step.asking.map(|_| id));
            });
        }
    }

    pub fn lead(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.follower.play_for_everyone();
        self.look(window, cx);
        self.order(Do::Play, cx);
    }

    pub fn settled(&mut self) -> bool {
        self.asking.take().is_some()
    }

    pub fn go_on(&mut self, cx: &mut Context<Self>) {
        self.order(Do::Play, cx);
    }

    pub fn back(&mut self, cx: &mut Context<Self>) {
        let session = self.session.read(cx);
        let Some(pick) = session.at() else { return };
        let release = session.room().map(|room| room.state.info_hash.clone()).unwrap_or_default();
        let from = Some(session.position());
        self.follower.invited();
        self.going = Some(pick.clone());
        self.returning = Some(Instant::now() + LANDS_IN);
        self.given = release.clone();
        self.order(Do::Open { pick, release, from }, cx);
    }

    fn join_in(&mut self, together: bool, cx: &mut Context<Self>) {
        let (was, now) = (self.was, self.desk.read(cx).moment);
        self.was = now;
        let state = self.session.read(cx).room().map(|room| room.state.clone()).filter(|_| together);
        if self.together != together {
            self.together = together;
            self.desk.update(cx, |desk, _| desk.together = together);
            self.session.update(cx, |session, cx| session.set_with_room(together, cx));
            let mine = self.mine(cx);
            if together {
                let act = self.step.entered(&mine);
                self.quietly(act, cx);
            } else {
                let act = self.step.closed();
                self.quietly(act, cx);
                let left = self.step.left();
                self.carry_out([left], cx);
            }
        }
        let Some((state, side)) = state.zip(self.side(cx)) else {
            self.state = None;
            return;
        };
        let opened = was.length <= 0. && now.length > 0.;
        if self.state.as_ref() != Some(&state) || opened {
            self.state = Some(state);
            if now.length > 0. {
                let mine = self.told.over(self.mine(cx), Instant::now());
                let all = self.step.room_changed(&side, &mine);
                self.carry_out(all, cx);
            }
        }
        if was.seeking && !now.seeking && !std::mem::take(&mut self.asked) {
            let all = self.step.sought(&side, &self.mine(cx), false);
            self.carry_out(all, cx);
        }
        let moves = now.seeking || self.desk.read(cx).jumped;
        let act = self.step.loading(loaded(&now), moves);
        self.quietly(act, cx);
        let says = self.session.read(cx).board().and_then(|board| board.me()).map(|me| me.ready);
        let act = self.step.room_says_ready(says, &self.mine(cx));
        self.quietly(act, cx);
    }

    fn did(&mut self, did: Did, cx: &mut Context<Self>) {
        let now = Instant::now();
        match did {
            Did::Played => self.told.playing = Some((true, now)),
            Did::Paused | Did::SteppedOut => self.told.playing = Some((false, now)),
            Did::Sought(to) => self.told.place = Some((to, now)),
            Did::SteppedIn => {}
        }
        let side = self.side(cx).filter(|_| self.together);
        let mine = self.mine(cx);
        match did {
            Did::SteppedOut => return self.step.steps_out(),
            Did::SteppedIn => {
                let all = self.step.steps_in(side.as_ref(), &mine);
                return self.carry_out(all, cx);
            }
            _ => {}
        }
        let Some(side) = side else { return };
        match did {
            Did::SteppedOut | Did::SteppedIn => {}
            Did::Played => {
                let then = self.step.played(&side, &mine);
                self.carry_out(then, cx);
            }
            Did::Paused => {
                let act = self.step.paused(&side, &mine);
                self.carry_out(act.map(rules::Do::Tell), cx);
            }
            Did::Sought(to) => {
                self.asked = true;
                self.jumps(cx);
                let there = Mine { position: to, loaded: false, ..mine };
                let all = self.step.sought(&side, &there, true);
                self.carry_out(all, cx);
            }
        }
    }

    fn drift(&mut self, cx: &mut Context<Self>) {
        if !self.together {
            return;
        }
        let Some(side) = self.side(cx) else { return };
        let mine = self.mine(cx);
        let landing = self.landing.take().filter(|until| Instant::now() < *until);
        if landing.is_some() && (!mine.loaded || (mine.position - side.position).abs() > NEAR) {
            self.landing = landing;
            return;
        }
        if !mine.loaded {
            return;
        }
        let pull = self.step.drift(&side, &mine);
        self.carry_out(pull, cx);
    }

    fn chosen(&self, cx: &App) -> Audio {
        let asked = || Audio::from(self.desk.read(cx).prefs(cx).word("audio.prefer"));
        match self.audio.unwrap_or_else(asked) {
            Audio::Other => Audio::Sub,
            known => known,
        }
    }

    fn hear_audio(&mut self, spot: &Spot, cx: &mut Context<Self>) {
        if !spot.in_room {
            (self.audio, self.heeded) = (None, None);
            return;
        }
        let room = self.session.read(cx).room().and_then(|room| room.state.audio);
        let known = self.desk.read(cx).prefs_known(cx);
        let now = Some((spot.page.clone(), room, known));
        if self.heeded == now {
            return;
        }
        self.heeded = now;
        let chosen = self.chosen(cx);
        let heard = heard(chosen, &self.desk.read(cx).tracks);
        if let Some(audio) = audio_to_take(room, heard, chosen, spot.can_pick, known)
            && self.audio != Some(audio)
        {
            self.audio = Some(audio);
            self.order(Do::AskAudio(audio.word().to_string()), cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_episode_counts_as_loaded_once_it_can_go_on() {
        let open = Moment { length: 1400., ready: true, ..Moment::default() };
        assert!(!loaded(&Moment { ready: false, ..open }));
        assert!(loaded(&open));
        assert!(!loaded(&Moment::default()));
        assert!(!loaded(&Moment { waiting: true, ..open }) && !loaded(&Moment { seeking: true, ..open }));
    }

    #[test]
    fn a_room_that_waits_and_goes_on_at_once_keeps_playing() {
        let now = Instant::now();
        let shown = Mine { position: 4., duration: 1400., loaded: true, ..Mine::default() };
        let room = |playing| Side { playing, position: 9.8, ..Side::default() };
        let mut step = InStep::default();
        let first = step.room_changed(&room(false), &shown);
        assert!(first.contains(&rules::Do::Pause) && first.contains(&rules::Do::Seek(9.8)));
        let told = Asked { playing: Some((false, now)), place: Some((9.8, now)) };
        assert_eq!(step.room_changed(&room(true), &told.over(shown, now)), [rules::Do::Play]);
        let later = now + HEEDED_IN;
        assert_eq!(told.over(shown, later), shown);
    }

    #[test]
    fn whichever_is_ready_is_told_by_what_plays() {
        let track = |id, language: &str| Track { id, language: language.into(), ..Track::default() };
        let tracks = |sound| Tracks { sounds: vec![track(1, "jpn"), track(2, "eng")], sound, ..Tracks::default() };
        assert_eq!(heard(Audio::Either, &tracks(Some(1))), Some(Audio::Sub));
        assert_eq!(heard(Audio::Either, &tracks(Some(2))), Some(Audio::Dub));
        assert_eq!(heard(Audio::Either, &tracks(None)), None);
        assert_eq!(heard(Audio::Dub, &tracks(Some(1))), Some(Audio::Dub));
    }
}
