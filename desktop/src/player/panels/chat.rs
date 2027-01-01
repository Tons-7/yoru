use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::prelude::*;
use gpui::{
    AnyElement, App, Bounds, ClipboardItem, Context, Div, Entity, EventEmitter, FocusHandle, Focusable, FollowMode,
    KeyDownEvent, ListAlignment, ListState, MouseButton, MouseDownEvent, Pixels, Role, SharedString, Stateful, Task,
    Toggled, Window, canvas, div, list, px, relative,
};
use gpui_kit::TestSupportExt as _;

use super::bits::{note, switch};
use super::compose::{Composer, Told, presses, walks};
use super::desk::{Desk, Do};
use super::faces::{Took, across, avatar, cells, dot, emoji_button, held, other_emoji, tray, tray_across, walked};
use super::kept;
use super::room::{self, OVERLAY, Session, reactable};
use crate::actions::opens_menu;
use crate::look::{self, Look, Words as _, u};
use crate::nav;
use crate::parts::button::{button, icon_button};
use crate::parts::layers::{self, At, Question};
use crate::parts::menu::Item;
use crate::parts::settle::settle;
use crate::parts::{TARGET, icon, motion, on_phone, ring_inside, tip};
use crate::rules::room::{
    NO_MESSAGES, NOT_FOUND, OWN_FILE, QUICK_REACTIONS, REACTIONS, RECONNECTING, UNSEATED, badge, groups, knock_words,
    leave_words, more_picks_words, only_emoji, presence_words, same_sender, suggested_by, summary, take_back_words,
    waiting_words,
};
use crate::server::room_board::{Line, LineKind, Reacts, Status};
use crate::server::rooms::{Act, Member, Presence, Suggestion};
use crate::state::places::{Browse, Place, Watch};
use crate::state::undo;

const WAITING: &str = "Waiting for the host to let you in…";
const REFUSED: &str = "The host didn't let you in this time.";
const CONNECTING: &str = "Connecting to the room…";
const ENDED: &str = "The room has ended, or its Yoru can't be reached.";
const ANYONE: &str = "Anyone with this link can join from their own Yoru.";
const ADDS_MORE: &str = "Hold Shift to add more";
pub const NEW_LINK: &str = "The room has a new link";
const COPIED_FOR: Duration = Duration::from_secs(2);
const FACE: f32 = 40.;
const AROUND: f32 = 17.;
const FRESH: Duration = Duration::from_millis(400);
const SHEET: Duration = Duration::from_millis(200);
const PILL: f32 = 28.;
const WIDEST_PILL: f32 = 96.;
const PILLS_MEET: f32 = 4.;
const LAST_GAP: f32 = 8.;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Pop {
    People,
    Invite,
}

struct Turned {
    line: u64,
    emoji: String,
    since: Instant,
    gone: Option<(usize, Reacts)>,
}

impl Turned {
    fn fresh(&self, line: u64) -> bool {
        self.line == line && self.since.elapsed() < FRESH
    }
}

#[derive(Clone, Copy)]
struct Spot {
    bounds: Bounds<Pixels>,
    above: f32,
}

