use std::sync::{Mutex, PoisonError};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::episodes::Audio;
use super::shows::Done;
use super::{Client, Fault, Place, Raw, Reply, Route, Trouble, escaped};

const FIND_TRIES: usize = 3;
const FIND_GAP: std::time::Duration = std::time::Duration::from_secs(2);
const ACT_WAIT: u64 = 10;
const OPEN_WAIT: u64 = 120;
const NOT_REACHED: &str = "That didn't reach the room.";
const NOT_FOUND: &str = "Couldn't reach this room. Ask the host to send the link again.";

shapes! {
    RoomState {
        playing: bool,
        position: f64,
        at: i64,
        anime_id: i64,
        episode: i64,
        info_hash: String,
        audio: Option<Audio>,
        waiting: bool,
    }

    Member {
        id: String,
        name: String,
        host: bool,
        ready: bool,
        connected: bool,
        browsing: bool,
        avatar: String,
    }

    Suggestion { id: i64, member: String, by: String, anime_id: i64, episode: i64, title: String }

    Room {
        code: String,
        title: String,
        ask: bool,
        wait: bool,
        anyone: bool,
        picks: Vec<Suggestion>,
        state: RoomState,
        members: Vec<Member>,
        said: i64,
    }

    Opened { code: String, link: String, member: String, token: String, home_only: bool }

    Joined { member: String, token: String, admitted: bool }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Presence {
    Ready,
    Loading,
    Browsing,
    Away,
}

impl Member {
    pub fn presence(&self) -> Presence {
        match self {
            _ if !self.connected => Presence::Away,
            _ if self.browsing => Presence::Browsing,
            _ if self.ready => Presence::Ready,
            _ => Presence::Loading,
        }
    }

    pub fn holds_up(&self) -> bool {
        self.presence() == Presence::Loading
    }
}

impl RoomState {
    pub fn position(&self, room_now: i64) -> f64 {
        if self.playing { self.position + (room_now - self.at) as f64 / 1000. } else { self.position }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Seat {
    pub member: String,
    pub token: String,
    #[serde(default)]
    pub invite: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct RoomLink {
    pub base: String,
    pub code: String,
    pub key: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NewRoom {
    pub anime_id: i64,
    pub episode: i64,
    pub info_hash: String,
    pub title: String,
    pub position: f64,
    pub playing: bool,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub audio: Option<Audio>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub avatar: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Switch {
    pub anime_id: i64,
    pub episode: i64,
    pub info_hash: String,
    pub title: String,
    pub audio: Option<Audio>,
    pub position: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Act {
    Play,
    Start,
    Pause(f64),
    Seek(f64),
    Ready(bool),
    Browsing(bool),
    Episode(Switch),
    Release(Switch),
    Audio(Audio),
    Suggest { anime_id: i64, episode: i64, title: String },
    Unsuggest(i64),
    Chat { text: String, key: String, reply: Option<i64> },
    React(String),
    Reaction { message: i64, emoji: String },
    Ask(bool),
    Wait(bool),
    Anyone(bool),
    Admit { member: String, allow: bool },
    Leave,
}

impl Act {
    fn body(&self) -> Value {
        match self {
            Self::Play => json!({ "type": "play" }),
            Self::Start => json!({ "type": "start" }),
            Self::Pause(position) => json!({ "type": "pause", "position": position }),
            Self::Seek(position) => json!({ "type": "seek", "position": position }),
            Self::Ready(on) => json!({ "type": "ready", "ready": on }),
            Self::Browsing(on) => json!({ "type": "browsing", "browsing": on }),
            Self::Episode(to) => json!({
                "type": "episode", "animeId": to.anime_id, "episode": to.episode, "infoHash": to.info_hash,
                "title": to.title, "position": to.position, "audio": to.audio.unwrap_or_default(),
            }),
            Self::Release(to) => json!({
                "type": "release", "animeId": to.anime_id, "episode": to.episode, "infoHash": to.info_hash,
            }),
            Self::Audio(audio) => json!({ "type": "audio", "audio": audio }),
            Self::Suggest { anime_id, episode, title } => {
                json!({ "type": "suggest", "animeId": anime_id, "episode": episode, "title": title })
            }
            Self::Unsuggest(pick) => json!({ "type": "unsuggest", "pick": pick }),
            Self::Chat { text, key, reply } => {
                let mut body = json!({ "type": "chat", "text": text, "key": key });
                if let Some(reply) = reply {
                    body["reply"] = (*reply).into();
                }
                body
            }
            Self::React(emoji) => json!({ "type": "react", "text": emoji }),
            Self::Reaction { message, emoji } => json!({ "type": "reaction", "message": message, "text": emoji }),
            Self::Ask(on) => json!({ "type": "settings", "ask": on }),
            Self::Wait(on) => json!({ "type": "settings", "wait": on }),
            Self::Anyone(on) => json!({ "type": "settings", "anyone": on }),
            Self::Admit { member, allow } => json!({ "type": "admit", "admit": member, "allow": allow }),
            Self::Leave => json!({ "type": "leave" }),
        }
    }
}

fn not_reached(words: &'static str) -> impl Fn(Fault) -> Fault {
    move |fault| {
        if fault.nobody_there() || fault.trouble == Trouble::Cut {
            Fault { words: words.into(), ..fault }
        } else {
            fault
        }
    }
}

impl RoomLink {
    pub fn same_room(&self, other: &Self) -> bool {
        (&self.code, &self.key) == (&other.code, &other.key)
    }

    pub fn read(text: &str) -> Option<Self> {
        text.match_indices("/together/").find_map(|(at, mark)| {
            let start = ["https://", "http://"].iter().filter_map(|s| text[..at].rfind(s)).max()?;
            let base = &text[start..at];
            let host = base.split_once("://")?.1;
            if host.is_empty() || host.contains(|c: char| c == '/' || c.is_whitespace()) {
                return None;
            }
            let (code, rest) = text[at + mark.len()..].split_at_checked(6)?;
            let clean = code.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit());
            let rest = rest.strip_prefix("?k=")?;
            let end = rest.find(|c: char| !c.is_ascii_alphanumeric() && c != '_' && c != '-').unwrap_or(rest.len());
            let read = Self { base: base.into(), code: code.into(), key: rest[..end].into() };
            (clean && end > 0).then_some(read)
        })
    }

    pub fn text(&self) -> String {
        format!("{}/together/{}?k={}", self.base, self.code, self.key)
    }

    fn route(&self, path: &str) -> Route {
        Route::to(format!("/api/together/{}{path}", self.code)).with("k", &self.key)
    }

    fn client(&self) -> Client {
        static LAST: Mutex<Option<Client>> = Mutex::new(None);
        let mut last = LAST.lock().unwrap_or_else(PoisonError::into_inner);
        let client = last.take().filter(|client| client.base() == self.base);
        last.insert(client.unwrap_or_else(|| Client::new(Place::at(&self.base)).within(ACT_WAIT).once())).clone()
    }

    pub(crate) fn socket(&self, seat: &Seat, said: Option<i64>) -> String {
        let route = self.route("/socket").with("m", &seat.member).with("t", &seat.token).maybe("said", said);
        format!("{}{}", self.base, route.as_ref())
    }

    pub fn room(&self) -> Reply<Room> {
        self.client().get(self.route(""))
    }

    pub fn find(&self) -> Reply<Room> {
        let mut turn = 1;
        loop {
            match self.room() {
                Err(fault) if fault.nobody_there() && turn < FIND_TRIES => {
                    std::thread::sleep(FIND_GAP);
                    turn += 1;
                }
                found => return found.map_err(not_reached(NOT_FOUND)),
            }
        }
    }

    pub fn join(&self, name: &str, avatar: &str) -> Reply<(Seat, bool)> {
        let mut body = json!({ "name": name });
        if !avatar.is_empty() {
            body["avatar"] = avatar.into();
        }
        let joined: Joined =
            self.client().within(30).post(self.route("/join"), body).map_err(not_reached(NOT_FOUND))?;
        Ok((Seat { member: joined.member, token: joined.token, invite: String::new() }, joined.admitted))
    }

    pub fn act(&self, seat: &Seat, act: &Act) -> Reply<()> {
        let mut body = act.body();
        body["member"] = seat.member.as_str().into();
        body["token"] = seat.token.as_str().into();
        self.client().post::<Done>(self.route("/act"), body).map(|_| ()).map_err(not_reached(NOT_REACHED))
    }

    pub fn avatar_link(&self, member: &Member) -> Option<String> {
        let route = self.route(&format!("/avatar/{}", escaped(&member.id))).with("v", &member.avatar);
        (!member.avatar.is_empty()).then(|| format!("{}{}", self.base, route.as_ref()))
    }

    pub fn avatar(&self, member: &Member) -> Reply<Option<Raw>> {
        self.avatar_link(member).map(|link| self.client().raw(&link)).transpose()
    }
}

impl Opened {
    pub fn seat(&self) -> Seat {
        Seat { member: self.member.clone(), token: self.token.clone(), invite: self.link.clone() }
    }
}

impl Client {
    pub fn open_room(&self, room: &NewRoom) -> Reply<Opened> {
        self.within(OPEN_WAIT).post("/api/together", json!(room))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_are_found_inside_a_message() {
        let link = RoomLink::read("come! https://a-b.example.com/together/ab12cd?k=x_Y-9, see you").unwrap();
        assert_eq!(link.base, "https://a-b.example.com");
        assert_eq!((link.code.as_str(), link.key.as_str()), ("ab12cd", "x_Y-9"));
        assert_eq!(link.text(), "https://a-b.example.com/together/ab12cd?k=x_Y-9");
    }

    #[test]
    fn a_room_keeps_its_name_at_a_new_address() {
        let link = |text| RoomLink::read(text).unwrap();
        let first = link("https://a.example/together/ab12cd?k=x");
        assert!(first.same_room(&link("https://b.example/together/ab12cd?k=x")));
        assert!(!first.same_room(&link("https://a.example/together/ab12cd?k=y")));
    }

    #[test]
    fn other_links_are_not_rooms() {
        for text in [
            "",
            "https://a.example/together/ab12c?k=x",
            "https://a.example/together/AB12CD?k=x",
            "https://a.example/together/ab12cd?k=",
            "https://a.example/x/together/ab12cd?k=x",
            "/together/ab12cd?k=x",
            "https://a.example/together/äöü?k=x",
        ] {
            assert_eq!(RoomLink::read(text), None, "{text}");
        }
    }

    #[test]
    fn a_message_names_what_it_answers_only_when_it_does() {
        let chat = |reply| Act::Chat { text: "hi".into(), key: "k".into(), reply }.body();
        assert_eq!(chat(Some(4)), json!({ "type": "chat", "text": "hi", "key": "k", "reply": 4 }));
        assert_eq!(chat(None), json!({ "type": "chat", "text": "hi", "key": "k" }));
    }

    #[test]
    fn playing_rooms_move_on() {
        let state = RoomState { playing: true, position: 10., at: 1000, ..RoomState::default() };
        assert_eq!(state.position(3500), 12.5);
        assert_eq!(RoomState { playing: false, ..state }.position(3500), 10.);
    }
}
