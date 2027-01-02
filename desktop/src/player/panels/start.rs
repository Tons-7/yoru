use std::sync::Arc;
use std::time::Duration;

use gpui::prelude::*;
use gpui::{App, Context, Div, Entity, FocusHandle, Focusable, SharedString, Task, WeakEntity, Window, div};
use gpui_kit::component::input::{InputEvent, InputState};

use super::chat::{Chat, copy};
use super::desk::Desk;
use super::room::{self, NAME, Session, faces_of};
use super::step::heard;
use super::work::{ask, away};
use super::{faces, kept};
use crate::here::alone;
use crate::images::picture;
use crate::look::{self, Look, Words as _, u};
use crate::nav;
use crate::parts::button::button;
use crate::parts::controls::field;
use crate::parts::icon;
use crate::parts::layers;
use crate::rules::room::{LONGEST_NAME, OWN_FILE};
use crate::server::episodes::Audio;
use crate::server::rooms::{Act, NewRoom, Opened, Room, RoomLink, Seat};
use crate::server::system::InstallStage;
use crate::server::{Client, Fault, Reply};
use crate::state::fetching::{AccessNow, MyProfile, SetupNow, ShowCard};
use crate::state::places::Watch as Place;
use crate::state::store::{self, Change, Watch, watch};
use crate::state::undo;
use crate::system::shell;

const WIDTH: f32 = 480.;
const TUNNEL: &str = "cloudflared";
const LARGEST_FACE: usize = 32 << 10;
const COPIED_FOR: Duration = Duration::from_secs(2);
const ANYONE: &str = "Anyone with this link can join from their own Yoru.";
const AT_HOME: &str = "This link works only on your home network.";
const ABOUT_HOST: &str = "Friends with their own Yoru join from a link, and everyone plays, pauses and jumps in step.";
const ABOUT_GUEST: &str = "You are joining a room. Everyone plays, pauses and jumps in step.";
const NOT_YET: &str = "Watch together starts once the episode is playing.";
const ON_A_PHONE: &str = "Rooms start on a computer running Yoru. You can join a friend's room here with its link.";
const NOT_HERE: &str = "Rooms start on the PC running Yoru. Open this episode there, then join with its link.";

fn shortened(name: &str) -> String {
    let mut left = LONGEST_NAME;
    let fits = |letter: &char| {
        let size = letter.len_utf16();
        let room = size <= left;
        left = left.saturating_sub(size);
        room
    };
    name.chars().take_while(fits).collect()
}

fn hosts(cx: &App) -> bool {
    store::known(&AccessNow, cx).is_some_and(|access| access.host)
}

fn usual_name(cx: &App) -> String {
    let own = if hosts(cx) { String::new() } else { kept::word(NAME, cx) };
    let shown = || store::known(&MyProfile, cx).map(|profile| profile.shown.clone()).unwrap_or_default();
    if own.is_empty() { shown() } else { own }
}

fn data_url(kind: &str, bytes: &[u8]) -> Option<String> {
    const LETTERS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let kind = kind.split(';').next().unwrap_or_default().trim();
    let known = matches!(kind, "image/webp" | "image/jpeg" | "image/png");
    if !known || bytes.is_empty() || bytes.len() > LARGEST_FACE {
        return None;
    }
    let mut out = format!("data:{kind};base64,");
    for three in bytes.chunks(3) {
        let whole = three.iter().fold(0u32, |sum, byte| sum << 8 | u32::from(*byte)) << (8 * (3 - three.len()));
        for place in 0..4 {
            let letter = LETTERS[(whole >> (18 - 6 * place) & 63) as usize];
            out.push(if place <= three.len() { letter as char } else { '=' });
        }
    }
    Some(out)
}

fn my_face(yoru: &Client) -> String {
    let face = yoru.profile().and_then(|profile| yoru.profile_picture(&profile.version)).ok();
    face.and_then(|face| data_url(&face.kind, &face.bytes)).unwrap_or_default()
}

struct Name {
    input: Entity<InputState>,
    typed: bool,
    fallback: &'static str,
}

