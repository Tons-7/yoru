use std::sync::LazyLock;
use std::time::Duration;

use regex::Regex;

use crate::server::episodes::Audio;
use crate::server::library::Pick;
use crate::server::room_board::{Line, LineKind, Pull, pull};
use crate::server::rooms::{Act, Member, Presence, RoomState, Suggestion, Switch};

use super::watching::Sleep;

const NEAR: f64 = 1.;
const NEAR_PAUSED: f64 = 0.25;
const END_SLACK: f64 = 0.5;
const END_REACH: f64 = 3.;
const POPUPS: usize = 3;
const POPUP_FOR: i64 = 5000;
const REACTION_FOR: i64 = 2000;
const SEAT_KEPT: i64 = 24 * 3_600_000;
const GROUPED_FROM: usize = 7;
const PICKS_SHOWN: usize = 2;
const TOLD: [&str; 5] = ["paused", "jumped", "switched", "suggests", "wants to join"];
const BROWSING_AFTER: Duration = Duration::from_millis(400);

pub const DRIFT_EVERY: Duration = Duration::from_secs(1);
pub const LONGEST_MESSAGE: usize = 500;
pub const LONGEST_NAME: usize = 32;

pub const REACTIONS: [&str; 8] = ["👍", "👎", "😂", "😮", "😭", "🔥", "❤️", "👏"];
pub const QUICK_REACTIONS: [&str; 3] = ["👍", "😂", "❤️"];
pub const EMOJI: [&str; 36] = [
    "👍", "👎", "👌", "🤝", "👋", "🫡", "😂", "🤣", "😅", "🥲", "😭", "😢", "😮", "😱", "🤯", "😳", "🤔", "👀", "😍",
    "🥰", "❤️", "🥹", "💔", "💀", "😬", "🤨", "😡", "😴", "🙈", "🍿", "🔥", "💯", "👏", "🙌", "🙏", "🎉",
];

pub const NOT_REACHED: &str = "That didn't reach the room.";
pub const HOST_PICKS_AUDIO: &str = "The host picks the audio in this room.";
pub const AUDIO_KEPT: &str = "The room kept its audio. Pick it again to try once more.";
pub const EPISODE_KEPT: &str = "The room didn't switch to this episode. Open it again to try once more.";
pub const NORMAL_SPEED: &str = "Everyone in the room watches at normal speed";
pub const OWN_FILE: &str = "This episode is a file of yours, so the room can't follow.";
pub const SUGGESTED: &str = "Suggested to the room.";
pub const RECONNECTING: &str = "Reconnecting to the room…";
pub const NOT_FOUND: &str = "Couldn't reach this room. Ask the host to send the link again.";
pub const ENDED: &str = "The room has ended.";
pub const UNSEATED: &str = "You're no longer in the room. Join again to go back in.";
pub const NO_MESSAGES: &str = "No messages yet. Pauses and jumps show up here too.";

