use futures::StreamExt as _;
use futures::channel::{mpsc, oneshot};
use gpui::{App, AppContext as _, Context, Entity, Global, SharedString, Task};
use serde::{Deserialize, Serialize};

use super::chat::{NEW_LINK, copy};
use super::{kept, start};
use crate::nav;
use crate::rules::room::{AUDIO_KEPT, ENDED, NOT_REACHED, REACTIONS, UNSEATED, browsing, give_back, seat_still_good};
use crate::server::Fault;
use crate::server::episodes::Audio;
use crate::server::library::Pick;
use crate::server::now_millis;
use crate::server::room_board::{Board, Line, LineKind, News, Status};
use crate::server::room_feed::{Acts, Feed};
use crate::server::rooms::{Act, Member, Room, RoomLink, Seat, Suggestion, Switch};
use crate::state::undo;

const SEAT: &str = "yoru.together.seat";
pub const OVERLAY: &str = "yoru.together.overlay";
pub const CHAT: &str = "yoru.together.chat";
pub const NAME: &str = "yoru.together.name";

#[derive(Serialize, Deserialize)]
struct Saved {
    link: String,
    seat: Seat,
    at: i64,
}

struct Here {
    link: RoomLink,
    seat: Seat,
    board: Board,
    acts: Acts,
    _feed: Feed,
    _ear: Task<()>,
}

#[derive(Default)]
pub struct Session {
    here: Option<Here>,
    pub draft: String,
    seen: u64,
    seeing: bool,
    let_go: Option<RoomLink>,
    arrivals: u64,
    with_room: bool,
    in_sight: bool,
    asks_chat: bool,
    telling: Option<Task<()>>,
}

struct Known(Entity<Session>);

impl Global for Known {}

pub fn session(cx: &mut App) -> Entity<Session> {
    if let Some(known) = cx.try_global::<Known>() {
        return known.0.clone();
    }
    let session = cx.new(|_| Session::default());
    cx.set_global(Known(session.clone()));
    session
}

pub fn saved_seat(link: &RoomLink, cx: &App) -> Option<Seat> {
    let saved: Saved = serde_json::from_str(&kept::word(SEAT, cx)).ok()?;
    let same = RoomLink::read(&saved.link).as_ref() == Some(link);
    (same && seat_still_good(saved.at, now_millis())).then_some(saved.seat)
}

impl Session {
    pub fn sit(&mut self, link: RoomLink, seat: Seat, cx: &mut Context<Self>) {
        let saved = Saved { link: link.text(), seat: seat.clone(), at: now_millis() };
        kept::keep(SEAT, &serde_json::to_string(&saved).unwrap_or_default(), cx);
        let (tell, mut told) = mpsc::unbounded::<News>();
        let feed = Feed::start(link.clone(), seat.clone(), move |news| {
            let _ = tell.unbounded_send(news);
        });
        let ear = cx.spawn(async move |session, cx| {
            while let Some(news) = told.next().await {
                if session.update(cx, |session, cx| session.hear(news, cx)).is_err() {
                    return;
                }
            }
        });
        let acts = Acts::start(link.clone(), seat.clone());
        let board = Board::new(&seat);
        (self.seen, self.let_go) = (0, None);
        self.here = Some(Here { link, seat, board, acts, _feed: feed, _ear: ear });
        self.arrive(cx);
    }

    pub fn arrive(&mut self, cx: &mut Context<Self>) {
        self.arrivals += 1;
        cx.notify();
    }

    pub fn set_with_room(&mut self, with_room: bool, cx: &mut Context<Self>) {
        if self.with_room != with_room {
            self.with_room = with_room;
            self.tell_browsing(cx);
        }
    }

