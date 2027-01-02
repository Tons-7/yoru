use std::cell::Cell;
use std::rc::Rc;

use gpui::prelude::*;
use gpui::{
    AnyElement, App, Bounds, Context, ElementId, Entity, Focusable as _, Global, Pixels, Role, Subscription, Window,
    canvas, div,
};
use gpui_kit::TestSupportExt as _;
use gpui_kit::component::input::{InputEvent, InputState};

use super::act;
use super::bits::{Below, answer, copy, ear, gone, input, line, silent, small, stack, typed, write};
use super::face::took;
use super::facts::Ground;
use super::own;
use crate::look::{self, Words, u};
use crate::parts::button::{button, icon_button};
use crate::parts::controls::{field, segments};
use crate::parts::layers::{self, At};
use crate::parts::menu::Item;
use crate::parts::settle::{Beneath as _, folds, under};
use crate::parts::{on_phone, ring};
use crate::server::live::Stale;
use crate::server::settings::{Account, Favourites, NameFrom, SyncMode, Synced, Tracker};
use crate::state::fetching::AccountList;
use crate::state::store::{self, Change};

const NAME: &str = "profile-name";
const LONGEST_NAME: usize = 32;
const HERE: &str = "Changed on the computer Yoru runs on.";
const WAITING: &str = "Press Allow on the AniList page that opened.";
const NO_CODE: &str = "No AniList code is copied yet. Copy the whole code AniList shows, then press this again.";

pub struct NameCards {
    ground: Entity<Ground>,
    input: Entity<InputState>,
    kept: String,
    sent: String,
    picked: bool,
    _ears: [Subscription; 2],
}

fn connected(accounts: Option<&[Account]>, tracker: Tracker) -> Option<String> {
    let mut all = accounts.into_iter().flatten();
    let found = all.find(|account| account.provider == tracker && account.connected && !account.user.is_empty());
    found.map(|account| account.user.clone())
}

fn name_from(chosen: NameFrom, anilist: bool, mal: bool) -> NameFrom {
    match chosen {
        NameFrom::MyAnimeList if mal => NameFrom::MyAnimeList,
        NameFrom::AniList | NameFrom::MyAnimeList if anilist => NameFrom::AniList,
        NameFrom::AniList | NameFrom::MyAnimeList if mal => NameFrom::MyAnimeList,
        _ => NameFrom::Own,
    }
}

fn send_name(name: Option<String>, from: Option<NameFrom>, cx: &mut App) {
    act::ask_yoru(NAME, move |yoru| yoru.set_profile_name(name.as_deref(), from), took, cx);
}

impl NameCards {
    pub fn new(ground: &Entity<Ground>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = input("Type it here", "", window, cx);
        input.update(cx, |input, cx| {
            input.set_validator(|text: &str, _: &mut App| text.chars().count() <= LONGEST_NAME, cx);
        });
        let typing = cx.subscribe(&input, |cards: &mut Self, _, event: &InputEvent, cx| match event {
            InputEvent::PressEnter { .. } | InputEvent::Blur => cards.save(cx),
            InputEvent::Focus => {
                cards.picked = true;
                cx.notify();
            }
            InputEvent::Change => cx.notify(),
        });
        let heard = cx.observe_in(ground, window, |cards, _, window, cx| cards.heard(window, cx));
        cx.on_release(|cards, cx| cards.save(cx)).detach();
        let (ground, _ears) = (ground.clone(), [typing, heard]);
        let mut cards = Self { ground, input, kept: String::new(), sent: String::new(), picked: false, _ears };
        cards.heard(window, cx);
        cards
    }

    fn heard(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let profile = self.ground.read(cx).profile.as_ref().and_then(|profile| profile.data(cx));
        let unsaved = own::busy(NAME, cx) || own::fault(NAME, cx).is_some();
        if let Some(profile) = profile.filter(|profile| !unsaved && profile.name != self.kept) {
            self.kept = profile.name.clone();
            if !self.input.focus_handle(cx).is_focused(window) {
                write(&self.input, self.kept.clone(), window, cx);
            }
        }
        cx.notify();
    }

    fn save(&mut self, cx: &mut App) {
        self.picked = false;
        let name = typed(&self.input, cx);
        let last = if own::busy(NAME, cx) { &self.sent } else { &self.kept };
        if name == *last {
            return;
        }
        self.sent = name.clone();
        let from = (!name.is_empty()).then_some(NameFrom::Own);
        send_name(Some(name), from, cx);
    }
}