#[derive(Clone, Debug, PartialEq)]
pub enum Do {
    Seek(f64),
    Play,
    Pause,
    Speed(f64),
    Tell(Act),
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Side {
    pub playing: bool,
    pub position: f64,
    pub host: bool,
    pub sleep: Sleep,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Mine {
    pub position: f64,
    pub duration: f64,
    pub paused: bool,
    pub ended: bool,
    pub seeking: bool,
    pub loaded: bool,
}

impl Mine {
    fn near(&self, room: &Side) -> bool {
        (self.position - room.position).abs() < NEAR
    }

    fn over(&self, room: &Side) -> bool {
        let end = self.duration;
        end.is_finite()
            && end > 0.
            && (room.position >= end - END_SLACK || self.ended && room.position >= end - END_REACH)
    }
}

#[derive(Clone, Debug, Default)]
pub struct InStep {
    ready: Option<bool>,
    room_says: Option<bool>,
    alone: bool,
    put_back: bool,
    failed: bool,
    apart: bool,
}

impl InStep {
    fn asleep(&mut self, room: &Side) -> bool {
        self.alone = room.sleep.fired() && (self.alone || !room.host);
        self.alone
    }

    fn report(&mut self, ready: bool) -> Option<Act> {
        let new = self.ready != Some(ready);
        self.ready = Some(ready);
        new.then_some(Act::Ready(ready))
    }

    pub fn entered(&mut self, mine: &Mine) -> Option<Act> {
        self.put_back = false;
        if mine.loaded { self.report(true) } else { self.closed() }
    }

    pub fn closed(&mut self) -> Option<Act> {
        if self.ready == Some(true) { self.report(false) } else { None }
    }

    pub fn left(&mut self) -> Do {
        self.ready = None;
        self.room_says = None;
        Do::Speed(1.)
    }

    pub fn steps_out(&mut self) {
        self.apart = true;
    }

    pub fn steps_in(&mut self, room: Option<&Side>, mine: &Mine) -> Vec<Do> {
        let was_apart = std::mem::take(&mut self.apart);
        match room.filter(|_| was_apart && mine.duration > 0.) {
            Some(room) => self.room_changed(room, &Mine { paused: true, ..*mine }),
            None => Vec::new(),
        }
    }

    pub fn room_changed(&mut self, room: &Side, mine: &Mine) -> Vec<Do> {
        if self.apart {
            return Vec::new();
        }
        if mine.over(room) {
            let early = !mine.ended && mine.position < mine.duration - END_SLACK;
            let end = early.then_some(Do::Seek(mine.duration));
            return std::iter::once(Do::Speed(1.)).chain(end).collect();
        }
        let mut then = Vec::new();
        if (mine.position - room.position).abs() > if room.playing { NEAR } else { NEAR_PAUSED } {
            then.push(Do::Seek(room.position));
        }
        if room.playing && mine.paused && !self.asleep(room) {
            then.push(Do::Play);
        }
        if !room.playing && !mine.paused {
            then.push(Do::Pause);
        }
        if !room.playing {
            then.push(Do::Speed(1.));
        }
        then
    }

    pub fn drift(&self, room: &Side, mine: &Mine) -> Option<Do> {
        if !room.playing || mine.paused || mine.seeking || mine.over(room) {
            return None;
        }
        match pull(mine.position, room.position) {
            Pull::Jump(to) => Some(Do::Seek(to)),
            Pull::Rate(rate) => Some(Do::Speed(rate)),
            Pull::Keep => None,
        }
    }

    pub fn played(&mut self, room: &Side, mine: &Mine) -> Option<Do> {
        self.apart = false;
        if !room.playing {
            return Some(Do::Tell(Act::Play));
        }
        let apart = !mine.near(room) && !mine.seeking && !mine.over(room);
        apart.then_some(Do::Seek(room.position))
    }

    pub fn paused(&mut self, room: &Side, mine: &Mine) -> Option<Act> {
        let own = room.playing && !mine.ended && !self.apart && !self.asleep(room);
        own.then_some(Act::Pause(mine.position))
    }

    pub fn sought(&mut self, room: &Side, mine: &Mine, asked: bool) -> Vec<Do> {
        let moved = !mine.near(room);
        let alone = self.asleep(room);
        let own = moved && asked && !alone;
        let returned = std::mem::take(&mut self.put_back);
        if moved && !own && !alone && !returned && !room.playing {
            self.put_back = true;
            return vec![Do::Seek(room.position)];
        }
        self.ready = None;
        let ready = if mine.loaded || !own { self.report(mine.loaded) } else { None };
        let seek = own.then_some(Act::Seek(mine.position));
        seek.into_iter().chain(ready).map(Do::Tell).collect()
    }

    pub fn loading(&mut self, loaded: bool, seeking: bool) -> Option<Act> {
        if seeking { None } else { self.report(loaded) }
    }

    pub fn room_says_ready(&mut self, ready: Option<bool>, mine: &Mine) -> Option<Act> {
        let changed = self.room_says != ready;
        self.room_says = ready;
        if !changed || ready != Some(false) || self.ready != Some(true) {
            return None;
        }
        self.ready = None;
        if mine.loaded && !mine.seeking { self.report(true) } else { None }
    }

    pub fn sent(&mut self, arrived: bool) -> Option<&'static str> {
        let first = !arrived && !self.failed;
        self.failed = !arrived;
        first.then_some(NOT_REACHED)
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Spot {
    pub linked: bool,
    pub in_room: bool,
    pub room: Option<Pick>,
    pub room_release: String,
    pub page: Pick,
    pub picked_release: bool,
    pub host: bool,
    pub can_pick: bool,
}

impl Spot {
    pub fn new(page: &Pick, room: Option<&RoomState>) -> Self {
        let at = room.map(|state| Pick { anime_id: state.anime_id, episode: state.episode });
        let release = room.map_or_else(String::new, |state| state.info_hash.clone());
        Self { page: page.clone(), room: at, room_release: release, ..Self::default() }
    }

    fn off(&self) -> bool {
        self.in_room && self.room.as_ref().is_some_and(|room| *room != self.page)
    }

    fn with_room(&self) -> bool {
        self.in_room && self.room.as_ref() == Some(&self.page)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Place {
    Alone,
    Together,
    Moving(Pick),
    Strayed,
    Leading,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Placed {
    pub place: Place,
    pub use_room_release: bool,
}

type Seen = (bool, Option<Pick>, Pick);
type Told = (String, Pick, bool);

#[derive(Clone, Debug, Default)]
pub struct Follower {
    invited: bool,
    with_room: bool,
    moving: bool,
    known: Option<Pick>,
    held: Option<Pick>,
    seen: Option<Seen>,
    told_episode: Option<Told>,
    told_release: Option<Told>,
}

impl Follower {
    pub fn invited(&mut self) {
        self.invited = true;
    }

    pub fn play_for_everyone(&mut self) {
        self.held = None;
    }

    pub fn look(&mut self, spot: &Spot) -> Placed {
        self.strays(spot);
        let seen = (spot.in_room, spot.room.clone(), spot.page.clone());
        let mut use_room_release = false;
        if self.seen.as_ref() != Some(&seen) {
            self.seen = Some(seen);
            use_room_release = self.follow(spot) && !spot.room_release.is_empty();
        }
        self.moving &= spot.off();
        let strayed = self.strays(spot);
        let place = match &spot.room {
            Some(room) if self.moving => Place::Moving(room.clone()),
            _ if strayed => Place::Strayed,
            _ if spot.off() => Place::Leading,
            Some(_) if spot.in_room => Place::Together,
            _ => Place::Alone,
        };
        Placed { place, use_room_release }
    }

    fn strays(&mut self, spot: &Spot) -> bool {
        let off = spot.off();
        let straying = off && !spot.can_pick && spot.room == self.known && !self.moving;
        if straying {
            self.held = Some(spot.page.clone());
        } else if !spot.linked || spot.room.as_ref() == Some(&spot.page) || self.held.as_ref() != Some(&spot.page) {
            self.held = None;
        }
        straying || off && spot.can_pick && self.held.is_some()
    }

    fn follow(&mut self, spot: &Spot) -> bool {
        let Some(room) = spot.room.as_ref().filter(|_| spot.in_room) else { return false };
        let moved = self.known.as_ref().is_some_and(|known| known != room);
        let invited = std::mem::take(&mut self.invited);
        self.known = Some(room.clone());
        if *room == spot.page {
            self.with_room = true;
            return invited && !spot.can_pick && !spot.picked_release;
        }
        if !invited && !(self.with_room && moved) {
            self.with_room = false;
            return false;
        }
        self.moving = true;
        true
    }

    pub fn playing(&mut self, spot: &Spot, place: &Place, release: &Switch, sleep: &mut Sleep) -> Option<Act> {
        if !spot.in_room || release.info_hash.is_empty() {
            (self.told_episode, self.told_release) = (None, None);
            return None;
        }
        let told = |last: &mut Option<Told>, strayed: bool| {
            let now = Some((release.info_hash.clone(), spot.page.clone(), strayed));
            let new = *last != now;
            *last = now;
            new
        };
        let new_episode = told(&mut self.told_episode, *place == Place::Strayed);
        let new_release = told(&mut self.told_release, false);
        if new_episode && *place == Place::Leading && spot.can_pick {
            sleep.woken();
            return Some(Act::Episode(release.clone()));
        }
        let other = spot.room_release != release.info_hash.to_lowercase();
        (new_release && spot.with_room() && spot.host && other).then(|| Act::Release(release.clone()))
    }
}

pub fn audio_to_take(
    room: Option<Audio>,
    heard: Option<Audio>,
    chosen: Audio,
    can_pick: bool,
    settings_known: bool,
) -> Option<Audio> {
    let mine = heard.filter(|_| can_pick).unwrap_or(chosen);
    room.filter(|audio| *audio != mine || !can_pick && !settings_known)
}

pub fn pick_audio(audio: Audio, in_room: bool, can_pick: bool) -> Result<Option<Act>, &'static str> {
    if in_room && !can_pick {
        return Err(HOST_PICKS_AUDIO);
    }
    let heard = if audio == Audio::Dub { Audio::Dub } else { Audio::Sub };
    Ok(in_room.then_some(Act::Audio(heard)))
}

pub fn browsing(in_room: bool, with_room: bool, room_says: bool) -> Option<(Act, Duration)> {
    let away = !with_room;
    let wait = if away { BROWSING_AFTER } else { Duration::ZERO };
    (in_room && room_says != away).then_some((Act::Browsing(away), wait))
}

pub fn seat_still_good(kept_at: i64, now: i64) -> bool {
    now - kept_at < SEAT_KEPT
}

pub fn strayed_words(title: &str, episode: i64, can_pick: bool) -> String {
    let title = if title.is_empty() { "something else" } else { title };
    let who = if can_pick { "You can change what's playing now." } else { "The host changes what's playing." };
    format!("The room is watching {title}, episode {episode}. {who}")
}

pub fn presence_words(presence: Presence) -> &'static str {
    match presence {
        Presence::Ready => "Ready",
        Presence::Loading => "Loading",
        Presence::Browsing => "Browsing",
        Presence::Away => "Away",
    }
}

pub fn groups(members: &[Member]) -> Vec<(&'static str, Vec<&Member>)> {
    if members.len() < GROUPED_FROM {
        return vec![("", members.iter().collect())];
    }
    let group = |member: &Member| match member.presence() {
        Presence::Ready => "Watching",
        Presence::Loading => "Loading",
        Presence::Browsing | Presence::Away => "Away",
    };
    let of = |name| (name, members.iter().filter(|m| group(m) == name).collect::<Vec<_>>());
    ["Watching", "Loading", "Away"].map(of).into_iter().filter(|(_, list)| !list.is_empty()).collect()
}

pub fn summary(members: &[Member], hosting: bool) -> String {
    let watching = members.iter().filter(|m| m.connected).count();
    let host = members.iter().find(|m| m.host).filter(|m| !m.name.is_empty());
    let who = match host {
        _ if hosting => "you host".into(),
        Some(host) => format!("{} hosts", host.name),
        None => "no host".into(),
    };
    format!("{watching} watching · {who}")
}

pub fn leave_words(members: &[Member]) -> String {
    match members.iter().find(|m| !m.host && m.connected) {
        Some(next) => format!("{} hosts after you leave.", next.name),
        None => "The room ends when everyone leaves.".into(),
    }
}

fn names(all: &[&str]) -> String {
    match all {
        [first, second, _, ..] => format!("{first}, {second} and {} more", all.len() - 2),
        few => few.join(" and "),
    }
}

fn or_you<'a>(name: &'a str, mine: &str) -> &'a str {
    if !mine.is_empty() && name == mine { "you" } else { name }
}

pub fn waiting_words(state: &RoomState, waiting_for: &[String], mine: &str) -> Option<String> {
    let all: Vec<_> = waiting_for.iter().map(|name| or_you(name, mine)).collect();
    (state.waiting && !all.is_empty()).then(|| format!("Waiting for {} to load…", names(&all)))
}

pub fn waiting_short(state: &RoomState, waiting_for: &[String], mine: &str) -> Option<String> {
    match waiting_for {
        _ if !state.waiting => None,
        [] => None,
        [one] => Some(format!("Waiting for {}…", or_you(one, mine))),
        all => Some(format!("Waiting for {} people…", all.len())),
    }
}

pub fn knock_words(asking: &[&str]) -> Option<String> {
    match asking {
        [] => None,
        [one] => Some(format!("{one} wants to join")),
        all => Some(format!("{} want to join", names(all))),
    }
}

pub fn suggested_by(pick: &Suggestion, me: &str) -> String {
    format!("Suggested by {}", if pick.member == me { "you" } else { &pick.by })
}

pub fn take_back_words(pick: &Suggestion, me: &str, host: bool) -> Option<&'static str> {
    match pick.member == me {
        true => Some("Take back"),
        false => host.then_some("Dismiss"),
    }
}

pub fn more_picks_words(count: usize, all: bool) -> Option<String> {
    let more = count.checked_sub(PICKS_SHOWN).filter(|more| *more > 0)?;
    Some(match more {
        _ if all => "Fewer suggestions".into(),
        1 => "1 more suggestion".into(),
        _ => format!("{more} more suggestions"),
    })
}

pub fn badge(unread: usize) -> Option<String> {
    match unread {
        0 => None,
        1..=9 => Some(unread.to_string()),
        _ => Some("9+".into()),
    }
}

pub fn rail_words(watching: Option<usize>, asking: usize, unread: usize) -> String {
    let watching = watching.map_or("reconnecting".to_string(), |count| format!("{count} watching"));
    let messages = match unread.saturating_sub(asking) {
        0 => None,
        1 => Some("1 new message".to_string()),
        count => Some(format!("{count} new messages")),
    };
    let asking = match asking {
        0 => None,
        1 => Some("someone wants to join".to_string()),
        count => Some(format!("{count} want to join")),
    };
    [Some("Room".to_string()), Some(watching), asking, messages].into_iter().flatten().collect::<Vec<_>>().join(", ")
}

pub fn same_sender(before: Option<&Line>, line: &Line) -> bool {
    fn sender(line: &Line) -> &str {
        match line.kind {
            LineKind::Event => "",
            _ if line.member.is_empty() => &line.from,
            _ => &line.member,
        }
    }
    let goes_on = line.kind != LineKind::Event && line.reply.is_none();
    goes_on && before.is_some_and(|before| sender(before) == sender(line))
}

pub fn give_back(text: &str, draft: &str) -> String {
    let both = if draft.is_empty() { text.to_string() } else { format!("{text} {draft}") };
    if both.encode_utf16().count() <= LONGEST_MESSAGE { both } else { draft.to_string() }
}

static ONLY_EMOJI: LazyLock<Option<Regex>> = LazyLock::new(|| {
    let joined = r"[[\p{Emoji}\p{Unassigned}]&&\p{Extended_Pictographic}]";
    let picture = format!("[{joined}--[©®™]]");
    let tone = r"(?:\x{FE0F}|\p{Emoji_Modifier})?";
    let tags = r"[\x{E0020}-\x{E007F}]*";
    let space = r"[[\s--\x{85}]\x{FEFF}]*";
    let flag = r"\p{Regional_Indicator}\p{Regional_Indicator}";
    let key = r"[#*0-9]\x{FE0F}?\x{20E3}";
    let one = format!(r"(?:{flag}|{key}|{picture}{tone}{tags}(?:\x{{200D}}{joined}{tone})*)");
    Regex::new(&format!("^(?:{one}{space}){{1,30}}$")).ok()
});

pub fn only_emoji(text: &str) -> bool {
    text.encode_utf16().count() <= 300 && ONLY_EMOJI.as_ref().is_some_and(|rule| rule.is_match(text))
}

#[derive(Clone, Debug, PartialEq)]
pub struct Popup {
    pub line: Line,
    pub count: usize,
    until: i64,
}

#[derive(Clone, Debug, Default)]
pub struct Popups {
    seen: u64,
    off: bool,
    shown: Vec<Popup>,
    more: usize,
    more_until: i64,
}

impl Popups {
    pub fn new(seen: u64) -> Self {
        Self { seen, ..Self::default() }
    }

