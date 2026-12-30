use std::rc::Rc;
use std::time::Duration;

use gpui::prelude::*;
use gpui::{
    AnyElement, App, ClipboardItem, Context, Div, Entity, EventEmitter, FocusHandle, Focusable, FollowMode,
    ListAlignment, ListState, MouseButton, MouseDownEvent, Role, SharedString, Task, Toggled, Window, div, list, px,
};
use gpui_kit::TestSupportExt as _;

use super::bits::{note, switch};
use super::compose::{Composer, Told};
use super::desk::{Desk, Do};
use super::faces::{Took, avatar, dot, grid, quick};
use super::kept;
use super::room::{self, OVERLAY, Session, reactable};
use crate::look::{self, Look, Words as _, u};
use crate::nav;
use crate::parts::button::{button, icon_button};
use crate::parts::layers::{self, At, Question};
use crate::parts::menu::Item;
use crate::parts::{TARGET, icon, ring_inside};
use crate::rules::room::{
    NO_MESSAGES, NOT_FOUND, OWN_FILE, QUICK_REACTIONS, RECONNECTING, UNSEATED, badge, groups, knock_words, leave_words,
    more_picks_words, only_emoji, presence_words, same_sender, suggested_by, summary, take_back_words, waiting_words,
};
use crate::server::room_board::{Line, LineKind, Status};
use crate::server::rooms::{Act, Member, Presence, Suggestion};
use crate::state::places::{Browse, Place, Watch};
use crate::state::undo;

const WAITING: &str = "Waiting for the host to let you in…";
const REFUSED: &str = "The host didn't let you in this time.";
const CONNECTING: &str = "Connecting to the room…";
const ENDED: &str = "The room has ended, or its Yoru can't be reached.";
const ANYONE: &str = "Anyone with this link can join from their own Yoru.";
pub const NEW_LINK: &str = "The room has a new link";
const COPIED_FOR: Duration = Duration::from_secs(2);
const FACE: f32 = 40.;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Pop {
    People,
    Invite,
}

pub struct Chat {
    desk: Entity<Desk>,
    session: Entity<Session>,
    composer: Entity<Composer>,
    focus: FocusHandle,
    feed: ListState,
    shown: Vec<u64>,
    left_at: Option<u64>,
    pop: Option<Pop>,
    picking: Option<u64>,
    picker: FocusHandle,
    all_picks: bool,
    asking: bool,
    copied: bool,
    invite: Option<String>,
    new_link: bool,
    copying: Task<()>,
}

pub struct Hide;

impl EventEmitter<Hide> for Chat {}

impl Focusable for Chat {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

pub fn copy(words: impl Into<String>, cx: &mut App) {
    if !crate::hidden() {
        cx.write_to_clipboard(ClipboardItem::new_string(words.into()));
    }
}

pub fn leave_item(session: &Entity<Session>, cx: &App) -> Item {
    let (kept, now) = (session.clone(), session.read(cx));
    let words = now.room().map(|room| leave_words(&room.members)).unwrap_or_default();
    let leave = Rc::new(move |cx: &mut App| kept.update(cx, |session, cx| session.leave(cx)));
    let item = match now.hosting() {
        false => Item::run("Leave room", move |_, cx| leave(cx)),
        true => Item::run("Leave room…", move |window, cx| {
            let leave = leave.clone();
            let question = Question {
                title: "Leave the room?".into(),
                words: words.clone().into(),
                yes: "Leave".into(),
                no: "Stay".into(),
                red: true,
            };
            layers::ask(question, move |_, cx| leave(cx), window, cx);
        }),
    };
    item.icon("log-out").red()
}

impl Chat {
    pub fn new(desk: Entity<Desk>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let session = room::session(cx);
        let feed = ListState::new(0, ListAlignment::Bottom, px(400.));
        feed.set_follow_mode(FollowMode::Tail);
        let composer = cx.new(|cx| Composer::new("Message the room", window, cx));
        cx.subscribe(&composer, |chat, _, told: &Told, cx| {
            if matches!(told, Told::Sent) {
                chat.to_end(cx);
            }
        })
        .detach();
        cx.observe(&session, |chat, _, cx| chat.settle(cx)).detach();
        let mut chat = Self {
            desk,
            session,
            composer,
            focus: cx.focus_handle(),
            feed,
            shown: Vec::new(),
            left_at: None,
            pop: None,
            picking: None,
            picker: cx.focus_handle(),
            all_picks: false,
            asking: false,
            copied: false,
            invite: None,
            new_link: false,
            copying: Task::ready(()),
        };
        chat.settle(cx);
        chat
    }