impl Render for NameCards {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = look::of(cx).clone();
        let ground = self.ground.read(cx);
        let accounts = ground.accounts.as_ref().and_then(|accounts| accounts.data(cx));
        let user = |tracker| connected(accounts.as_deref().map(Vec::as_slice), tracker);
        let (anilist, mal) = (user(Tracker::AniList), user(Tracker::MyAnimeList));
        let profile = ground.profile.as_ref().and_then(|profile| profile.data(cx));
        let chosen = profile.map_or(NameFrom::AniList, |profile| profile.name_from);
        let from = name_from(chosen, anilist.is_some(), mal.is_some());
        let off = gone(cx).or_else(|| (!ground.host(cx)).then(|| HERE.into()));
        let own_name = self.picked || from == NameFrom::Own;
        let card = |id: &'static str, title: &'static str, on: bool, off: bool| {
            let ring = ring(&look);
            div()
                .id(id)
                .role(Role::RadioButton)
                .aria_label(title)
                .aria_toggled(on.into())
                .flex_1()
                .min_w(u(200.))
                .min_h(u(72.))
                .px(u(14.))
                .py(u(8.))
                .flex()
                .items_center()
                .gap(u(12.))
                .rounded(u(12.))
                .border_1()
                .border_color(if on { look.accent } else { look.line })
                .bg(if on { look.tint } else { look.float })
                .when(!off, |all| all.tab_index(0).cursor_pointer())
                .when(off, |all| all.aria_disabled(true))
                .focus_visible(move |all| all.shadow(ring))
                .child(
                    div()
                        .flex_none()
                        .size(u(18.))
                        .rounded_full()
                        .border_2()
                        .border_color(if on { look.accent_text } else { look.edge })
                        .flex()
                        .items_center()
                        .justify_center()
                        .when(on, |all| all.child(div().size(u(8.)).rounded_full().bg(look.accent_text))),
                )
        };
        let site = |id, title, site: &str, name: Option<String>, value: NameFrom| {
            let on = from == value && !self.picked;
            let still = off.is_some() || name.is_none();
            let words = name.clone().unwrap_or_else(|| format!("Connect {site} first"));
            card(id, title, on, still)
                .aria_description(words.clone())
                .when(!still, |all| all.on_click(move |_, _, cx| send_name(None, Some(value), cx)))
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .child(
                            div()
                                .label_words()
                                .text_color(if name.is_some() { look.text } else { look.muted })
                                .child(title),
                        )
                        .child(
                            div()
                                .small_words()
                                .text_color(look.muted)
                                .when(name.is_some(), |all| all.truncate())
                                .child(words),
                        ),
                )
                .test_support()
        };
        let write_own = cx.listener(|cards: &mut Self, _: &gpui::ClickEvent, window, cx| {
            if !typed(&cards.input, cx).is_empty() {
                send_name(None, Some(NameFrom::Own), cx);
            }
            cards.picked = true;
            cards.input.update(cx, |input, cx| input.focus(window, cx));
            cx.notify();
        });
        let mine = card("name-own", "A name of my own", own_name, off.is_some())
            .when(off.is_none(), |all| all.on_click(write_own))
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .child(div().label_words().text_color(look.text).child("A name of my own"))
                    .child(field("name-typed", &self.input, "My own name").off(off.clone())),
            )
            .test_support();
        stack()
            .child(
                div()
                    .id("name-cards")
                    .role(Role::RadioGroup)
                    .aria_label("Name to use")
                    .w_full()
                    .flex()
                    .flex_wrap()
                    .gap(u(10.))
                    .child(site("name-anilist", "My AniList name", "AniList", anilist, NameFrom::AniList))
                    .child(site("name-mal", "My MyAnimeList name", "MyAnimeList", mal, NameFrom::MyAnimeList))
                    .child(mine),
            )
            .beneath(under("answer", 8., answer(NAME, cx)))
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Open {
    Nothing,
    Keys,
    Code,
    Waiting,
}

struct Answered;

impl Global for Answered {}

pub fn sign_in_answered(cx: &mut App) {
    cx.set_global(Answered);
}

pub struct Trackers {
    ground: Entity<Ground>,
    tracker: Tracker,
    id: &'static str,
    open: Open,
    aside: Cell<bool>,
    client: Entity<InputState>,
    secret: Entity<InputState>,
    code: Entity<InputState>,
    _ears: Vec<Subscription>,
}