    fn tell_browsing(&mut self, cx: &mut Context<Self>) {
        let live = self.board().is_some_and(|board| board.status == Status::In);
        let says = self.board().and_then(Board::me).is_some_and(|me| me.browsing);
        let told = browsing(live, self.with_room, says);
        self.telling = match (told, self.telling.take()) {
            (None, _) => None,
            (Some(_), Some(waiting)) => Some(waiting),
            (Some((_, wait)), None) => Some(cx.spawn(async move |session, cx| {
                cx.background_executor().timer(wait).await;
                session
                    .update(cx, |session, _| {
                        session.telling = None;
                        session.quietly(Act::Browsing(!session.with_room));
                    })
                    .ok();
            })),
        };
    }

    pub fn set_in_sight(&mut self, in_sight: bool) {
        self.in_sight = in_sight;
    }

    pub fn ask_chat(&mut self, cx: &mut Context<Self>) {
        self.asks_chat = true;
        cx.notify();
    }

    pub fn take_chat(&mut self) -> bool {
        std::mem::take(&mut self.asks_chat)
    }

    pub fn arrivals(&self) -> u64 {
        self.arrivals
    }

    fn hear(&mut self, news: News, cx: &mut Context<Self>) {
        let Some(here) = &mut self.here else { return };
        let tick = matches!(&news, News::Event(crate::server::room_board::Event::Tick, _));
        let before = here.board.status;
        let moved = matches!(&news, News::Event(crate::server::room_board::Event::Link(_), _));
        here.board.apply(news);
        if let Some(link) = here.board.invite.clone().filter(|link| moved && *link != here.seat.invite) {
            here.seat.invite = link.clone();
            let saved = Saved { link: here.link.text(), seat: here.seat.clone(), at: now_millis() };
            kept::keep(SEAT, &serde_json::to_string(&saved).unwrap_or_default(), cx);
            undo::suggest(NEW_LINK, "Copy", move |cx| copy(link, cx), cx);
        }
        if self.seeing {
            self.seen = here.board.lines.back().map_or(self.seen, |line| line.id);
        }
        match here.board.status {
            Status::Ended if before != Status::Ended => {
                undo::say(ENDED, cx);
                return self.drop_room(cx);
            }
            Status::Unseated if before != Status::Unseated => {
                if !self.in_sight {
                    let link = here.link.clone();
                    let join = move |cx: &mut App| nav::in_front(|window, cx| start::join(link, window, cx), cx);
                    undo::suggest(UNSEATED, "Join again", join, cx);
                    return self.drop_room(cx);
                }
                undo::say(UNSEATED, cx);
                kept::keep(SEAT, "", cx);
            }
            _ => {}
        }
        if !tick {
            self.tell_browsing(cx);
            cx.notify();
        }
    }

    pub fn leave(&mut self, cx: &mut Context<Self>) {
        self.act(Act::Leave, cx);
        self.drop_room(cx);
    }

    pub fn drop_room(&mut self, cx: &mut Context<Self>) {
        self.let_go = self.here.take().map(|here| here.link);
        self.draft.clear();
        kept::keep(SEAT, "", cx);
        cx.notify();
    }

    pub fn board(&self) -> Option<&Board> {
        self.here.as_ref().map(|here| &here.board)
    }

    pub fn room(&self) -> Option<&Room> {
        self.board()?.room.as_ref()
    }

    pub fn link(&self) -> Option<&RoomLink> {
        self.here.as_ref().map(|here| &here.link)
    }

    pub fn seated(&self) -> bool {
        self.here.is_some()
    }

    pub fn inside(&self) -> bool {
        self.board()
            .is_some_and(|board| board.room.is_some() && matches!(board.status, Status::In | Status::Connecting))
    }

    pub fn invite(&self) -> Option<String> {
        let own = self.board().and_then(|board| board.invite.clone());
        own.or_else(|| self.link().filter(|_| self.hosting()).map(RoomLink::text))
    }

    pub fn hosting(&self) -> bool {
        self.board().is_some_and(Board::hosting)
    }

    pub fn can_pick(&self) -> bool {
        self.hosting() || self.room().is_some_and(|room| room.anyone)
    }