    pub fn typing(&self, window: &Window, cx: &App) -> bool {
        self.composer.read(cx).typing(window, cx)
    }

    pub fn write(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.composer.update(cx, |composer, cx| composer.focus(window, cx));
    }

    fn to_end(&mut self, cx: &mut Context<Self>) {
        self.left_at = None;
        self.feed.set_follow_mode(FollowMode::Tail);
        self.feed.scroll_to_end();
        cx.notify();
    }

    fn settle(&mut self, cx: &mut Context<Self>) {
        let session = self.session.read(cx);
        let ids: Vec<u64> =
            session.board().map(|board| board.lines.iter().map(|line| line.id).collect()).unwrap_or_default();
        let invite = session.invite();
        if self.invite.is_some() && invite.is_some() && self.invite != invite {
            self.new_link = true;
        }
        self.invite = invite;
        let kept = self.shown.iter().position(|id| ids.first() == Some(id));
        match kept {
            Some(gone) if ids.starts_with(&self.shown[gone..]) => {
                let old = self.shown.len() - gone;
                if gone > 0 {
                    self.feed.splice(0..gone, 0);
                }
                if ids.len() > old {
                    self.feed.splice(old..old, ids.len() - old);
                }
                if ids.len() == old {
                    self.feed.remeasure();
                }
            }
            _ => self.feed.reset(ids.len()),
        }
        if self.left_at.is_none() && !self.feed.is_following_tail() {
            self.left_at = self.shown.last().copied();
        }
        if self.picking.is_some_and(|id| !ids.contains(&id)) {
            self.picking = None;
        }
        self.shown = ids;
        cx.notify();
    }

    fn below(&self, cx: &App) -> usize {
        let Some(left) = self.left_at.filter(|_| !self.feed.is_following_tail()) else { return 0 };
        let Some(board) = self.session.read(cx).board() else { return 0 };
        board.lines.iter().filter(|line| line.id > left && line.kind == LineKind::Chat && !board.mine(line)).count()
    }

    fn act(&self, act: Act, cx: &mut Context<Self>) {
        self.session.update(cx, |session, cx| session.act(act, cx));
    }

    fn acts(&self, act: Act, cx: &mut Context<Self>) -> impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static {
        cx.listener(move |chat, _, _, cx| chat.act(act.clone(), cx))
    }

    fn copy_link(&mut self, link: &str, cx: &mut Context<Self>) {
        copy(link, cx);
        (self.copied, self.new_link) = (true, false);
        self.copying = cx.spawn(async move |chat, cx| {
            cx.background_executor().timer(COPIED_FOR).await;
            chat.update(cx, |chat, cx| {
                chat.copied = false;
                cx.notify();
            })
            .ok();
        });
        cx.notify();
    }

    fn browse(&self, window: &mut Window, cx: &mut App) {
        nav::shape(crate::state::tabs::Shape::Small, window, cx);
        nav::open(Place::Browse(Browse::default()), window, cx);
    }

    fn options(&mut self, at: At, window: &mut Window, cx: &mut Context<Self>) {
        let session = self.session.read(cx);
        let (host, can_pick) = (session.hosting(), session.can_pick());
        let (browse, hide) = (cx.entity(), cx.entity());
        let settings = self.session.clone();
        let (what, about) = match can_pick {
            true => ("Change what we watch", "Play any episode and everyone follows."),
            false => ("Suggest something", "Open an episode to suggest it."),
        };
        let items = vec![
            Item::run(if host { "Room settings…" } else { "Settings…" }, move |window, cx| {
                let view = cx.new(|cx| RoomSettings::new(settings.clone(), cx));
                layers::dialog("Room settings", view, 480., window, cx);
            })
            .icon("settings"),
            Item::run(what, move |window, cx| browse.update(cx, |chat, cx| chat.browse(window, cx)))
                .icon("compass")
                .note(about),
            Item::run("Hide chat", move |_, cx| hide.update(cx, |_, cx| cx.emit(Hide))).icon("panel-right-close"),
            Item::line(),
            leave_item(&self.session, cx),
        ];
        layers::menu("Room options", items, at, window, cx);
    }