impl Name {
    fn new<V: 'static>(
        fallback: &'static str,
        name_of: fn(&mut V) -> &mut Name,
        enter: fn(&mut V, &mut Window, &mut Context<V>),
        window: &mut Window,
        cx: &mut Context<V>,
    ) -> Self {
        let usual = usual_name(cx);
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(fallback).default_value(usual));
        cx.subscribe_in(&input, window, move |view, input, event: &InputEvent, window, cx| match event {
            InputEvent::Change => {
                name_of(view).typed = true;
                let typed = input.read(cx).value().to_string();
                let fits = shortened(&typed);
                if fits != typed {
                    input.update(cx, |input, cx| input.set_value(fits, window, cx));
                }
            }
            InputEvent::PressEnter { .. } => enter(view, window, cx),
            _ => {}
        })
        .detach();
        Self { input, typed: false, fallback }
    }

    fn arrived(&self, window: &mut Window, cx: &mut App) {
        let usual = usual_name(cx);
        if !self.typed && !usual.is_empty() && self.input.read(cx).value().as_ref() != usual {
            self.input.update(cx, |input, cx| input.set_value(usual, window, cx));
        }
    }

    fn word(&self, cx: &App) -> String {
        let typed = self.input.read(cx).value().trim().to_string();
        if typed.is_empty() { self.fallback.to_string() } else { typed }
    }

    fn remember(&self, cx: &mut App) {
        let typed = self.input.read(cx).value().trim().to_string();
        if typed.is_empty() || typed == usual_name(cx) {
            return;
        }
        if !hosts(cx) {
            return kept::keep(NAME, &typed, cx);
        }
        let shown = typed.clone();
        Change::new(move |yoru| yoru.set_profile_name(Some(&typed), None))
            .show::<MyProfile>(move |_, profile| profile.shown = shown.clone())
            .in_line("profile")
            .failing("Couldn't save your name")
            .send(cx);
    }

    fn view(&self, cx: &App) -> impl IntoElement + use<> {
        let too = if hosts(cx) { ", and your name in Yoru" } else { "" };
        let help = format!("How everyone in the room sees you{too}. Left empty, you're {}.", self.fallback);
        field("room-name", &self.input, "Your name").labelled().help(help)
    }
}

fn lead(words: impl Into<SharedString>, look: &Look) -> Div {
    div().body_words().text_color(look.body).child(words.into())
}

fn trouble(words: impl Into<SharedString>, look: &Look) -> Div {
    div()
        .flex()
        .gap(u(8.))
        .body_words()
        .text_color(look.bad)
        .child(icon("circle-alert").size(u(18.)).flex_none().text_color(look.bad))
        .child(div().min_w_0().child(words.into()))
}

fn foot() -> Div {
    div().flex().flex_wrap().justify_end().gap(u(8.))
}

struct Starter {
    desk: Entity<Desk>,
    name: Name,
    focus: FocusHandle,
    setup: Watch<SetupNow>,
    _access: Watch<AccessNow>,
    _profile: Watch<MyProfile>,
    id: u64,
    busy: bool,
    fault: Option<Fault>,
    fetching: bool,
    opened: Option<Opened>,
    copied: bool,
    open: Arc<()>,
    work: Task<()>,
    copying: Task<()>,
}

impl Focusable for Starter {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        if self.blocked(cx).is_some() { self.focus.clone() } else { self.name.input.focus_handle(cx) }
    }
}

pub fn open(desk: &Entity<Desk>, window: &mut Window, cx: &mut App) {
    let title = desk.read(cx).playing.title.clone();
    let title = if title.is_empty() { "Watch together".into() } else { format!("Watch {title} together") };
    let view = cx.new(|cx| Starter::new(desk.clone(), window, cx));
    let id = layers::dialog(title, view.clone(), WIDTH, window, cx);
    view.update(cx, |view, _| view.id = id);
}

impl Starter {
    fn new(desk: Entity<Desk>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (setup, access, profile) = (watch(SetupNow, cx), watch(AccessNow, cx), watch(MyProfile, cx));
        cx.observe_in(profile.slot(), window, |view, _, window, cx| view.name.arrived(window, cx)).detach();
        cx.observe_in(access.slot(), window, |view, _, window, cx| view.name.arrived(window, cx)).detach();
        cx.observe(&desk, |_, _, cx| cx.notify()).detach();
        let name = Name::new("Host", |view: &mut Self| &mut view.name, |view, _, cx| view.start(cx), window, cx);
        Self {
            desk,
            name,
            focus: cx.focus_handle(),
            setup,
            _access: access,
            _profile: profile,
            id: 0,
            busy: false,
            fault: None,
            fetching: false,
            opened: None,
            copied: false,
            open: Arc::default(),
            work: Task::ready(()),
            copying: Task::ready(()),
        }
    }