    pub fn shown(&self) -> &[Popup] {
        if self.off { &[] } else { &self.shown }
    }

    pub fn more_words(&self) -> Option<String> {
        (self.more > 0 && !self.off).then(|| format!("+{} more in the chat", self.more))
    }

    pub fn update<'a>(&mut self, lines: impl IntoIterator<Item = &'a Line>, on: bool, now: i64) {
        self.off = !on;
        self.shown.retain(|popup| now < popup.until);
        if now >= self.more_until {
            self.more = 0;
        }
        let seen = self.seen;
        let mut new = Vec::new();
        for line in lines.into_iter().filter(|line| line.id > seen) {
            self.seen = line.id;
            if on && worth_telling(line) {
                new.push(line.id);
                self.add(line, now);
            }
        }
        let extra = self.shown.len().saturating_sub(POPUPS);
        let lost = self.shown.drain(..extra).filter(|p| p.line.kind == LineKind::Chat && new.contains(&p.line.id));
        let lost = lost.count();
        if lost > 0 {
            self.more += lost;
            self.more_until = now + POPUP_FOR;
        }
    }

    fn add(&mut self, line: &Line, now: i64) {
        let reaction = line.kind == LineKind::React;
        let until = now + if reaction { REACTION_FOR } else { POPUP_FOR };
        let same = |p: &&mut Popup| reaction && p.line.kind == LineKind::React && p.line.text == line.text;
        match self.shown.iter_mut().find(same) {
            Some(popup) => {
                popup.count += 1;
                popup.until = until;
            }
            None => self.shown.push(Popup { line: line.clone(), count: 1, until }),
        }
    }
}