    fn notice(&self, words: &str, ask_again: bool, leave: &'static str, look: &Look, cx: &mut Context<Self>) -> Div {
        let out = cx.listener(|chat, _: &gpui::ClickEvent, _, cx| {
            chat.session.update(cx, |session, cx| session.leave(cx));
        });
        let again = cx.listener(|chat, _: &gpui::ClickEvent, window, cx| chat.knock_again(window, cx));
        let spoken = SharedString::from(words.to_string());
        div()
            .flex_1()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(u(16.))
            .p(u(24.))
            .child(
                div()
                    .id("room-state")
                    .role(Role::Status)
                    .aria_label(spoken.clone())
                    .body_words()
                    .text_center()
                    .text_color(look.body)
                    .child(spoken)
                    .test_support(),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .justify_center()
                    .gap(u(8.))
                    .when(ask_again, |row| {
                        let lost = words == UNSEATED;
                        let words = match (self.asking, lost) {
                            (true, true) => "Joining…",
                            (true, false) => "Asking…",
                            (false, true) => "Join again",
                            (false, false) => "Ask again",
                        };
                        row.child(button("ask-again", words).main().busy(self.asking).on_click(again))
                    })
                    .child(button("leave-room", leave).on_click(out)),
            )
    }

    fn knock_again(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        let Some(link) = self.session.read(cx).link().cloned() else { return };
        self.asking = true;
        cx.notify();
        super::start::join_again(link, cx.weak_entity(), cx);
    }

    pub fn asked_again(&mut self, cx: &mut Context<Self>) {
        self.asking = false;
        cx.notify();
    }

    fn header(&self, members: &[Member], look: &Look, cx: &mut Context<Self>) -> Div {
        let session = self.session.read(cx);
        let shown = if members.len() > 4 { 3 } else { 4 };
        let faces = members.iter().take(shown).enumerate().map(|(at, member)| {
            let face = avatar(&member.name, session.picture(member), 28., look);
            div().rounded_full().border_2().border_color(look.float).when(at > 0, |face| face.ml(u(-8.))).child(face)
        });
        let words = summary(members, session.hosting());
        let more = members.len().saturating_sub(shown);
        let (over, ring) = (look.control, ring_inside(look));
        let people = cx.listener(|chat, _: &gpui::ClickEvent, _, cx| chat.turn(Pop::People, cx));
        let invite = cx.listener(|chat, _: &gpui::ClickEvent, _, cx| chat.turn(Pop::Invite, cx));
        let options = cx.listener(|chat, event: &gpui::ClickEvent, window, cx| {
            let at = At::Point(event.position());
            chat.options(at, window, cx);
        });
        let has_link = self.invite.is_some();
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(u(4.))
            .p(u(8.))
            .border_b_1()
            .border_color(look.line)
            .child(
                div()
                    .id("people")
                    .role(Role::Button)
                    .aria_label(format!("People in the room, {words}"))
                    .aria_expanded(self.pop == Some(Pop::People))
                    .tab_index(0)
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .items_center()
                    .gap(u(8.))
                    .h(u(TARGET))
                    .px(u(6.))
                    .rounded(u(8.))
                    .cursor_pointer()
                    .hover(move |row| row.bg(over))
                    .focus_visible(move |row| row.shadow(ring))
                    .on_click(people)
                    .child(
                        div().flex().flex_none().items_center().children(faces).when(more > 0, |faces| {
                            faces.child(div().pl(u(4.)).small_words().child(format!("+{more}")))
                        }),
                    )
                    .child(div().min_w_0().truncate().small_words().text_color(look.body).child(words))
                    .test_support(),
            )
            .when(has_link, |row| {
                row.child(
                    icon_button("invite", "link", "Invite")
                        .plain()
                        .opens(self.pop == Some(Pop::Invite))
                        .on_click(invite),
                )
            })
            .child(icon_button("room-options", "ellipsis", "Room options").plain().on_click(options))
    }

    fn turn(&mut self, pop: Pop, cx: &mut Context<Self>) {
        self.pop = if self.pop == Some(pop) { None } else { Some(pop) };
        cx.notify();
    }