fn favourites_words(got: &Favourites) -> String {
    let rest = if got.unmatched > 0 { format!(", {} not in the catalogue", got.unmatched) } else { String::new() };
    format!("{} favourited of {} on MyAnimeList{rest}.", got.favourited, got.found)
}

fn again(ground: &gpui::WeakEntity<Ground>, cx: &mut App) {
    let _ = ground.update(cx, |ground, cx| {
        if let Some(accounts) = &ground.accounts {
            accounts.again(cx);
        }
        if let Some(profile) = &ground.profile {
            profile.again(cx);
        }
    });
}

impl Trackers {
    pub fn new(ground: &Entity<Ground>, tracker: Tracker, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let client = input("12345", "", window, cx);
        let secret = input("", "", window, cx);
        let code = input("", "", window, cx);
        for hidden in [&secret, &code] {
            hidden.update(cx, |input, cx| input.set_masked(true, window, cx));
        }
        let signed_in = cx.observe(ground, |card: &mut Self, _, cx| {
            if card.account(cx).is_some_and(|account| account.connected && !account.reconnect) {
                card.stop_waiting();
            }
            cx.notify();
        });
        let answered = cx.observe_global::<Answered>(|card: &mut Self, cx| {
            card.stop_waiting();
            cx.notify();
        });
        let mut ears = vec![signed_in, answered];
        for field in [&client, &secret, &code] {
            ears.push(cx.subscribe_in(
                field,
                window,
                |card: &mut Self, _, event: &InputEvent, window, cx| match event {
                    InputEvent::PressEnter { .. } => card.enter(window, cx),
                    InputEvent::Change => cx.notify(),
                    _ => {}
                },
            ));
        }
        let id = if tracker == Tracker::AniList { "anilist" } else { "mal" };
        let (ground, open, aside) = (ground.clone(), Open::Nothing, Cell::new(false));
        Self { ground, tracker, id, open, aside, client, secret, code, _ears: ears }
    }

    fn stop_waiting(&mut self) {
        if self.open == Open::Waiting {
            self.open = Open::Nothing;
        }
    }

    fn account(&self, cx: &App) -> Option<Account> {
        let accounts = self.ground.read(cx).accounts.as_ref()?.data(cx)?;
        accounts.iter().find(|account| account.provider == self.tracker).cloned()
    }

    fn part(&self, at: usize) -> ElementId {
        (self.id, at).into()
    }