    pub fn me(&self) -> &str {
        self.here.as_ref().map_or("", |here| here.seat.member.as_str())
    }

    pub fn picture(&self, member: &Member) -> Option<SharedString> {
        Some(self.link()?.avatar_link(member)?.into())
    }

    pub fn picture_of(&self, line: &Line) -> Option<SharedString> {
        let member = self.room()?.members.iter().find(|member| member.id == line.member)?;
        self.picture(member)
    }

    pub fn position(&self) -> f64 {
        self.board().map_or(0., |board| board.position(now_millis()))
    }

    pub fn unread(&self) -> usize {
        self.board().filter(|_| !self.seeing).map_or(0, |board| board.unread(self.seen))
    }

    pub fn seeing(&self) -> bool {
        self.seeing
    }

    pub fn set_seeing(&mut self, seeing: bool, cx: &mut Context<Self>) {
        if self.seeing == seeing {
            return;
        }
        self.seeing = seeing;
        if let Some(line) = self.board().and_then(|board| board.lines.back()) {
            self.seen = line.id;
        }
        cx.notify();
    }

    fn answered(
        &self,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, bool, &mut Context<Self>) + 'static,
    ) -> Answered {
        let (tell, told) = oneshot::channel();
        cx.spawn(async move |session, cx| {
            let reply: Option<String> = told.await.ok().flatten();
            session
                .update(cx, |session, cx| {
                    then(session, reply.is_none(), cx);
                    if let Some(words) = reply {
                        undo::warn(words, None, cx);
                    }
                })
                .ok();
        })
        .detach();
        Box::new(move |words| drop(tell.send(words)))
    }

    pub fn act(&mut self, act: Act, cx: &mut Context<Self>) {
        self.act_then(act, |_, _, _| {}, cx);
    }

    pub fn act_then(
        &mut self,
        act: Act,
        then: impl FnOnce(&mut Self, bool, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) {
        let answered = self.answered(cx, then);
        let Some(here) = &self.here else { return };
        let audio = matches!(act, Act::Audio(_));
        let words = move |fault: Fault| if audio { AUDIO_KEPT.into() } else { fault.words };
        here.acts.act(act, move |reply| answered(reply.err().map(words)));
    }

    pub fn tried(&mut self, act: Act, then: impl FnOnce(bool, &mut App) + 'static, cx: &mut Context<Self>) {
        let Some(here) = &self.here else { return };
        let (tell, told) = oneshot::channel();
        here.acts.act(act, move |reply| {
            let _ = tell.send(reply.is_ok());
        });
        cx.spawn(async move |_, cx| {
            let arrived = told.await.unwrap_or(false);
            cx.update(|cx| then(arrived, cx));
        })
        .detach();
    }

    pub fn quietly(&mut self, act: Act) {
        if let Some(here) = &self.here {
            here.acts.act(act, |_| {});
        }
    }

    pub fn say(&mut self, text: &str, cx: &mut Context<Self>) {
        let text = text.trim().to_string();
        if text.is_empty() {
            return;
        }
        self.draft.clear();
        let back = text.clone();
        let answered = self.answered(cx, move |session, arrived, cx| {
            if !arrived {
                session.draft = give_back(&back, &session.draft);
                cx.notify();
            }
        });
        if let Some(here) = &self.here {
            here.acts.chat(&text, move |reply| {
                answered(reply.err().map(|fault| if fault.away() { NOT_REACHED.into() } else { fault.words }));
            });
        }
        cx.notify();
    }

    pub fn react(&mut self, emoji: &str, cx: &mut Context<Self>) {
        self.act(Act::React(emoji.into()), cx);
    }

    pub fn react_to(&mut self, message: i64, emoji: &str, cx: &mut Context<Self>) {
        let Some(here) = &mut self.here else { return };
        let on = !here.board.reacted(message, emoji);
        here.board.set_react(message, emoji, on);
        let emoji = emoji.to_string();
        let undo = emoji.clone();
        self.act_then(
            Act::Reaction { message, emoji },
            move |session, arrived, cx| {
                if let Some(here) = session.here.as_mut().filter(|_| !arrived) {
                    here.board.set_react(message, &undo, !on);
                    cx.notify();
                }
            },
            cx,
        );
        cx.notify();
    }

    pub fn answer_knock(&mut self, member: &str, allow: bool, cx: &mut Context<Self>) {
        let Some(knock) = self.here.as_mut().and_then(|here| here.board.answered(member)) else { return };
        let act = Act::Admit { member: member.into(), allow };
        self.act_then(
            act,
            move |session, arrived, cx| {
                if let Some(here) = session.here.as_mut().filter(|_| !arrived) {
                    here.board.knock(knock);
                    cx.notify();
                }
            },
            cx,
        );
        cx.notify();
    }

    pub fn play_for_everyone(&mut self, pick: &Suggestion, cx: &mut Context<Self>) {
        let audio = self.room().and_then(|room| room.state.audio).or(Some(Audio::Sub));
        self.act(
            Act::Episode(Switch {
                anime_id: pick.anime_id,
                episode: pick.episode,
                title: pick.title.clone(),
                audio,
                ..Switch::default()
            }),
            cx,
        );
    }

    pub fn at(&self) -> Option<Pick> {
        self.room().map(|room| Pick { anime_id: room.state.anime_id, episode: room.state.episode })
    }

    pub fn let_go(&self) -> Option<&RoomLink> {
        self.let_go.as_ref()
    }

    #[cfg(test)]
    pub fn pretend(&mut self, news: Vec<News>, cx: &mut Context<Self>) {
        let link = RoomLink { base: "http://127.0.0.1:9".into(), code: "ab12cd".into(), key: "k".into() };
        self.sit(link, Seat { member: "me".into(), token: "t".into(), invite: String::new() }, cx);
        for one in news {
            self.hear(one, cx);
        }
    }
}