    fn people(&self, members: &[Member], look: &Look, cx: &mut Context<Self>) -> Div {
        let session = self.session.read(cx);
        let host = session.hosting();
        let me = session.me().to_string();
        let room = session.room();
        let playing = room.map(|room| {
            let audio = match room.state.audio {
                Some(crate::server::episodes::Audio::Dub) => "English dub",
                _ => "Japanese audio",
            };
            let parts = [room.title.clone(), format!("Episode {}", room.state.episode), audio.into()];
            parts.into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>().join(" · ")
        });
        let knocks = session.board().map(|board| board.knocks.clone()).filter(|_| host).unwrap_or_default();
        let count = knocks.len();
        let knocks = knocks.into_iter().map(|knock| self.knock(&knock.member, &knock.name, knock.name.clone(), look));
        let knocks: Vec<Div> = knocks.collect();
        let session = self.session.read(cx);
        let row = |member: &Member| {
            let (tone, words) = (member.presence(), presence_words(member.presence()));
            let colour = match tone {
                Presence::Ready => look.good_mark,
                Presence::Loading | Presence::Browsing => look.wait_mark,
                Presence::Away => look.quiet,
            };
            let name = if member.id == me { format!("{} (you)", member.name) } else { member.name.clone() };
            div()
                .id(SharedString::from(format!("person-{}", member.id)))
                .role(Role::ListItem)
                .aria_label(format!("{name}, {words}{}", if member.host { ", host" } else { "" }))
                .flex()
                .items_center()
                .gap(u(10.))
                .min_h(u(TARGET))
                .px(u(12.))
                .child(
                    div()
                        .relative()
                        .flex_none()
                        .child(avatar(&member.name, session.picture(member), 32., look))
                        .child(dot(colour, look.float)),
                )
                .child(div().flex_1().min_w_0().truncate().body_words().child(name))
                .when(member.host, |row| {
                    row.child(
                        div()
                            .flex()
                            .flex_none()
                            .items_center()
                            .gap(u(4.))
                            .tiny_words()
                            .text_color(look.accent_text)
                            .child(icon("crown").size(u(14.)).text_color(look.accent_text))
                            .child("Host"),
                    )
                })
                .child(div().flex_none().w(u(64.)).text_right().tiny_words().text_color(look.muted).child(words))
                .test_support()
        };
        let groups = groups(members).into_iter().map(|(title, list)| {
            let count = list.len();
            div()
                .when(!title.is_empty(), |all| all.child(note(format!("{title} ({count})"), look)))
                .children(list.into_iter().map(row).collect::<Vec<_>>())
        });
        div()
            .id("people-list")
            .max_h(u(360.))
            .overflow_y_scroll()
            .restrict_scroll_to_axis()
            .py(u(8.))
            .children(playing.map(|words| {
                div()
                    .px(u(12.))
                    .pb(u(8.))
                    .child(div().tiny_words().text_color(look.quiet).child("Now playing"))
                    .child(div().small_words().text_color(look.body).child(words))
            }))
            .when(count > 0, |all| all.child(note(format!("Want to join ({count})"), look)).children(knocks))
            .children(groups.collect::<Vec<_>>())
            .into_div()
    }

    fn knock(&self, member: &str, name: &str, words: String, look: &Look) -> Div {
        let answer = |allow: bool| {
            let (member, session) = (member.to_string(), self.session.clone());
            move |_: &gpui::ClickEvent, _: &mut Window, cx: &mut App| {
                session.update(cx, |session, cx| session.answer_knock(&member, allow, cx));
            }
        };
        let (no, yes) = (answer(false), answer(true));
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(u(8.))
            .px(u(12.))
            .py(u(4.))
            .child(avatar(name, None, 28., look))
            .child(div().flex_1().min_w(u(96.)).small_words().text_color(look.text).child(words))
            .child(button(SharedString::from(format!("not-now-{member}")), "Not now").plain().on_click(no))
            .child(button(SharedString::from(format!("let-in-{member}")), "Let in").main().on_click(yes))
    }

    fn invite(&self, look: &Look, cx: &mut Context<Self>) -> Option<Div> {
        let link = self.invite.clone()?;
        let shown = link.split_once("://").map_or(link.clone(), |(_, rest)| rest.to_string());
        let copy = cx.listener(move |chat, _: &gpui::ClickEvent, _, cx| chat.copy_link(&link, cx));
        Some(
            div()
                .p(u(12.))
                .flex()
                .flex_col()
                .gap(u(8.))
                .child(div().small_words().text_color(look.muted).child(ANYONE))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(u(8.))
                        .child(div().flex_1().min_w_0().truncate().small_words().text_color(look.body).child(shown))
                        .child(
                            button("copy-link", if self.copied { "Copied" } else { "Copy link" })
                                .icon(if self.copied { "check" } else { "copy" })
                                .main()
                                .on_click(copy),
                        ),
                ),
        )
    }