fn worth_telling(line: &Line) -> bool {
    line.kind != LineKind::Event || TOLD.iter().any(|word| line.text.contains(word))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::server::room_board::Quote;

    fn pick(anime_id: i64, episode: i64) -> Pick {
        Pick { anime_id, episode }
    }

    fn side(playing: bool, position: f64) -> Side {
        Side { playing, position, ..Side::default() }
    }

    fn mine(position: f64) -> Mine {
        Mine { position, duration: 1400., loaded: true, ..Mine::default() }
    }

    fn spot(page: Pick, room: Pick, can_pick: bool) -> Spot {
        Spot { linked: true, in_room: true, room: Some(room), page, can_pick, ..Spot::default() }
    }

    fn line(id: u64, kind: LineKind, text: &str) -> Line {
        Line {
            id,
            kind,
            from: "Bo".into(),
            member: "b".into(),
            text: text.into(),
            message: None,
            reacts: Vec::new(),
            reply: None,
        }
    }

    #[test]
    fn a_change_is_followed_by_jumping_only_when_far_off() {
        let mut step = InStep::default();
        let paused = Mine { paused: true, ..mine(10.) };
        assert_eq!(step.room_changed(&side(true, 10.9), &paused), [Do::Play]);
        assert_eq!(step.room_changed(&side(true, 11.1), &mine(10.)), [Do::Seek(11.1)]);
        let stopped = [Do::Seek(10.3), Do::Pause, Do::Speed(1.)];
        assert_eq!(step.room_changed(&side(false, 10.3), &mine(10.)), stopped);
        assert_eq!(step.room_changed(&side(true, 1399.6), &mine(10.)), [Do::Speed(1.), Do::Seek(1400.)]);
    }

    #[test]
    fn a_sleeping_guest_stops_alone_and_a_host_stops_the_room() {
        let mut step = InStep::default();
        let guest = Side { sleep: Sleep::Fired, ..side(true, 10.) };
        assert_eq!(step.paused(&guest, &mine(10.)), None);
        assert!(step.room_changed(&guest, &Mine { paused: true, ..mine(10.) }).is_empty());
        let host = Side { host: true, ..guest };
        assert_eq!(InStep::default().paused(&host, &mine(10.)), Some(Act::Pause(10.)));
        assert_eq!(step.paused(&host, &mine(10.)), None);
    }

    #[test]
    fn a_phone_that_steps_out_pauses_alone_and_finds_the_room_again() {
        let mut step = InStep::default();
        let paused = Mine { paused: true, ..mine(10.) };
        step.steps_out();
        assert_eq!(step.paused(&side(true, 10.), &mine(10.)), None);
        assert!(step.room_changed(&side(true, 40.), &paused).is_empty());
        assert_eq!(step.steps_in(Some(&side(true, 40.)), &mine(10.)), [Do::Seek(40.), Do::Play]);
        assert!(step.steps_in(Some(&side(true, 90.)), &paused).is_empty());
        step.steps_out();
        assert_eq!(step.steps_in(Some(&side(false, 40.)), &paused), [Do::Seek(40.), Do::Speed(1.)]);
        step.steps_out();
        assert!(step.steps_in(Some(&side(true, 40.)), &Mine::default()).is_empty());
        assert_eq!(step.room_changed(&side(true, 10.), &paused), [Do::Play]);
        step.steps_out();
        assert_eq!(step.played(&side(true, 40.), &paused), Some(Do::Seek(40.)));
        assert_eq!(step.paused(&side(true, 40.), &mine(40.)), Some(Act::Pause(40.)));
    }

    #[test]
    fn an_invited_guest_keeps_a_release_picked_by_hand() {
        let at = spot(pick(1, 1), pick(1, 1), false);
        let at = Spot { room_release: "ab".into(), ..at };
        let invited = |spot: &Spot| {
            let mut follower = Follower::default();
            follower.invited();
            follower.look(spot).use_room_release
        };
        assert!(invited(&at));
        assert!(!invited(&Spot { picked_release: true, ..at }));
    }

    #[test]
    fn only_seeks_someone_asked_for_move_the_room() {
        let mut step = InStep::default();
        let tell = [Do::Tell(Act::Seek(300.)), Do::Tell(Act::Ready(true))];
        assert_eq!(step.sought(&side(false, 10.), &mine(300.), true), tell);
        assert_eq!(step.sought(&side(false, 10.), &mine(300.), false), [Do::Seek(10.)]);
        assert_eq!(step.sought(&side(false, 10.), &mine(300.), false), [Do::Tell(Act::Ready(true))]);
    }

    #[test]
    fn readiness_is_told_when_it_changes() {
        let mut step = InStep::default();
        assert_eq!(step.entered(&mine(0.)), Some(Act::Ready(true)));
        assert_eq!(step.loading(true, false), None);
        assert_eq!(step.loading(false, true), None);
        assert_eq!(step.loading(false, false), Some(Act::Ready(false)));
        assert_eq!(step.loading(true, false), Some(Act::Ready(true)));
        assert_eq!(step.room_says_ready(Some(false), &mine(0.)), Some(Act::Ready(true)));
        assert_eq!(step.room_says_ready(Some(false), &mine(0.)), None);
        assert_eq!(step.closed(), Some(Act::Ready(false)));
    }

    #[test]
    fn a_lost_act_is_told_once() {
        let mut step = InStep::default();
        assert_eq!(step.sent(false), Some(NOT_REACHED));
        assert_eq!(step.sent(false), None);
        assert_eq!(step.sent(true), None);
        assert_eq!(step.sent(false), Some(NOT_REACHED));
    }

    #[test]
    fn guests_follow_the_room_until_they_wander_off() {
        let mut follower = Follower::default();
        let place = |f: &mut Follower, page, room| f.look(&spot(page, room, false)).place;
        assert_eq!(place(&mut follower, pick(1, 1), pick(1, 1)), Place::Together);
        assert_eq!(place(&mut follower, pick(1, 1), pick(1, 2)), Place::Moving(pick(1, 2)));
        assert_eq!(place(&mut follower, pick(1, 2), pick(1, 2)), Place::Together);
        assert_eq!(place(&mut follower, pick(5, 1), pick(1, 2)), Place::Strayed);
        assert_eq!(place(&mut follower, pick(5, 1), pick(1, 3)), Place::Strayed);
        follower.invited();
        assert_eq!(place(&mut follower, pick(1, 1), pick(1, 3)), Place::Moving(pick(1, 3)));
    }

    #[test]
    fn a_leader_takes_everyone_along_once() {
        let mut follower = Follower::default();
        let mut sleep = Sleep::Fired;
        follower.look(&spot(pick(1, 1), pick(1, 1), true));
        let at = spot(pick(1, 2), pick(1, 1), true);
        let place = follower.look(&at).place;
        assert_eq!(place, Place::Leading);
        let release = Switch { anime_id: 1, episode: 2, info_hash: "AB".into(), ..Switch::default() };
        assert_eq!(follower.playing(&at, &place, &release, &mut sleep), Some(Act::Episode(release.clone())));
        assert_eq!(sleep, Sleep::Off);
        assert_eq!(follower.playing(&at, &place, &release, &mut sleep), None);
    }

    #[test]
    fn the_host_tells_the_room_when_the_release_changes() {
        let mut follower = Follower::default();
        let mut sleep = Sleep::Off;
        let here = spot(pick(1, 1), pick(1, 1), true);
        let at = Spot { host: true, room_release: "ab".into(), ..here };
        let place = follower.look(&at).place;
        let mut release = Switch { info_hash: "AB".into(), ..Switch::default() };
        assert_eq!(follower.playing(&at, &place, &release, &mut sleep), None);
        release.info_hash = "CD".into();
        assert_eq!(follower.playing(&at, &place, &release, &mut sleep), Some(Act::Release(release)));
    }

    #[test]
    fn popups_keep_three_and_count_the_rest() {
        let mut popups = Popups::new(1);
        let old = line(1, LineKind::Chat, "old");
        let chats: Vec<_> = (2..=6).map(|id| line(id, LineKind::Chat, "hi")).collect();
        popups.update(std::iter::once(&old).chain(&chats), true, 0);
        let ids: Vec<_> = popups.shown().iter().map(|p| p.line.id).collect();
        assert_eq!((ids, popups.more_words().as_deref()), (vec![4, 5, 6], Some("+2 more in the chat")));
        popups.update([&line(7, LineKind::React, "🔥"), &line(8, LineKind::React, "🔥")], true, 4000);
        assert_eq!(popups.shown().last().map(|p| (p.line.id, p.count)), Some((7, 2)));
        popups.update([&line(9, LineKind::Event, "Bo played")], true, 5000);
        assert_eq!((popups.shown().len(), popups.more_words()), (1, None));
        popups.update([], true, 6000);
        assert!(popups.shown().is_empty());
    }

    #[test]
    fn messages_of_only_emoji_are_found() {
        for text in ["👍", "🇯🇵 ❤️", "1️⃣", "👩‍👩‍👧", "👋🏽👋"] {
            assert!(only_emoji(text), "{text}");
        }
        for text in ["", "hi 👍", "©", "1", "🇯", " 👍"] {
            assert!(!only_emoji(text), "{text}");
        }
        assert!(EMOJI.iter().chain(&REACTIONS).all(|emoji| only_emoji(emoji)));
    }

    #[test]
    fn a_lost_message_goes_back_into_the_box_when_it_fits() {
        assert_eq!(give_back("hello", ""), "hello");
        assert_eq!(give_back("hello", "you"), "hello you");
        assert_eq!(give_back(&"a".repeat(498), "you"), "you");
        let chat = line(1, LineKind::Chat, "a");
        assert!(same_sender(Some(&chat), &line(2, LineKind::React, "b")));
        assert!(!same_sender(Some(&line(1, LineKind::Event, "a")), &chat) && !same_sender(None, &chat));
    }

    #[test]
    fn a_reply_shows_who_says_it_again() {
        let chat = line(1, LineKind::Chat, "a");
        let reply = Line { reply: Some(Quote::default()), ..line(2, LineKind::Chat, "b") };
        assert!(!same_sender(Some(&chat), &reply) && same_sender(Some(&reply), &line(3, LineKind::Chat, "c")));
    }

    #[test]
    fn only_the_leader_picks_the_audio() {
        assert_eq!(pick_audio(Audio::Dub, true, false), Err(HOST_PICKS_AUDIO));
        assert_eq!(pick_audio(Audio::Either, true, true), Ok(Some(Act::Audio(Audio::Sub))));
        assert_eq!(pick_audio(Audio::Dub, false, false), Ok(None));
        assert_eq!(browsing(true, false, false), Some((Act::Browsing(true), BROWSING_AFTER)));
        assert_eq!(browsing(true, true, true), Some((Act::Browsing(false), Duration::ZERO)));
        assert_eq!((browsing(true, true, false), browsing(false, false, false)), (None, None));
        assert!(seat_still_good(0, SEAT_KEPT - 1) && !seat_still_good(0, SEAT_KEPT));
    }

    #[test]
    fn people_are_told_in_words() {
        let waiting = RoomState { waiting: true, ..RoomState::default() };
        let all = ["A", "B", "C", "D"].map(String::from);
        assert_eq!(waiting_words(&waiting, &all, "").as_deref(), Some("Waiting for A, B and 2 more to load…"));
        assert_eq!(waiting_words(&waiting, &all[..2], "B").as_deref(), Some("Waiting for A and you to load…"));
        assert_eq!(waiting_short(&waiting, &all[..1], "B").as_deref(), Some("Waiting for A…"));
        assert_eq!(waiting_short(&waiting, &all[..1], "A").as_deref(), Some("Waiting for you…"));
        assert_eq!(knock_words(&["A"]).as_deref(), Some("A wants to join"));
        assert_eq!(more_picks_words(3, false).as_deref(), Some("1 more suggestion"));
        assert_eq!(badge(12).as_deref(), Some("9+"));
        assert_eq!(rail_words(Some(3), 0, 0), "Room, 3 watching");
        assert_eq!(rail_words(Some(1), 1, 3), "Room, 1 watching, someone wants to join, 2 new messages");
        assert_eq!(rail_words(None, 2, 3), "Room, reconnecting, 2 want to join, 1 new message");
    }
}