    fn enter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.open {
            Open::Keys => self.save_keys(window, cx),
            Open::Code => self.send_code(cx),
            Open::Waiting | Open::Nothing => {}
        }
    }

    fn turn(&mut self, open: Open, window: &mut Window, cx: &mut Context<Self>) {
        self.open = open;
        own::done(self.id, cx);
        let client = self.account(cx).map(|account| account.client_id).unwrap_or_default();
        write(&self.client, client, window, cx);
        write(&self.secret, "", window, cx);
        write(&self.code, "", window, cx);
        let first = match open {
            Open::Keys => Some(&self.client),
            Open::Code if !on_phone() => Some(&self.code),
            Open::Code | Open::Waiting | Open::Nothing => None,
        };
        if let Some(first) = first {
            first.update(cx, |input, cx| input.focus(window, cx));
        }
        cx.notify();
    }

    fn save_keys(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        let Some(account) = self.account(cx) else { return };
        let (tracker, id, secret) = (self.tracker, typed(&self.client, cx), typed(&self.secret, cx));
        if own::busy(self.id, cx) || id.is_empty() && !account.own_keys {
            return;
        }
        let secret = (!secret.is_empty() || !account.has_secret).then_some(secret);
        let (view, ground) = (cx.weak_entity(), self.ground.downgrade());
        act::ask_yoru(
            self.id,
            move |yoru| yoru.set_account_keys(tracker, &id, secret.as_deref()),
            move |accounts, cx| {
                let accounts = accounts.clone();
                if !accounts.is_empty() {
                    store::amend::<AccountList>(move |_, now| *now = accounts.clone(), cx);
                }
                let _ = view.update(cx, |card, cx| {
                    card.open = Open::Nothing;
                    cx.notify();
                });
                again(&ground, cx);
            },
            cx,
        );
    }

    fn send_code(&mut self, cx: &mut Context<Self>) {
        let code = typed(&self.code, cx);
        if !code.is_empty() {
            self.sign_in(code, cx);
        }
    }

    fn paste_code(&mut self, cx: &mut Context<Self>) {
        let held = cx.read_from_clipboard().and_then(|item| item.text()).unwrap_or_default();
        match code_in(&held) {
            Some(code) => self.sign_in(code, cx),
            None => own::blame(self.id, NO_CODE, cx),
        }
    }

    fn sign_in(&mut self, code: String, cx: &mut Context<Self>) {
        if own::busy(self.id, cx) {
            return;
        }
        let (view, ground) = (cx.weak_entity(), self.ground.downgrade());
        act::ask_yoru(
            self.id,
            move |yoru| yoru.sign_in_with_code(&code),
            move |_, cx| {
                let _ = view.update(cx, |card, cx| {
                    card.open = Open::Nothing;
                    cx.notify();
                });
                again(&ground, cx);
            },
            cx,
        );
    }

    fn sign_out(&self, name: &str, window: &mut Window, cx: &mut App) {
        let words = format!(
            "Forgets the account on {}. Watch history stays. The authorisation remains on your {name} account until \
             you remove it there.",
            crate::here::where_yoru_runs()
        );
        let (id, tracker, ground) = (self.id, self.tracker, self.ground.downgrade());
        let run = move |_: &mut Window, cx: &mut App| {
            let ground = ground.clone();
            act::ask_yoru(id, move |yoru| yoru.sign_out(tracker), move |_, cx| again(&ground, cx), cx);
        };
        act::sure("Disconnect this account?", words, "Disconnect", run, window, cx);
    }

    fn favourites(&self, cx: &mut App) {
        let id = self.id;
        let change = Change::new(|yoru| yoru.import_mal_favourites()).makes_old(Stale::after_list_change());
        act::send(id, change, move |got, cx| own::tell(id, favourites_words(got), cx), cx);
    }

    fn keys(&self, account: &Account, busy: bool, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let look = look::of(cx);
        let register = account.register.clone();
        let empty = typed(&self.client, cx).is_empty() && !account.own_keys;
        let off = gone(cx).or_else(|| empty.then(|| "Type the Client ID first".into()));
        let secret = if account.secret_required { "Client secret" } else { "Client secret (optional)" };
        stack()
            .gap(u(12.))
            .child(small("Create an API client there, then paste its keys here. Give it this redirect URL:", cx))
            .child(
                line()
                    .child(
                        div()
                            .flex_1()
                            .min_w(u(200.))
                            .body_words()
                            .text_color(look.text)
                            .child(account.redirect.clone()),
                    )
                    .child(copy(self.part(1), "Copy", account.redirect.clone()))
                    .child(
                        button(self.part(2), register.replace("https://", ""))
                            .plain()
                            .after("external-link")
                            .on_click(move |_, _, cx| cx.open_url(&register)),
                    ),
            )
            .when(account.own_keys, |all| {
                all.child(small("To go back to Yoru's own sign-in, empty the Client ID and save.", cx))
            })
            .child(field(self.part(3), &self.client, "Client ID").labelled())
            .child(field(self.part(4), &self.secret, secret).labelled().help(if account.has_secret {
                "Saved. Leave blank to keep"
            } else {
                ""
            }))
            .child(
                line().child(
                    button(self.part(5), if busy { "Saving…" } else { "Save" })
                        .main()
                        .busy(busy)
                        .off(off)
                        .on_click(cx.listener(|card, _, window, cx| card.save_keys(window, cx))),
                ),
            )
    }

    fn paste(&self, busy: bool, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let empty = typed(&self.code, cx).is_empty();
        stack()
            .gap(u(12.))
            .child(small("Approve Yoru on the AniList page that opened and copy the code it shows.", cx))
            .child(field(self.part(6), &self.code, "Code from AniList").labelled())
            .child(
                line()
                    .child(button(self.part(7), code_words(busy, empty)).main().busy(busy).off(gone(cx)).on_click(
                        cx.listener(move |card, _, _, cx| if empty { card.paste_code(cx) } else { card.send_code(cx) }),
                    ))
                    .child(button(self.part(8), "Cancel").plain().on_click(cx.listener(|card, _, window, cx| {
                        let yoru = store::here(cx).read(cx).yoru().clone();
                        cx.background_spawn(async move { drop(yoru.forget_sign_in()) }).detach();
                        card.turn(Open::Nothing, window, cx);
                    }))),
            )
    }
}