    fn pinned(&self, look: &Look, cx: &mut Context<Self>) -> Option<Div> {
        let desk = self.desk.read(cx);
        let playing = desk.playing.pick();
        let own_file = desk.playing.local && desk.playing.hash.is_empty();
        let session = self.session.read(cx);
        let (host, can_pick, me) = (session.hosting(), session.can_pick(), session.me().to_string());
        let board = session.board()?;
        let room = board.room.as_ref()?;
        let away = board.status == Status::Connecting;
        let unshared = own_file && can_pick && session.at().is_some_and(|at| at != playing);
        let mine = board.me().map_or("", |me| me.name.as_str());
        let waiting = waiting_words(&room.state, &board.waiting_for, mine);
        let knocks = if host { board.knocks.clone() } else { Vec::new() };
        let unreachable = board.unreachable && !host;
        let picks = room.picks.clone();
        let mut rows: Vec<Div> = Vec::new();
        let row = || div().flex().flex_wrap().items_center().gap(u(8.)).px(u(12.)).py(u(4.));
        let words = |words: String| div().flex_1().min_w(u(120.)).small_words().text_color(look.text).child(words);
        if away {
            rows.push(row().child(words(if unreachable { NOT_FOUND.into() } else { RECONNECTING.into() })));
        }
        if self.new_link {
            let copy = cx.listener(|chat, _: &gpui::ClickEvent, _, cx| {
                if let Some(link) = chat.invite.clone() {
                    chat.copy_link(&link, cx);
                }
            });
            rows.push(row().child(words(NEW_LINK.into())).child(button("copy-new", "Copy").on_click(copy)));
        }
        if unshared {
            let choose = self.desk.clone();
            let why = self.desk.read(cx).cannot.release.clone();
            rows.push(
                row().child(words(OWN_FILE.into())).child(
                    button("room-release", "Choose a release")
                        .off(why)
                        .on_click(move |_, _, cx| choose.update(cx, |_, cx| cx.emit(Do::ChooseRelease))),
                ),
            );
        }
        let asking: Vec<&str> = knocks.iter().map(|knock| knock.name.as_str()).collect();
        match (knocks.as_slice(), knock_words(&asking)) {
            ([one], Some(said)) => rows.push(self.knock(&one.member, &one.name, said, look)),
            ([_, _, ..], Some(said)) => {
                let choose = cx.listener(|chat, _: &gpui::ClickEvent, _, cx| {
                    chat.pop = Some(Pop::People);
                    cx.notify();
                });
                let all: Vec<String> = knocks.iter().map(|knock| knock.member.clone()).collect();
                let let_in = cx.listener(move |chat, _: &gpui::ClickEvent, _, cx| {
                    for member in &all {
                        chat.session.update(cx, |session, cx| session.answer_knock(member, true, cx));
                    }
                });
                rows.push(
                    row()
                        .child(words(said))
                        .child(button("choose-knocks", "Choose").on_click(choose))
                        .child(button("let-all-in", "Let all in").main().on_click(let_in)),
                );
            }
            _ => {}
        }
        if let Some(said) = waiting {
            let start = self.acts(Act::Start, cx);
            rows.push(
                row()
                    .child(words(said))
                    .when(host, |row| row.child(button("start-anyway", "Start anyway").on_click(start))),
            );
        }
        let count = picks.len();
        let shown = if self.all_picks { count } else { count.min(2) };
        for pick in &picks[..shown] {
            rows.push(self.suggestion(pick, &me, host, can_pick, look, cx));
        }
        if let Some(more) = more_picks_words(count, self.all_picks) {
            let turn = cx.listener(|chat, _: &gpui::ClickEvent, _, cx| {
                chat.all_picks = !chat.all_picks;
                cx.notify();
            });
            rows.push(row().child(button("more-picks", more).plain().on_click(turn)));
        }
        if rows.is_empty() {
            return None;
        }
        Some(div().flex_none().py(u(8.)).bg(look.card).border_b_1().border_color(look.line).children(rows))
    }

    fn suggestion(
        &self,
        pick: &Suggestion,
        me: &str,
        host: bool,
        can_pick: bool,
        look: &Look,
        cx: &mut Context<Self>,
    ) -> Div {
        let id = |what: &str| SharedString::from(format!("{what}-{}", pick.id));
        let gone = take_back_words(pick, me, host);
        let drop_it = self.acts(Act::Unsuggest(pick.id), cx);
        let watch = Watch { show: pick.anime_id, episode: pick.episode, ..Watch::default() };
        let play = cx.listener(move |_, _: &gpui::ClickEvent, window, cx| nav::play(watch.clone(), window, cx));
        div()
            .px(u(12.))
            .py(u(4.))
            .child(div().tiny_words().text_color(look.quiet).child(suggested_by(pick, me)))
            .child(
                div().small_words().text_color(look.text).child(format!("{} · Episode {}", pick.title, pick.episode)),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(u(8.))
                    .when(can_pick, |row| row.child(button(id("pick-play"), "Play for everyone").main().on_click(play)))
                    .children(gone.map(|words| button(id("pick-gone"), words).plain().on_click(drop_it))),
            )
    }