    fn blocked(&self, cx: &App) -> Option<&'static str> {
        let desk = self.desk.read(cx);
        let elsewhere = store::known(&AccessNow, cx).is_some_and(|access| !access.host);
        match () {
            _ if alone() => Some(ON_A_PHONE),
            _ if desk.playing.local => Some(OWN_FILE),
            _ if desk.playing.away || elsewhere => Some(NOT_HERE),
            _ if desk.moment.length <= 0. => Some(NOT_YET),
            _ => None,
        }
    }

    fn start(&mut self, cx: &mut Context<Self>) {
        if self.busy || self.opened.is_some() || self.blocked(cx).is_some() {
            return;
        }
        let desk = self.desk.read(cx);
        let chosen = Audio::from(desk.prefs(cx).word("audio.prefer"));
        let room = NewRoom {
            anime_id: desk.playing.show,
            episode: desk.playing.episode,
            info_hash: desk.playing.hash.clone(),
            title: desk.playing.title.to_string(),
            position: desk.now(),
            playing: desk.moment.playing,
            name: self.name.word(cx),
            audio: heard(chosen, &desk.tracks).or(Some(Audio::Sub)),
            avatar: String::new(),
        };
        (self.busy, self.fault) = (true, None);
        let open = Arc::downgrade(&self.open);
        self.work = ask(
            cx,
            move |yoru| {
                let avatar = my_face(yoru);
                let opened = yoru.open_room(&NewRoom { avatar, ..room })?;
                let base = yoru.base().to_string();
                if open.strong_count() == 0
                    && let Some(link) = RoomLink::read(&opened.link)
                {
                    let _ = RoomLink { base: base.clone(), ..link }.act(&opened.seat(), &Act::Leave);
                }
                Ok((base, opened))
            },
            Self::answered,
        );
        cx.notify();
    }

    fn answered(&mut self, reply: Reply<(String, Opened)>, cx: &mut Context<Self>) {
        self.busy = false;
        cx.notify();
        let (base, opened) = match reply {
            Ok(got) => got,
            Err(fault) => {
                self.fetching = fault.details.needs == TUNNEL;
                self.fault = Some(fault);
                return;
            }
        };
        self.name.remember(cx);
        let Some(link) = RoomLink::read(&opened.link) else { return };
        let link = RoomLink { base, ..link };
        room::session(cx).update(cx, |session, cx| session.sit(link, opened.seat(), cx));
        copy(opened.link.clone(), cx);
        if opened.home_only {
            undo::say(AT_HOME, cx);
        }
        self.opened = Some(opened);
        self.say_copied(cx);
    }

    fn say_copied(&mut self, cx: &mut Context<Self>) {
        self.copied = true;
        self.copying = cx.spawn(async move |view, cx| {
            cx.background_executor().timer(COPIED_FOR).await;
            view.update(cx, |view, cx| {
                view.copied = false;
                cx.notify();
            })
            .ok();
        });
        cx.notify();
    }

    fn install(&mut self, cx: &mut Context<Self>) {
        let again = cx.weak_entity();
        Change::new(|yoru| yoru.install(TUNNEL))
            .in_line("setup")
            .failing("The download didn't start")
            .then(move |_, cx| {
                again.update(cx, |view, cx| view.setup.again(cx)).ok();
            })
            .send(cx);
    }

    fn close(&self, window: &mut Window, cx: &mut Context<Self>) {
        let id = self.id;
        window.defer(cx, move |window, cx| {
            layers::close_one(id, window, cx);
        });
    }

    fn tunnel(&self, look: &Look, cx: &mut Context<Self>) -> Option<Div> {
        if !self.fetching {
            return None;
        }
        let setup = self.setup.data(cx);
        let part = setup.as_ref().and_then(|setup| setup.progress.iter().find(|part| part.component == TUNNEL));
        let known = setup.as_ref().and_then(|setup| setup.components.iter().find(|part| part.name == TUNNEL));
        let ready = known.is_some_and(|part| part.present);
        let stage = part.map(|part| part.stage);
        let percent = part.filter(|part| part.total > 0).map_or(0, |part| part.bytes * 100 / part.total);
        let size = known.map(|part| part.size.trim().to_string()).filter(|size| !size.is_empty());
        let failed = stage == Some(InstallStage::Failed);
        let running = stage.is_some() && !failed && stage != Some(InstallStage::Done);
        let words = match () {
            _ if running => format!("Downloading {percent}%"),
            _ if failed => "Download failed. Try again".into(),
            _ => size.map_or("Download".into(), |size| format!("Download ({size})")),
        };
        Some(div().flex().items_center().map(|row| {
            match ready {
                true => row
                    .gap(u(8.))
                    .child(icon("circle-check").size(u(18.)).text_color(look.good))
                    .child(div().body_words().text_color(look.good).child("Ready: start the room")),
                false => row.child(
                    button("room-tunnel", words)
                        .icon("download")
                        .busy(running)
                        .on_click(cx.listener(|view, _, _, cx| view.install(cx))),
                ),
            }
        }))
    }

    fn done(&self, opened: &Opened, look: &Look, cx: &mut Context<Self>) -> Div {
        let (link, shared) = (opened.link.clone(), opened.link.clone());
        let copy_it = cx.listener(move |view, _: &gpui::ClickEvent, _, cx| {
            copy(link.clone(), cx);
            view.say_copied(cx);
        });
        div()
            .flex()
            .flex_col()
            .gap(u(16.))
            .child(lead("The room is open. The link is copied, ready to send.", look))
            .child(
                div()
                    .p(u(12.))
                    .rounded(u(8.))
                    .bg(look.card)
                    .border_1()
                    .border_color(look.line)
                    .section_words()
                    .text_color(look.text)
                    .child(opened.link.clone()),
            )
            .child(div().small_words().text_color(look.muted).child(ANYONE))
            .when(opened.home_only, |all| all.child(div().small_words().text_color(look.wait).child(AT_HOME)))
            .child(
                foot()
                    .child(
                        button("room-copy", if self.copied { "Copied" } else { "Copy link" })
                            .icon(if self.copied { "check" } else { "copy" })
                            .on_click(copy_it),
                    )
                    .when(shell::get().is_some(), |foot| {
                        foot.child(
                            button("room-share", "Share link")
                                .icon("share-2")
                                .on_click(move |_, _, _| shell::share(&shared, "Watch together")),
                        )
                    })
                    .child(
                        button("room-done", "Done")
                            .main()
                            .on_click(cx.listener(|view, _, window, cx| view.close(window, cx))),
                    ),
            )
    }
}