fn keys_words(configured: bool, quick: bool) -> &'static str {
    match (configured, quick) {
        (true, _) => "Edit keys",
        (_, true) => "Use my own client",
        _ => "Add keys",
    }
}

fn code_words(busy: bool, empty: bool) -> &'static str {
    match (busy, empty) {
        (true, _) => "Connecting…",
        (_, true) => "Paste and connect",
        _ => "Connect",
    }
}

fn code_in(held: &str) -> Option<String> {
    let held = held.trim();
    let code = held.split_once("access_token=").map_or(held, |(_, rest)| rest.split('&').next().unwrap_or_default());
    let letters = |part: &str| {
        !part.is_empty() && part.bytes().all(|letter| letter.is_ascii_alphanumeric() || b"-_".contains(&letter))
    };
    let parts = code.split('.').collect::<Vec<_>>();
    (parts.len() == 3 && code.starts_with("ey") && parts.into_iter().all(letters)).then(|| code.to_string())
}

fn signs_in_quickly(account: &Account) -> bool {
    !account.configured && !account.token_url.is_empty()
}

impl Trackers {
    pub fn beside(card: &Entity<Self>, cx: &App) -> Option<AnyElement> {
        let own = card.read(cx);
        own.aside.set(true);
        own.buttons(card, cx)
    }

    fn connect(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(account) = self.account(cx) else { return };
        if signs_in_quickly(&account) && !account.straight {
            return self.ask_for_a_code(window, cx);
        }
        let link = store::here(cx).read(cx).yoru().sign_in_link(self.tracker);
        cx.open_url(&link);
        if signs_in_quickly(&account) {
            self.turn(Open::Waiting, window, cx);
        }
    }

    fn ask_for_a_code(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(account) = self.account(cx) else { return };
        cx.open_url(&account.token_url);
        self.turn(Open::Code, window, cx);
    }

    fn wait(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        line().child(div().flex_1().min_w(u(180.)).child(small(WAITING, cx))).child(
            button(self.part(15), "Use a code")
                .plain()
                .off(gone(cx))
                .on_click(cx.listener(|card, _, window, cx| card.ask_for_a_code(window, cx))),
        )
    }

    fn more(&self, account: &Account, card: &Entity<Self>) -> impl IntoElement + use<> {
        let place = Rc::new(Cell::new(Bounds::<Pixels>::default()));
        let measured = place.clone();
        let (name, quick, configured) = (account.name.clone(), signs_in_quickly(account), account.configured);
        let (title, card, again) = (name.clone(), card.clone(), !account.reconnect && (configured || quick));
        let open = move |_: &gpui::ClickEvent, window: &mut Window, cx: &mut App| {
            let (first, second, third, name) = (card.clone(), card.clone(), card.clone(), name.clone());
            let connect = Item::run("Reconnect", move |window, cx| {
                first.update(cx, |card, cx| card.connect(window, cx));
            });
            let keys = Item::run(keys_words(configured, quick), move |window, cx| {
                second.update(cx, |card, cx| card.turn(Open::Keys, window, cx));
            });
            let out = Item::run("Disconnect", move |window, cx| {
                third.update(cx, |card, cx| {
                    card.open = Open::Nothing;
                    card.sign_out(&name, window, cx);
                });
            });
            let mut items = Vec::new();
            if again {
                items.push(connect.icon("external-link"));
            }
            items.extend([keys.icon("key-round"), Item::line(), out.icon("log-out").red()]);
            layers::menu(title.clone(), items, At::UnderRight(place.get()), window, cx);
        };
        div()
            .relative()
            .flex_none()
            .child(canvas(move |bounds, _, _| measured.set(bounds), |_, _, _, _| {}).absolute().size_full())
            .child(
                icon_button(self.part(14), "ellipsis", format!("More for {}", account.name))
                    .opens(false)
                    .on_click(open),
            )
    }