type Answered = Box<dyn FnOnce(Option<String>) + Send>;

pub fn reactable(line: &Line) -> Option<i64> {
    line.message.filter(|_| line.kind == LineKind::Chat)
}

pub fn initial(name: &str) -> String {
    name.trim().chars().next().map(|first| first.to_uppercase().collect()).unwrap_or_else(|| "?".into())
}

pub fn faces_of(members: &[Member]) -> String {
    let names: Vec<&str> = members.iter().filter(|one| one.connected).map(|one| one.name.as_str()).collect();
    match names.as_slice() {
        [] => "Nobody is in the room right now".into(),
        [one] => format!("{one} is in the room"),
        [first @ .., last] if names.len() <= 4 => format!("{} and {last} are in the room", first.join(", ")),
        [first, second, rest @ ..] => format!("{first}, {second} and {} more are in the room", rest.len()),
    }
}

pub fn reaction_name(emoji: &str) -> &'static str {
    const NAMES: [&str; 8] =
        ["Thumbs up", "Thumbs down", "Laughing", "Surprised", "Crying", "Fire", "Heart", "Clapping"];
    REACTIONS.iter().position(|one| *one == emoji).map_or("Emoji", |at| NAMES[at])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn faces_without_a_picture_show_a_letter() {
        assert_eq!(initial(" mia"), "M");
        assert_eq!(initial("élise"), "É");
        assert_eq!(initial(""), "?");
    }

    #[test]
    fn a_seat_is_kept_as_words() {
        let seat = Seat { member: "m".into(), token: "t".into(), invite: "i".into() };
        let text = serde_json::to_string(&Saved { link: "l".into(), seat: seat.clone(), at: 5 }).unwrap();
        let back: Saved = serde_json::from_str(&text).unwrap();
        assert_eq!((back.link.as_str(), back.seat, back.at), ("l", seat, 5));
    }
}