impl Render for Starter {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = look::of(cx).clone();
        if let Some(opened) = self.opened.clone() {
            return self.done(&opened, &look, cx);
        }
        let blocked = self.blocked(cx);
        let own_file = blocked == Some(OWN_FILE);
        let fault = self.fault.as_ref().map(|fault| trouble(fault.words.clone(), &look));
        let close = cx.listener(|view, _: &gpui::ClickEvent, window, cx| view.close(window, cx));
        let all = div().flex().flex_col().gap(u(16.)).child(lead(ABOUT_HOST, &look));
        if let Some(why) = blocked {
            let release = cx.listener(|view, _: &gpui::ClickEvent, window, cx| {
                view.close(window, cx);
                view.desk.update(cx, |desk, cx| desk.asked(super::Do::ChooseRelease, cx));
            });
            let off = self.desk.read(cx).cannot.release.clone();
            return all.child(trouble(why, &look)).child(
                foot()
                    .child(button("room-cancel", "Close").focus(&self.focus).on_click(close))
                    .when(own_file, |foot| {
                        foot.child(button("room-release", "Choose release").main().off(off).on_click(release))
                    }),
            );
        }
        let tunnel = self.tunnel(&look, cx);
        all.child(self.name.view(cx)).children(fault).children(tunnel).child(
            foot().child(button("room-cancel", "Cancel").plain().on_click(close)).child(
                button("room-open", if self.busy { "Opening…" } else { "Open room" })
                    .main()
                    .busy(self.busy)
                    .on_click(cx.listener(|view, _, _, cx| view.start(cx))),
            ),
        )
    }
}

enum Found {
    Looking,
    Here(Box<Room>),
    Lost(Fault),
}

struct Joiner {
    link: RoomLink,
    name: Name,
    focus: FocusHandle,
    _access: Watch<AccessNow>,
    _profile: Watch<MyProfile>,
    card: Option<Watch<ShowCard>>,
    id: u64,
    found: Found,
    busy: bool,
    fault: Option<Fault>,
    work: Task<()>,
}