    fn buttons(&self, card: &Entity<Self>, cx: &App) -> Option<AnyElement> {
        let account = self.account(cx)?;
        let host = self.ground.read(cx).host(cx);
        let (busy, off) = (own::busy(self.id, cx), gone(cx));
        let quick = signs_in_quickly(&account);
        let turn = |to: Open| {
            let card = card.clone();
            move |_: &gpui::ClickEvent, window: &mut Window, cx: &mut App| {
                card.update(cx, |card, cx| card.turn(to, window, cx));
            }
        };
        if self.open == Open::Keys && host {
            let cancel = button(self.part(11), "Cancel").opens(true).on_click(turn(Open::Nothing));
            return Some(cancel.into_any_element());
        }
        let copies = self.tracker == Tracker::MyAnimeList && account.connected;
        let connects = host && (account.configured || quick) && (!account.connected || account.reconnect);
        let import = copies.then(|| {
            let card = card.clone();
            let import = button(self.part(12), "Import favourites").busy(busy).off(off.clone());
            import.on_click(move |_, _, cx| card.update(cx, |card, cx| card.favourites(cx)))
        });
        let keys = (host && !account.connected).then(|| {
            let keys = button(self.part(11), keys_words(account.configured, quick)).opens(false).off(off.clone());
            let keys = if connects { keys.plain() } else { keys };
            keys.on_click(turn(Open::Keys))
        });
        let connect = connects.then(|| {
            let card = card.clone();
            let named = if account.connected { "Reconnect" } else { "Connect" };
            let connect = button(self.part(10), named).main().after("external-link").off(off.clone());
            connect.on_click(move |_, window, cx| card.update(cx, |card, cx| card.connect(window, cx)))
        });
        let more = (host && account.connected && off.is_none()).then(|| self.more(&account, card));
        if import.is_none() && keys.is_none() && connect.is_none() && more.is_none() {
            return None;
        }
        let all = line().w_auto().children(import).children(keys).children(connect).children(more);
        Some(all.into_any_element())
    }
}

impl Trackers {
    fn opened(&self, account: &Account, cx: &App) -> Open {
        let host = self.ground.read(cx).host(cx);
        match self.open {
            Open::Keys if host => Open::Keys,
            Open::Code if host && signs_in_quickly(account) => Open::Code,
            Open::Waiting if host && account.straight && (!account.connected || account.reconnect) => Open::Waiting,
            _ => Open::Nothing,
        }
    }
}

impl Below for Trackers {
    fn empty(&self, cx: &App) -> bool {
        self.account(cx)
            .is_none_or(|account| self.aside.get() && self.opened(&account, cx) == Open::Nothing && silent(self.id, cx))
    }
}

impl Render for Trackers {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(account) = self.account(cx) else { return stack() };
        let busy = own::busy(self.id, cx);
        let card = cx.entity();
        let buttons = if self.aside.get() { None } else { self.buttons(&card, cx) };
        let below = match self.opened(&account, cx) {
            Open::Keys => Some(self.keys(&account, busy, cx).into_any_element()),
            Open::Code => Some(self.paste(busy, cx).into_any_element()),
            Open::Waiting => Some(self.wait(cx).into_any_element()),
            Open::Nothing => None,
        };
        let first = if buttons.is_some() { 12. } else { 0. };
        let second = if buttons.is_some() || below.is_some() { 12. } else { 0. };
        stack().gap(u(0.)).children(buttons).child(folds("below", first, below)).child(under(
            "answer",
            second,
            answer(self.id, cx),
        ))
    }
}

pub struct Import {
    mode: SyncMode,
    ground: Entity<Ground>,
    _ear: Subscription,
}

const IMPORT: &str = "anilist-import";

pub fn imported_words(got: &Synced) -> String {
    let removed = if got.removed > 0 { format!(", removed {}", got.removed) } else { String::new() };
    format!("Imported {} {}{removed}.", got.entries, if got.entries == 1 { "entry" } else { "entries" })
}

fn import(mode: SyncMode, cx: &mut App) {
    let change = Change::new(move |yoru| yoru.sync(mode)).makes_old(Stale::after_list_change());
    act::send(IMPORT, change, |got, cx| own::tell(IMPORT, imported_words(got), cx), cx);
}

impl Import {
    pub fn new(ground: &Entity<Ground>, cx: &mut Context<Self>) -> Self {
        Self { mode: SyncMode::Merge, ground: ground.clone(), _ear: ear(ground, cx) }
    }
}