    fn line(&mut self, at: usize, _: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let look = look::of(cx).clone();
        let session = self.session.read(cx);
        let Some(board) = session.board() else { return div().into_any_element() };
        let Some(line) = board.lines.get(at) else { return div().into_any_element() };
        let same = same_sender(at.checked_sub(1).and_then(|before| board.lines.get(before)), line);
        let line = line.clone();
        let mine = board.mine(&line);
        if line.kind == LineKind::Event {
            let words = div().px(u(12.)).py(u(6.)).tiny_words().text_center().text_color(look.muted);
            return words.child(line.text).into_any_element();
        }
        let face = match same {
            true => div().flex_none().w(u(FACE)),
            false => avatar(&line.from, session.picture_of(&line), FACE, &look),
        };
        let name = (!same).then(|| {
            let name = if mine { "You".to_string() } else { line.from.clone() };
            div().tiny_words().text_color(look.muted).child(name)
        });
        let big = line.kind == LineKind::React || only_emoji(&line.text);
        let words = match big {
            true => div().text_size(u(32.)).line_height(u(40.)),
            false => div().body_words().text_color(look.text),
        };
        let reacts = reactable(&line).map(|message| self.reacts(&line, message, &look, cx));
        let can = reactable(&line).is_some();
        let id = line.id;
        let smile = cx.listener(move |chat, _: &gpui::ClickEvent, window, cx| chat.pick(Some(id), window, cx));
        let menu_line = line.clone();
        let menu = cx.listener(move |chat, event: &MouseDownEvent, window, cx| {
            cx.stop_propagation();
            chat.line_menu(&menu_line, event.position, window, cx);
        });
        div()
            .id(("message", id as usize))
            .role(Role::ListItem)
            .aria_label(format!("{}: {}", if mine { "You" } else { &line.from }, line.text))
            .w_full()
            .flex()
            .items_start()
            .gap(u(8.))
            .px(u(12.))
            .pt(u(if same { 2. } else { 10. }))
            .on_mouse_down(MouseButton::Right, menu)
            .child(face)
            .child(div().flex_1().min_w_0().children(name).child(words.child(line.text.clone())).children(reacts))
            .when(can, |row| {
                row.child(
                    icon_button(
                        ("react-more", id as usize),
                        "face-slightly-smiling",
                        format!("React to {}", line.from),
                    )
                    .plain()
                    .on_click(smile),
                )
            })
            .test_support()
            .into_any_element()
    }