impl Focusable for Joiner {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

pub fn join(link: RoomLink, window: &mut Window, cx: &mut App) {
    let session = room::session(cx);
    let same = session.read(cx).link().is_some_and(|now| *now == link || now.same_room(&link));
    let stays = session.read(cx).link() == Some(&link) || session.read(cx).inside();
    if same
        && stays
        && let Some(room) = session.read(cx).room().cloned()
    {
        session.update(cx, |session, cx| session.follow(link.clone(), cx));
        let link = session.read(cx).link().cloned().unwrap_or(link);
        return nav::play(place_of(&link, &room), window, cx);
    }
    let view = cx.new(|cx| Joiner::new(link, window, cx));
    let id = layers::dialog("Watch together", view.clone(), WIDTH, window, cx);
    view.update(cx, |view, _| view.id = id);
}

pub fn place(session: &Session) -> Option<Place> {
    Some(place_of(session.link()?, session.room()?))
}

fn place_of(link: &RoomLink, room: &Room) -> Place {
    let release = room.state.info_hash.clone();
    Place { release, room: Some(link.clone()), ..Place::new(room.state.anime_id, room.state.episode) }
}

type Joined = (Seat, bool);

fn take_seat(link: &RoomLink, name: &str, face: Option<&Client>) -> Reply<Joined> {
    link.join(name, &face.map(my_face).unwrap_or_default())
}

pub fn join_again(link: RoomLink, chat: WeakEntity<Chat>, cx: &mut App) {
    let yoru = store::here(cx).read(cx).yoru().clone();
    let name = usual_name(cx);
    let name = if name.is_empty() { "Friend".to_string() } else { name };
    let own = own_face(&name, cx);
    let at = link.clone();
    let done = cx.background_spawn(async move { take_seat(&at, &name, own.then_some(&yoru)) });
    cx.spawn(async move |cx| {
        let reply = done.await;
        cx.update(|cx| {
            match reply {
                Ok((seat, _)) => room::session(cx).update(cx, |session, cx| session.sit(link, seat, cx)),
                Err(fault) => {
                    undo::warn(fault.words, None, cx);
                }
            }
            chat.update(cx, |chat, cx| chat.asked_again(cx)).ok();
        });
    })
    .detach();
}

fn own_face(name: &str, cx: &App) -> bool {
    hosts(cx) || store::known(&MyProfile, cx).is_some_and(|profile| profile.shown == name)
}

impl Joiner {
    fn new(link: RoomLink, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (access, profile) = (watch(AccessNow, cx), watch(MyProfile, cx));
        cx.observe_in(profile.slot(), window, |view, _, window, cx| view.name.arrived(window, cx)).detach();
        cx.observe_in(access.slot(), window, |view, _, window, cx| view.name.arrived(window, cx)).detach();
        let join = |view: &mut Self, window: &mut Window, cx: &mut Context<Self>| view.join(window, cx);
        let name = Name::new("Friend", |view: &mut Self| &mut view.name, join, window, cx);
        let mut view = Self {
            link,
            name,
            focus: cx.focus_handle(),
            _access: access,
            _profile: profile,
            card: None,
            id: 0,
            found: Found::Looking,
            busy: false,
            fault: None,
            work: Task::ready(()),
        };
        view.search(window, cx);
        view
    }

    fn search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.found = Found::Looking;
        let (link, own) = (self.link.clone(), window.window_handle());
        self.work = away(
            cx,
            move || link.find(),
            move |_, reply, cx| {
                let view = cx.weak_entity();
                cx.defer(move |cx| {
                    own.update(cx, |_, window, cx| view.update(cx, |view, cx| view.found(reply, window, cx)).ok()).ok();
                });
            },
        );
        cx.notify();
    }

    fn found(&mut self, reply: Reply<Room>, window: &mut Window, cx: &mut Context<Self>) {
        cx.notify();
        let room = match reply {
            Ok(room) => room,
            Err(fault) => {
                self.found = Found::Lost(fault);
                return;
            }
        };
        self.card = Some(watch(ShowCard(room.state.anime_id), cx));
        let seat = room::saved_seat(&self.link, cx);
        self.found = Found::Here(Box::new(room));
        match seat {
            Some(seat) => self.sit(seat, window, cx),
            None => self.name.input.update(cx, |input, cx| input.focus(window, cx)),
        }
    }

    fn sit(&mut self, seat: Seat, window: &mut Window, cx: &mut Context<Self>) {
        let Found::Here(room) = &self.found else { return };
        let watch = place_of(&self.link, room);
        let link = self.link.clone();
        room::session(cx).update(cx, |session, cx| session.sit(link, seat, cx));
        self.close(window, cx);
        window.defer(cx, move |window, cx| nav::play(watch, window, cx));
    }