impl Render for Import {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let accounts = self.ground.read(cx).accounts.as_ref().and_then(|accounts| accounts.data(cx));
        if connected_any(accounts.as_deref().map(Vec::as_slice)).is_none() {
            return stack().child(small("Connect AniList first.", cx));
        }
        let merge = self.mode == SyncMode::Merge;
        let busy = own::busy(IMPORT, cx);
        let (words, help) = if merge {
            ("Merge list", "Keeps anything AniList does not have and protects changes you have not pushed yet.")
        } else {
            (
                "Replace list",
                "Makes your list exactly what AniList holds. Entries only in Yoru are deleted and unpushed changes are \
                 overwritten.",
            )
        };
        let view = cx.entity();
        let run = move |_: &gpui::ClickEvent, window: &mut Window, cx: &mut App| {
            if merge {
                return import(SyncMode::Merge, cx);
            }
            act::sure("Replace your list?", help, "Yes, replace", |_, cx| import(SyncMode::Replace, cx), window, cx);
        };
        stack()
            .child(
                line()
                    .justify_between()
                    .child(
                        segments("import-mode", "Import mode", merge)
                            .part(true, "Merge")
                            .part(false, "Replace")
                            .off(busy.then(|| "Importing…".into()))
                            .on_change(move |merge, _, cx| {
                                view.update(cx, |import, cx| {
                                    import.mode = if merge { SyncMode::Merge } else { SyncMode::Replace };
                                    cx.notify();
                                });
                            }),
                    )
                    .child(
                        button("import-run", if busy { "Importing…" } else { words })
                            .busy(busy)
                            .off(gone(cx))
                            .on_click(run),
                    ),
            )
            .child(small(help, cx))
            .beneath(under("answer", 8., answer(IMPORT, cx)))
    }
}

fn connected_any(accounts: Option<&[Account]>) -> Option<&Account> {
    accounts?.iter().find(|account| account.provider == Tracker::AniList && account.connected)
}

pub fn sign_in_trouble(why: &str, name: &str) -> String {
    match why {
        "declined" => format!("Yoru wasn't allowed on {name}. Connect again and press Allow."),
        "expired" => "That sign-in ran out before it finished. Connect again.".into(),
        "away" => format!("{name} isn't answering right now. Connect again in a minute."),
        _ => format!("{name} refused the sign-in. Connect again. If you use your own keys, check them first."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_comes_from_an_account_that_is_there() {
        use NameFrom::{AniList, MyAnimeList, Own};
        assert_eq!(name_from(AniList, true, true), AniList);
        assert_eq!(name_from(AniList, false, true), MyAnimeList);
        assert_eq!(name_from(MyAnimeList, true, false), AniList);
        assert_eq!(name_from(MyAnimeList, true, true), MyAnimeList);
        assert_eq!(name_from(AniList, false, false), Own);
        assert_eq!(name_from(Own, true, true), Own);
    }

    #[test]
    fn the_keys_button_says_what_there_is_to_do() {
        assert_eq!(keys_words(true, false), "Edit keys");
        assert_eq!(keys_words(false, true), "Use my own client");
        assert_eq!(keys_words(false, false), "Add keys");
        let quick = Account { token_url: "https://anilist.co".into(), ..Account::default() };
        assert!(signs_in_quickly(&quick));
        assert!(!signs_in_quickly(&Account { configured: true, ..quick }));
    }

    #[test]
    fn only_a_code_from_anilist_is_taken_from_what_was_copied() {
        let code = "eyJ0eXAi.eyJhdWQi-_9.c2lnbmVk";
        assert_eq!(code_in(&format!(" {code}\n")).as_deref(), Some(code));
        let page = format!("https://anilist.co/api/v2/oauth/pin#access_token={code}&token_type=Bearer");
        assert_eq!(code_in(&page).as_deref(), Some(code));
        for other in ["", "hunter2", "example.org", "www.anilist.co", "ey.a", "ey a.b.c", "eyJ..c", "https://a.b.c/d"] {
            assert_eq!(code_in(other), None, "{other}");
        }
        assert_eq!(code_words(false, true), "Paste and connect");
        assert_eq!(code_words(false, false), "Connect");
    }

    #[test]
    fn results_are_said_in_whole_words() {
        let synced = |entries, removed| imported_words(&Synced { entries, removed, ..Synced::default() });
        assert_eq!(synced(1, 0), "Imported 1 entry.");
        assert_eq!(synced(40, 2), "Imported 40 entries, removed 2.");
        let got = Favourites { found: 9, favourited: 7, unmatched: 2, ..Favourites::default() };
        assert_eq!(favourites_words(&got), "7 favourited of 9 on MyAnimeList, 2 not in the catalogue.");
    }
}