    fn reacts(&self, line: &Line, message: i64, look: &Look, cx: &mut Context<Self>) -> Div {
        let me = self.session.read(cx).me().to_string();
        let pills = line.reacts.iter().map(|react| {
            let on = react.by.iter().any(|by| by.member == me);
            let names: Vec<&str> = react.by.iter().map(|by| by.name.as_str()).collect();
            let emoji = react.emoji.clone();
            let flip = cx.listener(move |chat, _: &gpui::ClickEvent, _, cx| {
                chat.session.update(cx, |session, cx| session.react_to(message, &emoji, cx));
            });
            let ring = ring_inside(look);
            div()
                .id(SharedString::from(format!("pill-{message}-{}", react.emoji)))
                .role(Role::Button)
                .aria_label(format!("{} from {}", react.emoji, names.join(", ")))
                .aria_toggled(if on { Toggled::True } else { Toggled::False })
                .tab_index(0)
                .flex()
                .items_center()
                .h(u(TARGET))
                .cursor_pointer()
                .rounded(u(8.))
                .focus_visible(move |pill| pill.shadow(ring))
                .on_click(flip)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(u(4.))
                        .h(u(28.))
                        .px(u(8.))
                        .rounded_full()
                        .bg(if on { look.tint_strong } else { look.control })
                        .border_1()
                        .border_color(if on { look.accent_text } else { look.line })
                        .child(div().text_size(u(15.)).child(react.emoji.clone()))
                        .child(div().tiny_words().child(react.by.len().to_string())),
                )
                .test_support()
        });
        div().flex().flex_wrap().gap(u(4.)).children(pills.collect::<Vec<_>>())
    }

    fn pick(&mut self, line: Option<u64>, window: &mut Window, cx: &mut Context<Self>) {
        self.picking = line;
        if line.is_some() { &self.picker } else { &self.focus }.focus(window, cx);
        cx.notify();
    }

    fn line_menu(&mut self, line: &Line, at: gpui::Point<gpui::Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let mut items = Vec::new();
        if let Some(message) = reactable(line) {
            let react = QUICK_REACTIONS.map(|emoji| {
                let session = self.session.clone();
                Item::run(emoji, move |_, cx| session.update(cx, |session, cx| session.react_to(message, emoji, cx)))
            });
            let (chat, id) = (cx.weak_entity(), line.id);
            let more = Item::run("More…", move |window, cx| {
                chat.update(cx, |chat, cx| chat.pick(Some(id), window, cx)).ok();
            });
            let react = react.into_iter().chain([Item::line(), more]).collect();
            items.push(Item::more("React", react).icon("face-slightly-smiling"));
        }
        let text = line.text.clone();
        items.push(
            Item::run("Copy", move |_, cx| {
                copy(text.clone(), cx);
                undo::say("Message copied", cx);
            })
            .icon("copy"),
        );
        layers::menu("Message", items, At::Point(at), window, cx);
    }

    fn picker(&self, look: &Look, cx: &mut Context<Self>) -> Option<Div> {
        let session = self.session.read(cx);
        let line = session.board()?.lines.iter().find(|line| Some(line.id) == self.picking)?.clone();
        let message = reactable(&line)?;
        let me = session.me().to_string();
        let on = |emoji: &str| {
            line.reacts.iter().any(|react| react.emoji == emoji && react.by.iter().any(|by| by.member == me))
        };
        let chat = cx.weak_entity();
        let took: Took = Rc::new(move |emoji, more, window, cx| {
            chat.update(cx, |chat, cx| {
                chat.session.update(cx, |session, cx| session.react_to(message, emoji, cx));
                if !more {
                    chat.pick(None, window, cx);
                }
            })
            .ok();
        });
        let close = cx.listener(|chat, _: &gpui::ClickEvent, window, cx| chat.pick(None, window, cx));
        let text = line.text.clone();
        let copy_text = cx.listener(move |chat, _: &gpui::ClickEvent, window, cx| {
            copy(text.clone(), cx);
            undo::say("Message copied", cx);
            chat.pick(None, window, cx);
        });
        let who = line.reacts.iter().map(|react| {
            let names: Vec<&str> = react.by.iter().map(|by| by.name.as_str()).collect();
            div().small_words().text_color(look.body).child(format!("{} {}", react.emoji, names.join(", ")))
        });
        let who: Vec<Div> = who.collect();
        let title = format!("React to {}", line.from);
        Some(
            div().absolute().inset_0().flex().flex_col().justify_end().occlude().bg(look.shade(0.5)).child(
                div()
                    .id("react-sheet")
                    .track_focus(&self.picker)
                    .role(Role::Dialog)
                    .aria_label(title.clone())
                    .bg(look.float)
                    .border_t_1()
                    .border_color(look.line)
                    .p(u(12.))
                    .flex()
                    .flex_col()
                    .gap(u(8.))
                    .on_key_down(cx.listener(|chat, event: &gpui::KeyDownEvent, window, cx| {
                        if event.keystroke.key == "escape" {
                            cx.stop_propagation();
                            chat.pick(None, window, cx);
                        }
                    }))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .child(div().flex_1().min_w_0().truncate().strong_words().child(title))
                            .child(icon_button("react-close", "x", "Close").plain().on_click(close)),
                    )
                    .child(quick("pick", on, look, &took))
                    .child(div().h(px(1.)).bg(look.line))
                    .child(grid("pick", false, on, look, &took))
                    .when(!who.is_empty(), |all| {
                        all.child(div().tiny_words().text_color(look.quiet).child("Who reacted")).children(who)
                    })
                    .child(button("copy-text", "Copy text").icon("copy").on_click(copy_text))
                    .test_support(),
            ),
        )
    }

    pub fn escape(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.picking.is_some() {
            self.pick(None, window, cx);
            return true;
        }
        self.pop.take().inspect(|_| cx.notify()).is_some()
    }
}

trait IntoDiv {
    fn into_div(self) -> Div;
}

impl IntoDiv for gpui::Stateful<Div> {
    fn into_div(self) -> Div {
        div().flex_none().border_b_1().child(self)
    }
}

