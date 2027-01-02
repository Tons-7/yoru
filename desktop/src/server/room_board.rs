use std::collections::{HashSet, VecDeque};

use serde::Deserialize;

use super::episodes::Audio;
use super::rooms::{Member, Room, RoomState, Seat, Suggestion};

const LINES: usize = 200;
const CLOCK_SAMPLES: usize = 12;
const CLOCK_JUMP: i64 = 1000;
const CLOCK_SETTLE: i64 = 4000;
const DRIFT_JUMP: f64 = 3.;
const DRIFT_START: f64 = 0.6;
const DRIFT_DONE: f64 = 0.15;
const DRIFT_RATE: f64 = 0.03;

words! {
    Reason {
        Play = "play",
        Pause = "pause",
        Seek = "seek",
        Ready = "ready",
        Buffering = "buffering",
        Episode = "episode",
        Show = "show",
        Audio = "audio",
    }
}

shapes! {
    Reactor { member: String, name: String }

    Reacts { emoji: String, by: Vec<Reactor> }

    Changed { state: RoomState, by: String, reason: Reason, title: String, waiting_for: Vec<String> }

    Quote { id: i64, from: String, member: String, text: String }

    Said {
        id: Option<i64>,
        from: String,
        member: String,
        text: String,
        reacts: Vec<Reacts>,
        reply: Option<Quote>,
    }

    Reacted { id: i64, reacts: Vec<Reacts> }

    Knock { member: String, name: String }

    Picked { pick: Suggestion }

    Moved { link: String }
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum Event {
    Tick,
    Room(Box<Room>),
    State(Box<Changed>),
    Suggest(Picked),
    Chat(Said),
    React(Said),
    Reacts(Reacted),
    Link(Moved),
    Knock(Knock),
    Unknock(Knock),
    Pending,
    Refused,
    Admitted,
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sample {
    pub offset: i64,
    pub skew: i64,
    pub ran: i64,
}

#[derive(Clone, Debug, PartialEq)]
pub enum News {
    Event(Event, Option<Sample>),
    Status(Status),
    Unreachable(bool),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Status {
    #[default]
    Connecting,
    Pending,
    In,
    Refused,
    Unseated,
    Ended,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineKind {
    Chat,
    React,
    Event,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub id: u64,
    pub kind: LineKind,
    pub from: String,
    pub member: String,
    pub text: String,
    pub message: Option<i64>,
    pub reacts: Vec<Reacts>,
    pub reply: Option<Quote>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Pull {
    Jump(f64),
    Rate(f64),
    Keep,
}

pub fn pull(mine: f64, room: f64) -> Pull {
    let ahead = mine - room;
    match ahead.abs() {
        gap if gap > DRIFT_JUMP => Pull::Jump(room),
        gap if gap > DRIFT_START => Pull::Rate(if ahead > 0. { 1. - DRIFT_RATE } else { 1. + DRIFT_RATE }),
        gap if gap < DRIFT_DONE => Pull::Rate(1.),
        _ => Pull::Keep,
    }
}

#[derive(Clone, Debug, Default)]
pub struct Board {
    me: String,
    pub status: Status,
    pub unreachable: bool,
    pub room: Option<Room>,
    pub lines: VecDeque<Line>,
    pub knocks: Vec<Knock>,
    pub waiting_for: Vec<String>,
    pub invite: Option<String>,
    asked: HashSet<String>,
    clock: VecDeque<Sample>,
    made: u64,
}

fn told(change: &Changed) -> Option<String> {
    let by = &change.by;
    let episode = change.state.episode;
    if by.is_empty() {
        return None;
    }
    Some(match change.reason {
        Reason::Pause => format!("{by} paused"),
        Reason::Play => format!("{by} played"),
        Reason::Seek => format!("{by} jumped"),
        Reason::Episode => format!("{by} switched to episode {episode}"),
        Reason::Show if change.title.is_empty() => format!("{by} switched to another show, episode {episode}"),
        Reason::Show => format!("{by} switched to {}, episode {episode}", change.title),
        Reason::Audio if change.state.audio == Some(Audio::Dub) => format!("{by} switched everyone to the English dub"),
        Reason::Audio => format!("{by} switched everyone to Japanese audio"),
        Reason::Ready | Reason::Buffering | Reason::Other => return None,
    })
}

fn flip(reacts: &mut Vec<Reacts>, emoji: &str, me: Reactor) {
    let Some(at) = reacts.iter().position(|r| r.emoji == emoji) else {
        reacts.push(Reacts { emoji: emoji.into(), by: vec![me] });
        return;
    };
    let by = &mut reacts[at].by;
    match by.iter().position(|r| r.member == me.member) {
        Some(mine) => drop(by.remove(mine)),
        None => by.push(me),
    }
    if by.is_empty() {
        reacts.remove(at);
    }
}

impl Board {
    pub fn new(seat: &Seat) -> Self {
        let invite = Some(seat.invite.clone()).filter(|link| !link.is_empty());
        Self { me: seat.member.clone(), invite, ..Self::default() }
    }

    pub fn apply(&mut self, news: News) {
        match news {
            News::Status(status) => self.status = status,
            News::Unreachable(on) => self.unreachable = on,
            News::Event(event, sample) => {
                if let Some(sample) = sample {
                    self.tune(sample);
                }
                self.hear(event);
            }
        }
    }

    fn tune(&mut self, sample: Sample) {
        if self.clock.len() == CLOCK_SAMPLES {
            self.clock.pop_front();
        }
        self.clock.push_back(sample);
    }

    pub fn offset(&self) -> i64 {
        let Some(last) = self.clock.back() else { return 0 };
        let near = |s: &&Sample| (s.skew - last.skew).abs() < CLOCK_JUMP;
        let settled = self.clock.iter().find(near).is_some_and(|first| last.ran - first.ran >= CLOCK_SETTLE);
        let best = self.clock.iter().filter(|s| !settled || near(s)).map(|s| s.offset).max();
        best.unwrap_or_default()
    }

    pub fn position(&self, now: i64) -> f64 {
        self.room.as_ref().map_or(0., |room| room.state.position(now + self.offset()))
    }

    pub fn me(&self) -> Option<&Member> {
        self.room.as_ref()?.members.iter().find(|m| m.id == self.me)
    }

    pub fn hosting(&self) -> bool {
        self.me().is_some_and(|me| me.host)
    }

    fn line(&mut self, kind: LineKind, said: Said) {
        if self.lines.len() == LINES {
            self.lines.pop_front();
        }
        self.made += 1;
        let Said { id: message, from, member, text, reacts, reply } = said;
        self.lines.push_back(Line { id: self.made, kind, from, member, text, message, reacts, reply });
    }

    fn event(&mut self, text: String) {
        self.line(LineKind::Event, Said { text, ..Said::default() });
    }

    fn hear(&mut self, event: Event) {
        match event {
            Event::Pending => self.status = Status::Pending,
            Event::Refused => self.status = Status::Refused,
            Event::Room(room) => self.enter(*room),
            Event::State(change) => {
                if let Some(text) = told(&change) {
                    self.event(text);
                }
                let Changed { state, waiting_for, .. } = *change;
                self.waiting_for = waiting_for;
                if let Some(room) = &mut self.room {
                    room.state = state;
                }
            }
            Event::Suggest(Picked { pick }) => {
                self.event(format!("{} suggests {}, episode {}", pick.by, pick.title, pick.episode));
            }
            Event::Chat(said) => self.line(LineKind::Chat, said),
            Event::React(said) => self.line(LineKind::React, said),
            Event::Reacts(Reacted { id, reacts }) => {
                if let Some(line) = self.chat(id) {
                    line.reacts = reacts;
                }
            }
            Event::Link(Moved { link }) if !link.is_empty() => {
                self.invite = Some(link);
                self.event("The room has a new link. Send it to your friends again.".into());
            }
            Event::Knock(knock) => {
                if self.asked.insert(knock.member.clone()) {
                    self.event(format!("{} wants to join", knock.name));
                }
                self.knock(knock);
            }
            Event::Unknock(knock) => {
                self.answered(&knock.member);
            }
            Event::Link(_) | Event::Tick | Event::Admitted | Event::Unknown => {}
        }
    }

    fn enter(&mut self, room: Room) {
        self.waiting_for = room.members.iter().filter(|m| m.holds_up()).map(|m| m.name.clone()).collect();
        self.status = Status::In;
        let asking = room.ask;
        self.room = Some(room);
        if !asking || !self.hosting() {
            self.knocks.clear();
        }
    }

    pub fn knock(&mut self, knock: Knock) {
        if self.knocks.iter().all(|k| k.member != knock.member) {
            self.knocks.push(knock);
        }
    }

    pub fn answered(&mut self, member: &str) -> Option<Knock> {
        let at = self.knocks.iter().position(|k| k.member == member)?;
        Some(self.knocks.remove(at))
    }

    fn chat(&mut self, message: i64) -> Option<&mut Line> {
        self.lines.iter_mut().find(|l| l.message == Some(message))
    }

    pub fn said(&self, message: i64) -> Option<&Line> {
        self.lines.iter().find(|l| l.message == Some(message))
    }

    pub fn quotes_me(&self, quote: &Quote) -> bool {
        !self.me.is_empty() && quote.member == self.me
    }

    pub fn quoted<'a>(&self, quote: &'a Quote) -> &'a str {
        if self.quotes_me(quote) { "You" } else { &quote.from }
    }

    pub fn reacted(&self, message: i64, emoji: &str) -> bool {
        let given = self.said(message).and_then(|l| l.reacts.iter().find(|r| r.emoji == emoji));
        given.is_some_and(|r| r.by.iter().any(|b| b.member == self.me))
    }

    pub fn set_react(&mut self, message: i64, emoji: &str, on: bool) {
        if self.reacted(message, emoji) == on {
            return;
        }
        let name = self.me().map(|m| m.name.clone()).unwrap_or_default();
        let me = Reactor { member: self.me.clone(), name };
        if let Some(line) = self.chat(message) {
            flip(&mut line.reacts, emoji, me);
        }
    }

    pub fn mine(&self, line: &Line) -> bool {
        match line.member.as_str() {
            "" => self.me().is_some_and(|me| me.name == line.from),
            member => member == self.me,
        }
    }

    pub fn unread(&self, seen: u64) -> usize {
        let new = |l: &&Line| l.id > seen && l.kind == LineKind::Chat && !self.mine(l);
        self.knocks.len() + self.lines.iter().filter(new).count()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn heard(board: &mut Board, text: &str) {
        board.apply(News::Event(serde_json::from_str(text).unwrap(), None));
    }

    fn board() -> Board {
        let mut board = Board::new(&Seat { member: "a".into(), ..Seat::default() });
        heard(
            &mut board,
            r#"{"type":"room","code":"ab12cd","title":"Show","ask":true,"wait":true,"anyone":false,"picks":[],
                "state":{"playing":false,"position":4,"at":1,"animeId":1,"episode":2,"waiting":false},"said":3,"now":9,
                "members":[{"id":"a","name":"Ann","host":true,"ready":true,"connected":true},
                           {"id":"b","name":"Bo","ready":false,"connected":true}]}"#,
        );
        board
    }

    #[test]
    fn a_room_seats_everyone() {
        let board = board();
        assert_eq!(board.status, Status::In);
        assert!(board.hosting());
        assert_eq!(board.waiting_for, ["Bo"]);
        assert_eq!(board.position(0), 4.);
    }

    #[test]
    fn changes_are_told_in_words() {
        let mut board = board();
        let state = r#""state":{"playing":true,"position":4,"at":1,"animeId":1,"episode":5,"audio":"dub"}"#;
        for reason in ["play", "ready", "episode", "audio", "show"] {
            let title = if reason == "show" { "New" } else { "" };
            let text = format!(r#"{{"type":"state",{state},"by":"Bo","reason":"{reason}","title":"{title}"}}"#);
            heard(&mut board, &text);
        }
        let texts: Vec<_> = board.lines.iter().map(|l| l.text.as_str()).collect();
        let told = [
            "Bo played",
            "Bo switched to episode 5",
            "Bo switched everyone to the English dub",
            "Bo switched to New, episode 5",
        ];
        assert_eq!(texts, told);
    }

    #[test]
    fn reactions_flip_and_follow_the_server() {
        let mut board = board();
        heard(&mut board, r#"{"type":"chat","from":"Bo","member":"b","text":"hi","id":4}"#);
        assert_eq!(board.unread(0), 1);
        board.set_react(4, "x", true);
        assert!(board.reacted(4, "x"));
        board.set_react(4, "x", false);
        assert!(board.lines[0].reacts.is_empty());
        heard(&mut board, r#"{"type":"reacts","id":4,"reacts":[{"emoji":"y","by":[{"member":"a","name":"Ann"}]}]}"#);
        assert!(board.reacted(4, "y"));
        heard(&mut board, r#"{"type":"react","from":"Bo","member":"b","text":"z","id":5}"#);
        board.set_react(5, "x", true);
        assert!(board.reacted(5, "x") && board.said(5).is_some_and(|line| line.kind == LineKind::React));
        assert_eq!(board.unread(0), 1);
    }

    #[test]
    fn a_reply_keeps_the_message_it_answers() {
        let mut board = board();
        heard(&mut board, r#"{"type":"chat","from":"Ann","member":"a","text":"hi","id":4}"#);
        heard(
            &mut board,
            r#"{"type":"chat","from":"Bo","member":"b","text":"hey","id":5,
                "reply":{"id":4,"from":"Ann","member":"a","text":"hi"}}"#,
        );
        let quote = board.lines[1].reply.clone().unwrap();
        assert_eq!((quote.id, quote.text.as_str()), (4, "hi"));
        assert!(board.quotes_me(&quote) && board.said(4).is_some() && board.said(9).is_none());
        assert_eq!(board.quoted(&quote), "You");
        assert_eq!(board.quoted(&Quote { member: "b".into(), from: "Bo".into(), ..quote }), "Bo");
        assert_eq!(board.lines[0].reply, None);
    }

    #[test]
    fn knocks_are_told_once_and_go_with_the_setting() {
        let mut board = board();
        let knock = r#"{"type":"knock","member":"c","name":"Cy"}"#;
        heard(&mut board, knock);
        heard(&mut board, knock);
        assert_eq!((board.knocks.len(), board.lines.len()), (1, 1));
        let mut open = board.room.clone().unwrap();
        open.ask = false;
        board.apply(News::Event(Event::Room(Box::new(open)), None));
        assert!(board.knocks.is_empty());
    }

    #[test]
    fn unknown_events_change_nothing() {
        let mut board = board();
        heard(&mut board, r#"{"type":"confetti","now":1}"#);
        assert!(board.lines.is_empty());
    }

    #[test]
    fn the_clock_trusts_the_quickest_answer_and_forgets_a_jump() {
        let mut board = board();
        for (offset, skew, ran) in [(500, 0, 0), (540, 3, 2000), (510, 5, 4100)] {
            board.tune(Sample { offset, skew, ran });
        }
        assert_eq!(board.offset(), 540);
        for (offset, ran) in [(-60_000, 5000), (-59_990, 7000)] {
            board.tune(Sample { offset, skew: 60_000, ran });
        }
        assert_eq!(board.offset(), 540);
        board.tune(Sample { offset: -60_020, skew: 60_000, ran: 9100 });
        assert_eq!(board.offset(), -59_990);
    }

    #[test]
    fn small_gaps_are_walked_and_large_ones_jumped() {
        assert_eq!(pull(10., 14.), Pull::Jump(14.));
        assert_eq!(pull(11., 10.), Pull::Rate(0.97));
        assert_eq!(pull(9., 10.), Pull::Rate(1.03));
        assert_eq!(pull(10.3, 10.), Pull::Keep);
        assert_eq!(pull(10.1, 10.), Pull::Rate(1.));
    }
}