fn bar_top(same: bool, above: Option<f32>) -> f32 {
    let wanted: f32 = if same { -42. } else { -20. };
    wanted.max(2. - above.unwrap_or(f32::MAX))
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
    walk: FocusHandle,
    at: Option<u64>,
    lit: Option<u64>,
    over: Option<u64>,
    on_bar: Option<u64>,
    picking: Option<u64>,
    sheet: bool,
    sudden: bool,
    spot: usize,
    picker: FocusHandle,
    before: Option<FocusHandle>,
    reacts: HashMap<u64, Vec<Reacts>>,
    turned: Vec<Turned>,
    fresh: HashMap<u64, Instant>,
    newer: usize,
    spots: HashMap<u64, Spot>,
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

pub fn wide_chat(window: &Window) -> f32 {
    super::dock_width(window).min(super::window_width(window)) - AROUND
}

fn turned(old: &[Reacts], new: &[Reacts]) -> (Vec<String>, Vec<(usize, Reacts)>) {
    let missing = |all: &[Reacts], emoji: &str| all.iter().all(|react| react.emoji != emoji);
    let came = new.iter().filter(|react| missing(old, &react.emoji)).map(|react| react.emoji.clone());
    let gone = old.iter().enumerate().filter(|(_, react)| missing(new, &react.emoji));
    (came.collect(), gone.map(|(at, react)| (at, react.clone())).collect())
}

fn who(react: &Reacts, me: &str) -> String {
    let mine = react.by.iter().any(|by| by.member == me).then_some("You");
    let others = react.by.iter().filter(|by| by.member != me).map(|by| by.name.as_str());
    mine.into_iter().chain(others).collect::<Vec<_>>().join(", ")
}

fn stepped(all: &[u64], at: u64, key: &str) -> Option<u64> {
    let place = all.iter().position(|id| *id == at)?;
    let last = all.len() - 1;
    let to = match key {
        "up" => place.saturating_sub(1),
        "down" => (place + 1).min(last),
        "home" => 0,
        "end" => last,
        _ => return None,
    };
    Some(all[to])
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
            walk: cx.focus_handle().tab_stop(true),
            at: None,
            lit: None,
            over: None,
            on_bar: None,
            picking: None,
            sheet: false,
            sudden: false,
            spot: 0,
            picker: cx.focus_handle().tab_stop(true),
            before: None,
            reacts: HashMap::new(),
            turned: Vec::new(),
            fresh: HashMap::new(),
            newer: 0,
            spots: HashMap::new(),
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
        let reacts = session.board().into_iter().flat_map(|board| &board.lines);
        let reacts = reacts.filter(|line| !line.reacts.is_empty()).map(|line| (line.id, line.reacts.clone()));
        let reacts: HashMap<u64, Vec<Reacts>> = reacts.collect();
        self.follow_reacts(reacts);
        self.fresh.retain(|_, since| since.elapsed() < FRESH);
        if let Some(last) = self.shown.last() {
            let now = Instant::now();
            self.fresh.extend(ids.iter().filter(|id| *id > last).map(|id| (*id, now)));
        }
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
            (self.picking, self.sheet) = (None, false);
        }
        self.at = self.at.filter(|id| ids.contains(id));
        self.shown = ids;
        cx.notify();
    }

    fn follow_reacts(&mut self, reacts: HashMap<u64, Vec<Reacts>>) {
        let old = std::mem::replace(&mut self.reacts, reacts);
        self.turned.retain(|turned| turned.since.elapsed() < FRESH);
        let since = Instant::now();
        let lines: HashSet<u64> = old.keys().chain(self.reacts.keys()).copied().collect();
        for line in lines.into_iter().filter(|line| self.shown.contains(line)) {
            let of = |all: &HashMap<u64, Vec<Reacts>>| all.get(&line).cloned().unwrap_or_default();
            let (came, gone) = turned(&of(&old), &of(&self.reacts));
            let came = came.into_iter().map(|emoji| Turned { line, emoji, since, gone: None });
            let gone = gone.into_iter().map(|(at, react)| {
                let emoji = react.emoji.clone();
                Turned { line, emoji, since, gone: Some((at, react)) }
            });
            for new in came.chain(gone).collect::<Vec<_>>() {
                self.turned.retain(|old| old.line != new.line || old.emoji != new.emoji);
                self.turned.push(new);
            }
        }
    }

    fn walkable(&self, cx: &App) -> Vec<u64> {
        let board = self.session.read(cx).board();
        let lines = board.into_iter().flat_map(|board| &board.lines);
        lines.filter(|line| reactable(line).is_some()).map(|line| line.id).collect()
    }

    fn find(&self, id: u64, cx: &App) -> Option<Line> {
        self.session.read(cx).board()?.lines.iter().find(|line| line.id == id).cloned()
    }

    fn feed_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let press = &event.keystroke;
        if !self.walk.is_focused(window) || !walks(press) {
            return;
        }
        let all = self.walkable(cx);
        let Some(at) = self.at.or(all.last().copied()) else { return };
        let asks = presses(press) && (press.key == "enter" || self.at.is_some());
        if asks {
            self.pick(Some(at), window, cx);
        } else if opens_menu(press) {
            let Some(line) = self.find(at, cx) else { return };
            let Some(spot) = self.spots.get(&at).copied() else { return };
            self.line_menu(&line, spot.bounds.center(), window, cx);
        } else {
            let Some(to) = stepped(&all, at, &press.key) else { return };
            self.at = Some(to);
            match self.shown.iter().position(|id| *id == to) {
                _ if Some(&to) == all.last() => self.to_end(cx),
                Some(place) => self.feed.scroll_to_reveal_item(place),
                None => {}
            }
        }
        cx.stop_propagation();
        cx.notify();
    }

    fn hovers(&mut self, id: u64, on: bool, bar: bool, cx: &mut Context<Self>) {
        let was = (self.over, self.on_bar);
        if on && !bar {
            self.on_bar = self.on_bar.filter(|held| *held == id);
        }
        let slot = if bar { &mut self.on_bar } else { &mut self.over };
        if on {
            *slot = Some(id);
        } else if *slot == Some(id) {
            *slot = None;
        }
        if was != (self.over, self.on_bar) {
            cx.notify();
        }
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

    fn pinned(&self, look: &Look, cx: &mut Context<Self>) -> Option<(usize, Div)> {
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
        let count = rows.len();
        Some((count, div().py(u(8.)).bg(look.card).border_b_1().border_color(look.line).children(rows)))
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

    fn line(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let look = look::of(cx).clone();
        let session = self.session.read(cx);
        let Some(board) = session.board() else { return div().into_any_element() };
        let Some(line) = board.lines.get(at) else { return div().into_any_element() };
        let same = same_sender(at.checked_sub(1).and_then(|before| board.lines.get(before)), line);
        let last = at + 1 == board.lines.len();
        let line = line.clone();
        let mine = board.mine(&line);
        let face = match same {
            true => div().flex_none().w(u(FACE)),
            false => avatar(&line.from, session.picture_of(&line), FACE, &look),
        };
        let id = line.id;
        let new = self.fresh.get(&id).is_some_and(|since| since.elapsed() < FRESH);
        let come = if new { motion::here(("line-here", id as usize), true, motion::QUICK, window, cx) } else { 1. };
        if line.kind == LineKind::Event {
            let words = div().px(u(12.)).py(u(6.)).tiny_words().text_center().text_color(look.muted);
            return words.opacity(come).child(line.text).into_any_element();
        }
        let name = (!same).then(|| match mine {
            true => div().label_words().text_color(look.accent_text).child("You"),
            false => div().label_words().truncate().text_color(look.muted).child(line.from.clone()),
        });
        let big = line.kind == LineKind::React || only_emoji(&line.text);
        let words = match big {
            true => div().text_size(u(32.)).line_height(u(40.)),
            false => div().body_words().text_color(look.text),
        };
        let message = reactable(&line);
        let reacts = message.and_then(|message| self.pills(&line, message, &look, window, cx));
        let lit = self.lit == Some(id);
        let chosen = self.sheet && self.picking == Some(id);
        let pointed = self.over == Some(id) || self.on_bar == Some(id);
        let bar = motion::here(("bar-here", id as usize), pointed && message.is_some(), motion::QUICK, window, cx);
        let bar = if lit { 1. } else { bar };
        let tint = bar.max(if chosen { 1. } else { 0. });
        let bar = message.filter(|_| bar > 0.).map(|message| self.bar(&line, message, same, bar, &look, cx));
        let chat = cx.weak_entity();
        let hold = message.map(|_| {
            held(move |window, cx| {
                chat.update(cx, |chat, cx| chat.pick(Some(id), window, cx)).ok();
            })
        });
        let menu_line = line.clone();
        let menu = cx.listener(move |chat, event: &MouseDownEvent, window, cx| {
            cx.stop_propagation();
            chat.line_menu(&menu_line, event.position, window, cx);
        });
        let over = cx.listener(move |chat, on: &bool, _, cx| chat.hovers(id, *on, false, cx));
        let row = div()
            .id(("message", id as usize))
            .role(Role::ListItem)
            .aria_label(format!("{}: {}", if mine { "You" } else { &line.from }, line.text))
            .relative()
            .top(u(6. * (1. - come)))
            .opacity(come)
            .w_full()
            .flex()
            .items_start()
            .gap(u(10.))
            .px(u(6.))
            .pt(u(if same { 2. } else { 8. }))
            .pb(u(2.))
            .rounded(u(8.))
            .when(!look.plain, |row| row.bg(look.text.opacity(0.05 * tint)))
            .when(lit, |row| row.aria_active_descendant().shadow(ring_inside(&look)))
            .on_mouse_down(MouseButton::Right, menu)
            .when(!on_phone(), |row| row.on_hover(over))
            .children(hold)
            .children(bar.is_some().then(|| self.measure(id, cx)))
            .child(face)
            .child(div().flex_1().min_w_0().children(name).child(words.child(line.text.clone())).children(reacts))
            .children(bar)
            .test_support();
        div().w_full().px(u(6.)).when(last, |all| all.pb(u(LAST_GAP))).child(row).into_any_element()
    }

    fn measure(&self, id: u64, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let (chat, known) = (cx.weak_entity(), self.spots.get(&id).map(|spot| spot.bounds));
        let look = move |bounds: Bounds<Pixels>, window: &mut Window, _: &mut App| {
            if known != Some(bounds) {
                window.on_next_frame(move |window, cx| {
                    chat.update(cx, |chat, cx| chat.found(id, bounds, window, cx)).ok();
                });
            }
        };
        canvas(look, |_, _, _, _| {}).absolute().inset_0()
    }

    fn found(&mut self, id: u64, bounds: Bounds<Pixels>, window: &Window, cx: &mut Context<Self>) {
        let above = f32::from(bounds.top() - self.feed.viewport_bounds().top());
        let above = above * 16. / f32::from(window.rem_size());
        self.spots.retain(|id, _| self.shown.contains(id));
        self.spots.insert(id, Spot { bounds, above });
        cx.notify();
    }

    fn bar(
        &self,
        line: &Line,
        message: i64,
        same: bool,
        shown: f32,
        look: &Look,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let (id, session) = (line.id, self.session.read(cx));
        let given = |emoji: &str| session.board().is_some_and(|board| board.reacted(message, emoji));
        let chat = cx.weak_entity();
        let took: Took = Rc::new(move |emoji, _, _, cx| {
            chat.update(cx, |chat, cx| chat.react_to(message, emoji, cx)).ok();
        });
        let quick = QUICK_REACTIONS.map(|emoji| {
            let one = emoji_button(&format!("bar-{id}"), emoji, given(emoji), look, &took);
            one.flex_none().w(u(TARGET)).test_support()
        });
        let over = cx.listener(move |chat, on: &bool, _, cx| chat.hovers(id, *on, true, cx));
        let smile = cx.listener(move |chat, _: &gpui::ClickEvent, window, cx| chat.pick(Some(id), window, cx));
        let more = icon_button(("react-more", id as usize), "face-slightly-smiling", "More reactions")
            .name(format!("React to {}", line.from))
            .plain()
            .on_click(smile);
        div()
            .id(("message-bar", id as usize))
            .block_mouse_except_scroll()
            .on_hover(over)
            .absolute()
            .right(u(2.))
            .top(u(bar_top(same, self.spots.get(&id).map(|spot| spot.above))))
            .p(u(2.))
            .flex()
            .items_center()
            .rounded(u(12.))
            .bg(look.card)
            .border_1()
            .border_color(look.line)
            .shadow(look.floating())
            .opacity(shown)
            .children(quick)
            .child(more)
    }

    fn react_to(&mut self, message: i64, emoji: &str, cx: &mut Context<Self>) {
        self.session.update(cx, |session, cx| session.react_to(message, emoji, cx));
    }

    fn pills(
        &self,
        line: &Line,
        message: i64,
        look: &Look,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let mut all: Vec<(Reacts, bool)> = line.reacts.iter().map(|react| (react.clone(), true)).collect();
        for left in self.turned.iter().filter(|turned| turned.fresh(line.id)) {
            if let Some((at, react)) = &left.gone {
                all.insert((*at).min(all.len()), (react.clone(), false));
            }
        }
        let mut most = 0_f32;
        let mut drawn = Vec::new();
        for (react, stays) in all {
            let id = SharedString::from(format!("pill-here-{message}-{}", react.emoji));
            let part = motion::here(id, stays, motion::QUICK, window, cx);
            let moves = self.turned.iter().any(|turned| turned.fresh(line.id) && turned.emoji == react.emoji);
            let part = if stays && !moves { 1. } else { part };
            if stays || part > 0. {
                most = most.max(part);
                drawn.push(self.pill(&react, message, part, stays, look, cx));
            }
        }
        let close = PILLS_MEET + 2. - (TARGET - PILL) / 2.;
        let row = || div().flex().flex_wrap().gap_x(u(4.)).mt(u(close * most)).mb(u(close * most));
        (!drawn.is_empty()).then(|| row().children(drawn))
    }

    fn pill(
        &self,
        react: &Reacts,
        message: i64,
        part: f32,
        stays: bool,
        look: &Look,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let me = self.session.read(cx).me();
        let on = react.by.iter().any(|by| by.member == me);
        let (names, count) = (who(react, me), react.by.len());
        let emoji = react.emoji.clone();
        let flip = cx.listener(move |chat, _: &gpui::ClickEvent, _, cx| chat.react_to(message, &emoji, cx));
        let (ring, over) = (ring_inside(look), look.control_hover);
        let (fill, edge, ink) = match on {
            true => (look.tint_strong, look.accent_text, look.on_tint),
            false => (look.control, look.line, look.control_text),
        };
        div()
            .id(SharedString::from(format!("pill-{message}-{}", react.emoji)))
            .group("pill")
            .role(Role::Button)
            .aria_label(format!("{} {count}, from {names}", react.emoji))
            .aria_toggled(if on { Toggled::True } else { Toggled::False })
            .tab_index(0)
            .flex()
            .flex_none()
            .items_center()
            .h(u(TARGET * part))
            .my(u(-PILLS_MEET * part))
            .when(part < 1., |pill| pill.max_w(u(WIDEST_PILL * part)).opacity(part).overflow_hidden())
            .rounded(u(8.))
            .focus_visible(move |pill| pill.shadow(ring))
            .when(stays, |pill| pill.cursor_pointer().tooltip(tip(names)).on_click(flip))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .gap(u(5.))
                    .h(u(PILL))
                    .min_w(u(TARGET))
                    .px(u(8.))
                    .rounded_full()
                    .bg(fill)
                    .border_1()
                    .border_color(edge)
                    .text_color(ink)
                    .when(!on && !look.plain, |face| face.group_hover("pill", move |face| face.bg(over)))
                    .child(div().text_size(u(15.)).line_height(u(20.)).child(react.emoji.clone()))
                    .child(div().tiny_words().child(count.to_string())),
            )
            .test_support()
    }

    fn pick(&mut self, line: Option<u64>, window: &mut Window, cx: &mut Context<Self>) {
        self.sudden = window.last_input_was_keyboard();
        match line {
            Some(id) => {
                if !self.sheet {
                    self.before = window.focused(cx);
                }
                (self.picking, self.sheet, self.spot) = (Some(id), true, 0);
                (self.over, self.on_bar) = (None, None);
                self.picker.focus(window, cx);
            }
            None if self.sheet => {
                self.sheet = false;
                self.before.take().unwrap_or_else(|| self.focus.clone()).focus(window, cx);
            }
            None => {}
        }
        cx.notify();
    }

    fn give(&mut self, emoji: &str, more: bool, window: &mut Window, cx: &mut Context<Self>) {
        let line = self.picking.filter(|_| self.sheet).and_then(|id| self.find(id, cx));
        let Some(message) = line.as_ref().and_then(reactable) else { return };
        self.react_to(message, emoji, cx);
        if !more {
            self.pick(None, window, cx);
        }
    }

    fn sheet_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let press = &event.keystroke;
        if !self.picker.is_focused(window) || !walks(press) {
            return;
        }
        let others = other_emoji();
        let count = REACTIONS.len() + others.len();
        if presses(press) {
            let emoji = REACTIONS.iter().chain(&others).nth(self.spot).copied().unwrap_or_default();
            self.give(emoji, press.modifiers.shift, window, cx);
        } else {
            let Some(to) = walked(self.spot, &press.key, count, tray_across(wide_chat(window))) else { return };
            self.spot = to;
        }
        cx.stop_propagation();
        cx.notify();
    }

    fn line_menu(&mut self, line: &Line, at: gpui::Point<gpui::Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let mut items = Vec::new();
        if reactable(line).is_some() {
            let (chat, id) = (cx.weak_entity(), line.id);
            let react = Item::run("React…", move |window, cx| {
                chat.update(cx, |chat, cx| chat.pick(Some(id), window, cx)).ok();
            });
            items.push(react.icon("face-slightly-smiling"));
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

    fn picker(&self, look: &Look, window: &mut Window, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let part = motion::here("react-sheet-here", self.sheet, SHEET, window, cx);
        let part = match (self.sudden, self.sheet) {
            (true, true) => 1.,
            (true, false) => 0.,
            _ => part,
        };
        if !self.sheet && part <= 0. {
            return None;
        }
        let line = self.find(self.picking?, cx)?;
        let message = reactable(&line)?;
        let session = self.session.read(cx);
        let me = session.me().to_string();
        let on = |emoji: &str| session.board().is_some_and(|board| board.reacted(message, emoji));
        let chat = cx.weak_entity();
        let took: Took = Rc::new(move |emoji, more, window, cx| {
            chat.update(cx, |chat, cx| chat.give(emoji, more, window, cx)).ok();
        });
        let wide = wide_chat(window);
        let spot = self.picker.is_focused(window) && window.last_input_was_keyboard();
        let spot = Some(self.spot).filter(|_| spot);
        let first = spot.filter(|spot| *spot < REACTIONS.len());
        let other = spot.and_then(|spot| spot.checked_sub(REACTIONS.len()));
        let quick = tray("pick", wide, first, on, look, &took);
        let others = cells("pick", &other_emoji(), across(wide, REACTIONS.len()), other, on, look, &took);
        let close = cx.listener(|chat, _: &gpui::ClickEvent, window, cx| chat.pick(None, window, cx));
        let away = cx.listener(|chat, _: &gpui::ClickEvent, window, cx| chat.pick(None, window, cx));
        let text = line.text.clone();
        let copy_text = cx.listener(move |chat, _: &gpui::ClickEvent, window, cx| {
            copy(text.clone(), cx);
            undo::say("Message copied", cx);
            chat.pick(None, window, cx);
        });
        let reacted = line.reacts.iter().enumerate().map(|(at, react)| {
            let names = who(react, &me);
            div()
                .id(("reacted", at))
                .role(Role::ListItem)
                .aria_label(format!("{} {names}", react.emoji))
                .flex()
                .items_start()
                .gap(u(8.))
                .child(div().flex_none().w(u(24.)).text_center().text_size(u(16.)).child(react.emoji.clone()))
                .child(div().flex_1().min_w_0().small_words().text_color(look.body).child(names))
        });
        let reacted: Vec<_> = reacted.collect();
        let whose = if line.member == me { "You".to_string() } else { line.from.clone() };
        let sheet = div()
            .w_full()
            .p(u(8.))
            .flex()
            .flex_col()
            .gap(u(8.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(u(8.))
                    .pl(u(4.))
                    .child(div().flex_none().max_w(relative(0.4)).truncate().strong_words().child(whose))
                    .child(div().flex_1().min_w_0().truncate().small_words().text_color(look.muted).child(line.text))
                    .child(icon_button("react-close", "x", "Close").tip("Close (Esc)").plain().on_click(close)),
            )
            .child(
                div()
                    .id("react-cells")
                    .role(Role::Group)
                    .aria_label("Reactions")
                    .track_focus(&self.picker)
                    .on_key_down(cx.listener(Self::sheet_key))
                    .flex()
                    .flex_col()
                    .gap(u(8.))
                    .child(quick)
                    .child(others)
                    .test_support(),
            )
            .when(!reacted.is_empty(), |all| {
                all.child(
                    div()
                        .id("who-reacted")
                        .role(Role::List)
                        .aria_label("Who reacted")
                        .flex()
                        .flex_col()
                        .gap(u(6.))
                        .px(u(4.))
                        .pt(u(8.))
                        .border_t_1()
                        .border_color(look.line)
                        .child(div().small_words().text_color(look.muted).child("Who reacted"))
                        .children(reacted)
                        .test_support(),
                )
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .pl(u(4.))
                    .child(div().small_words().text_color(look.quiet).when(!on_phone(), |it| it.child(ADDS_MORE)))
                    .child(button("copy-text", "Copy text").plain().icon("copy").on_click(copy_text)),
            );
        let sheet = div()
            .id("react-sheet")
            .role(Role::Dialog)
            .aria_label(format!("React to {}", line.from))
            .relative()
            .top(u(24. * (1. - part)))
            .w_full()
            .max_h_full()
            .overflow_y_scroll()
            .restrict_scroll_to_axis()
            .rounded_t(u(12.))
            .bg(look.float)
            .border_t_1()
            .border_color(look.line)
            .on_click(|_, _, cx| cx.stop_propagation())
            .child(sheet)
            .test_support();
        Some(
            div()
                .id("react-back")
                .absolute()
                .inset_0()
                .overflow_hidden()
                .flex()
                .flex_col()
                .justify_end()
                .when(self.sheet, |back| back.occlude().on_click(away))
                .bg(look.shade(0.5))
                .opacity(part)
                .child(sheet),
        )
    }

    pub fn escape(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.sheet {
            self.pick(None, window, cx);
            return true;
        }
        if self.composer.update(cx, |composer, cx| composer.fold_emoji(window, cx)) {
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
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = look::of(cx).clone();
        let by_keys = window.last_input_was_keyboard();
        let walks = self.walk.is_focused(window) || self.lit.is_some() && self.walk.contains_focused(window, cx);
        self.lit = (by_keys && walks).then(|| self.at.or_else(|| self.walkable(cx).last().copied())).flatten();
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
        let popped = self.pop.map_or(0_u64, |pop| pop as u64 + 1);
        let pinned = self.pinned(&look, cx);
        let pinned_rows = pinned.as_ref().map_or(0, |(count, _)| *count as u64);
        let lines = list(self.feed.clone(), cx.processor(Self::line)).size_full();
        let jump = cx.listener(|chat, _: &gpui::ClickEvent, window, cx| {
            if window.last_input_was_keyboard() {
                chat.at = None;
                chat.walk.focus(window, cx);
            }
            chat.to_end(cx);
        });
        if below > 0 {
            self.newer = below;
        }
        let risen = motion::here("jump-here", below > 0, motion::QUICK, window, cx);
        let words = if self.newer == 1 { "1 new message".into() } else { format!("{} new messages", self.newer) };
        let picker = self.picker(&look, window, cx);
        all.child(header)
            .child(div().flex_none().w_full().child(settle("chat-pop", popped, div().children(pop))))
            .child(
                div()
                    .id("chat-pinned")
                    .flex_none()
                    .w_full()
                    .max_h(relative(0.45))
                    .overflow_y_scroll()
                    .restrict_scroll_to_axis()
                    .child(settle("pinned-rows", pinned_rows, div().children(pinned.map(|(_, rows)| rows)))),
            )
            .child(
                div()
                    .id("feed")
                    .role(Role::List)
                    .aria_label("Room messages")
                    .track_focus(&self.walk)
                    .on_key_down(cx.listener(Self::feed_key))
                    .capture_any_mouse_down(|_, window, _| window.prevent_default())
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(match empty {
                        true => div()
                            .size_full()
                            .p(u(24.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_center()
                            .child(note(NO_MESSAGES, &look))
                            .into_any_element(),
                        false => lines.into_any_element(),
                    })
                    .when(risen > 0., |feed| {
                        feed.child(
                            div()
                                .absolute()
                                .bottom(u(8. * risen))
                                .left_0()
                                .right_0()
                                .flex()
                                .justify_center()
                                .opacity(risen)
                                .child(button("new-messages", words).main().pill().after("arrow-down").on_click(jump)),
                        )
                    })
                    .test_support(),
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::server::room_board::Reactor;

    fn react(emoji: &str, by: &[&str]) -> Reacts {
        let by = by.iter().map(|name| Reactor { member: name.to_lowercase(), name: name.to_string() });
        Reacts { emoji: emoji.into(), by: by.collect() }
    }

    #[test]
    fn your_own_reaction_is_named_first() {
        let all = react("x", &["Mia", "Tom", "Ann"]);
        assert_eq!((who(&all, "tom"), who(&all, "me")), ("You, Mia, Ann".into(), "Mia, Tom, Ann".into()));
    }

    #[test]
    fn reactions_that_come_and_go_are_told_apart_from_counts() {
        let old = [react("a", &["Mia"]), react("b", &["Tom"])];
        let new = [react("a", &["Mia", "Tom"]), react("c", &["Tom"])];
        assert_eq!(turned(&old, &new), (vec!["c".to_string()], vec![(1, old[1].clone())]));
        assert_eq!(turned(&old, &old), (vec![], vec![]));
    }

    #[test]
    fn the_message_bar_stays_inside_the_list() {
        assert_eq!((bar_top(false, None), bar_top(true, Some(300.))), (-20., -42.));
        assert_eq!((bar_top(false, Some(0.)), bar_top(true, Some(10.)), bar_top(true, Some(-14.))), (2., -8., 16.));
    }

    #[test]
    fn arrows_walk_the_messages() {
        let all = [2, 5, 9];
        assert_eq!(
            [(9, "up"), (2, "up"), (9, "down"), (5, "home"), (5, "end")].map(|(at, key)| stepped(&all, at, key)),
            { [Some(5), Some(2), Some(9), Some(2), Some(9)] }
        );
        assert_eq!((stepped(&all, 5, "x"), stepped(&all, 7, "up")), (None, None));
    }
}