impl Render for Chat {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = look::of(cx).clone();
        let session = self.session.read(cx);
        let state = session.board().map(|board| (board.status, board.unreachable));
        let members = session.room().map(|room| room.members.clone());
        let all = div().track_focus(&self.focus).relative().size_full().flex().flex_col();
        let (status, unreachable) = match state {
            Some(state) => state,
            None => return all.child(note("You're not in a room.", &look)),
        };
        let notice = match (status, &members) {
            (Status::Pending, _) => Some((WAITING, false, "Cancel")),
            (Status::Refused, _) => Some((REFUSED, true, "Watch on my own")),
            (Status::Unseated, _) => Some((UNSEATED, true, "Watch on my own")),
            (Status::Ended, _) => Some((ENDED, false, "Leave room")),
            (_, None) => Some((if unreachable { NOT_FOUND } else { CONNECTING }, false, "Leave room")),
            _ => None,
        };
        if let Some((words, again, leave)) = notice {
            return all.child(self.notice(words, again, leave, &look, cx));
        }
        let members = members.unwrap_or_default();
        let empty = self.shown.is_empty();
        let below = self.below(cx);
        let header = self.header(&members, &look, cx);
        let pop = match self.pop {
            Some(Pop::People) => Some(self.people(&members, &look, cx).border_color(look.line)),
            Some(Pop::Invite) => self.invite(&look, cx).map(|all| all.border_b_1().border_color(look.line)),
            None => None,
        };
        let pinned = self.pinned(&look, cx);
        let lines = list(self.feed.clone(), cx.processor(Self::line)).size_full();
        let jump = cx.listener(|chat, _: &gpui::ClickEvent, _, cx| chat.to_end(cx));
        let words = if below == 1 { "1 new message".into() } else { format!("{below} new messages") };
        let picker = self.picker(&look, cx);
        all.child(header)
            .children(pop)
            .children(pinned)
            .child(
                div()
                    .id("feed")
                    .role(Role::List)
                    .aria_label("Room messages")
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .pb(u(8.))
                    .child(match empty {
                        true => div().p(u(24.)).text_center().child(note(NO_MESSAGES, &look)).into_any_element(),
                        false => lines.into_any_element(),
                    })
                    .when(below > 0, |feed| {
                        feed.child(
                            div()
                                .absolute()
                                .bottom(u(8.))
                                .left_0()
                                .right_0()
                                .flex()
                                .justify_center()
                                .child(button("new-messages", words).main().after("arrow-down").on_click(jump)),
                        )
                    }),
            )
            .child(div().flex_none().p(u(8.)).border_t_1().border_color(look.line).child(self.composer.clone()))
            .children(picker)
    }
}

pub fn unread_words(session: &Session) -> Option<String> {
    badge(session.unread())
}

struct RoomSettings {
    session: Entity<Session>,
    focus: FocusHandle,
}

impl RoomSettings {
    fn new(session: Entity<Session>, cx: &mut Context<Self>) -> Self {
        cx.observe(&session, |_, _, cx| cx.notify()).detach();
        Self { session, focus: cx.focus_handle() }
    }
}

impl Focusable for RoomSettings {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for RoomSettings {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let session = self.session.read(cx);
        let host = session.hosting();
        let (ask, wait, anyone) = session.room().map(|room| (room.ask, room.wait, room.anyone)).unwrap_or_default();
        let over = kept::on(OVERLAY, true, cx);
        let view = cx.entity();
        let sends = |act: Act| {
            let session = self.session.clone();
            move |_: &mut Window, cx: &mut App| session.update(cx, |session, cx| session.act(act.clone(), cx))
        };
        div()
            .track_focus(&self.focus)
            .flex()
            .flex_col()
            .when(host, |all| {
                all.child(
                    switch("room-ask", "Ask before someone joins", ask)
                        .under("You let each person in.")
                        .does(sends(Act::Ask(!ask))),
                )
                .child(
                    switch("room-wait", "Wait for everyone", wait)
                        .under("Play holds while anyone is still loading.")
                        .does(sends(Act::Wait(!wait))),
                )
                .child(
                    switch("room-anyone", "Anyone can change what's playing", anyone)
                        .under("Off: friends suggest, you decide.")
                        .does(sends(Act::Anyone(!anyone))),
                )
            })
            .child(
                switch("room-over", "Messages on the video", over)
                    .under("Chat and reactions pop up over the picture, on this device.")
                    .does(move |_, cx| {
                        kept::keep(OVERLAY, if over { "false" } else { "true" }, cx);
                        view.update(cx, |_, cx| cx.notify());
                    }),
            )
            .child(div().flex().justify_end().pt(u(12.)).child(button("room-done", "Done").main().on_click(
                |_, window, cx| {
                    layers::close(window, cx);
                },
            )))
    }
}