    fn join(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy || !matches!(self.found, Found::Here(_)) {
            return;
        }
        (self.busy, self.fault) = (true, None);
        let (link, name, own) = (self.link.clone(), self.name.word(cx), window.window_handle());
        let mine = own_face(&name, cx);
        self.work = ask(
            cx,
            move |yoru| take_seat(&link, &name, mine.then_some(yoru)),
            move |_, reply, cx| {
                let view = cx.weak_entity();
                cx.defer(move |cx| {
                    own.update(cx, |_, window, cx| view.update(cx, |view, cx| view.joined(reply, window, cx)).ok())
                        .ok();
                });
            },
        );
        cx.notify();
    }

    fn joined(&mut self, reply: Reply<Joined>, window: &mut Window, cx: &mut Context<Self>) {
        self.busy = false;
        match reply {
            Ok((seat, _)) => {
                self.name.remember(cx);
                self.sit(seat, window, cx);
            }
            Err(fault) => self.fault = Some(fault),
        }
        cx.notify();
    }

    fn close(&self, window: &mut Window, cx: &mut Context<Self>) {
        let id = self.id;
        window.defer(cx, move |window, cx| {
            layers::close_one(id, window, cx);
        });
    }

    fn about(&self, room: &Room, look: &Look, cx: &App) -> Div {
        let card = self.card.as_ref().and_then(|card| card.data(cx));
        let cover = card.as_ref().and_then(|card| card.cover.clone());
        let title = if room.title.is_empty() { "this show".to_string() } else { room.title.clone() };
        let faces = room.members.iter().filter(|member| member.connected).take(5);
        let faces: Vec<_> = faces.map(|member| (member.name.clone(), self.link.avatar_link(member))).collect();
        let names = faces_of(&room.members);
        div()
            .flex()
            .gap(u(16.))
            .child(
                div()
                    .flex_none()
                    .w(u(80.))
                    .h(u(116.))
                    .rounded(u(8.))
                    .overflow_hidden()
                    .bg(look.control)
                    .child(picture(cover.map(SharedString::from)).size_full().missing(|_, _| div())),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .gap(u(6.))
                    .child(div().section_words().text_color(look.text).child(title))
                    .child(div().body_words().text_color(look.body).child(format!("Episode {}", room.state.episode)))
                    .child(div().flex().children(faces.into_iter().map(|(name, url)| {
                        div().pr(u(4.)).child(faces::avatar(&name, url.map(SharedString::from), 28., look))
                    })))
                    .child(div().small_words().text_color(look.muted).child(names)),
            )
    }
}

impl Render for Joiner {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = look::of(cx).clone();
        let close = cx.listener(|view, _: &gpui::ClickEvent, window, cx| view.close(window, cx));
        let cancel = button("room-cancel", "Cancel").plain().focus(&self.focus).on_click(close);
        let all = div().flex().flex_col().gap(u(16.));
        match &self.found {
            Found::Looking => all.child(lead("Looking for the room…", &look)).child(foot().child(cancel)),
            Found::Lost(fault) => all.child(trouble(fault.words.clone(), &look)).child(
                foot().child(cancel).child(
                    button("room-again", "Try again")
                        .main()
                        .on_click(cx.listener(|view, _, window, cx| view.search(window, cx))),
                ),
            ),
            Found::Here(room) => all
                .child(self.about(room, &look, cx))
                .child(lead(ABOUT_GUEST, &look))
                .child(self.name.view(cx))
                .children(self.fault.as_ref().map(|fault| trouble(fault.words.clone(), &look)))
                .child(
                    foot().child(cancel).child(
                        button("room-join", if self.busy { "Joining…" } else { "Join" })
                            .main()
                            .busy(self.busy)
                            .on_click(cx.listener(|view, _, window, cx| view.join(window, cx))),
                    ),
                ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_stay_as_long_as_a_room_takes() {
        assert_eq!(shortened("Mia"), "Mia");
        assert_eq!(shortened(&"a".repeat(40)).len(), 32);
        assert_eq!(shortened(&"🔥".repeat(20)).chars().count(), 16);
    }

    #[test]
    fn a_face_goes_along_only_in_a_form_rooms_take() {
        assert_eq!(data_url("image/png", b"Man").as_deref(), Some("data:image/png;base64,TWFu"));
        assert_eq!(data_url("image/jpeg; q", b"Ma").as_deref(), Some("data:image/jpeg;base64,TWE="));
        assert_eq!(data_url("image/webp", b"M").as_deref(), Some("data:image/webp;base64,TQ=="));
        assert_eq!(data_url("image/gif", b"Man"), None);
        assert_eq!(data_url("image/png", &vec![1; LARGEST_FACE + 1]), None);
    }
}
