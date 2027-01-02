use std::collections::BTreeSet;
use std::time::Duration;

use gpui::prelude::*;
use gpui::{
    App, ClipboardItem, Context, Entity, FocusHandle, Focusable, SharedString, Subscription, Task, Window, div,
};
use gpui_kit::TestSupportExt as _;

use super::bar::{Spot, measured};
use super::chips::{Tone, chip};
use crate::actions::clock;
use crate::here::where_yoru_runs;
use crate::look::{self, Class, Words, u};
use crate::nav;
use crate::pages::settings::pc as connect;
use crate::parts::button::{Button, button};
use crate::parts::layers::{self, At, Question};
use crate::parts::{Space, icon, on_phone};
use crate::rules::activity::capital;
use crate::rules::downloads::Sections;
use crate::rules::{options, storage};
use crate::server::Trouble;
use crate::server::devices::{Device, DeviceStatus, Devices};
use crate::server::downloads::{Cache, Queue};
use crate::server::live::Reach;
use crate::server::settings::Account;
use crate::server::system::{Update, UpdateStage};
use crate::start;
use crate::state::fetching::{AccessNow, AccountList, DeviceList, DownloadsNow, DriveSpace, UpdateNow};
use crate::state::places::{Downloads, Place, Settings, Tab};
use crate::state::store::{self, Change, Watch, watch};
use crate::state::{pc, saved, undo};

const FAR: &str = "Can't reach the Yoru PC.";

#[derive(Clone, Debug, PartialEq)]
pub enum Need {
    NotConnected(String),
    SignedOut,
    Older(String),
    Device(Device),
    Restart(String),
    UpdateFailed(String),
    Update(String),
    App(String, String),
    Loading(Option<i64>),
    Reconnect(String),
    Space(String),
    Offline,
    SavedCopy(String, String),
}

const RECHECK: Duration = Duration::from_secs(120);
const ROOM_FOR_TWO: f32 = 1560.;

fn without_catalogue((cause, since): (&str, i64)) -> Need {
    let ago = clock().relative(since);
    match cause {
        "dns" => Need::Offline,
        "certificate" => {
            Need::SavedCopy(format!("Check the Wi-Fi sign-in and the clock on {}.", where_yoru_runs()), ago)
        }
        _ => Need::SavedCopy("It updates by itself once AniList is back.".into(), ago),
    }
}

#[derive(Default)]
struct Known<'a> {
    reach: Option<&'a Reach>,
    on_a_pc: bool,
    host: bool,
    why: Option<&'static str>,
    reason: Option<String>,
    older: Option<String>,
    devices: Option<&'a Devices>,
    update: Option<&'a Update>,
    own_app: Option<&'static str>,
    accounts: &'a [Account],
    queue: Option<&'a Queue>,
    cache: Option<&'a Cache>,
    saved: Option<(&'a str, i64)>,
}

impl Known<'_> {
    fn needs(&self) -> Vec<Need> {
        match self.reach {
            Some(Reach::Shut(fault)) if self.on_a_pc && fault.trouble == Trouble::NotPaired => {
                return vec![Need::SignedOut];
            }
            Some(Reach::Shut(fault)) => return vec![Need::NotConnected(fault.words.clone())],
            Some(Reach::Away) => {
                let why = self.why.unwrap_or(concat!("Yoru isn't answering on ", here!(), "."));
                let first = self.reason.as_deref().and_then(|reason| reason.lines().next());
                return vec![Need::NotConnected([why].into_iter().chain(first).collect::<Vec<_>>().join(" "))];
            }
            _ => {}
        }
        if let Some(version) = &self.older {
            return vec![Need::Older(version.clone())];
        }
        let mut needs = Vec::new();
        let asking = self.devices.into_iter().flat_map(|devices| &devices.devices);
        needs.extend(asking.filter(|one| one.status == DeviceStatus::Pending).cloned().map(Need::Device));
        let app = self.update.zip(self.own_app).and_then(|(update, own)| options::newer_phone_app(update, own));
        needs.extend(app.map(|(version, link)| Need::App(version, link)));
        needs.extend(self.update.filter(|update| self.host && !update.by_link).and_then(about_update));
        let lost = self.accounts.iter().filter(|account| account.reconnect);
        needs.extend(lost.map(|account| Need::Reconnect(account.name.clone())));
        needs.extend(self.no_room());
        needs.extend(self.saved.map(without_catalogue));
        needs
    }

    fn no_room(&self) -> Option<Need> {
        let queue = self.queue?;
        let drive = |name: &str| match crate::here::drive(name) {
            "" => "The drive".to_string(),
            path if path.starts_with('/') => "The drive".to_string(),
            name => capital(name),
        };
        if let Some(short) = &queue.short {
            let free = crate::rules::activity::size(short.free_bytes);
            return Some(Need::Space(format!("{} has {free} left, so downloads wait.", drive(&short.drive))));
        }
        let (hidden, sections) = (BTreeSet::new(), Sections::default());
        let space = storage::Space {
            cache: self.cache,
            items: None,
            hidden: &hidden,
            sections: &sections,
            short: None,
            host: true,
        };
        let low = !queue.items.is_empty() && space.card()?.low;
        let cache = self.cache.filter(|_| low)?;
        let free = crate::rules::activity::size(cache.free_bytes?);
        Some(Need::Space(format!("{} has {free} left.", drive(&cache.drive))))
    }
}

fn about_update(update: &Update) -> Option<Need> {
    let latest = update.latest.as_ref().filter(|_| update.available)?;
    let version = if update.staged.is_empty() { latest.version.clone() } else { update.staged.clone() };
    match update.stage {
        UpdateStage::Ready => Some(Need::Restart(version)),
        UpdateStage::Failed => Some(Need::UpdateFailed(update.error.clone())),
        UpdateStage::Downloading | UpdateStage::Verifying => {
            (!update.auto).then(|| Need::Loading(options::update_percent(update)))
        }
        UpdateStage::Restarting => None,
        _ => (!update.auto).then_some(Need::Update(version)),
    }
}

impl Need {
    fn short(&self) -> String {
        match self {
            Self::NotConnected(_) => "Not connected".into(),
            Self::SignedOut => options::SIGNED_OUT.0.into(),
            Self::Older(_) => "Old Yoru is open".into(),
            Self::Device(_) => "Device waiting".into(),
            Self::Restart(_) => "Restart to update".into(),
            Self::UpdateFailed(_) => "Update failed".into(),
            Self::Update(_) => "Update".into(),
            Self::App(..) => "Update this app".into(),
            Self::Loading(Some(percent)) => format!("Update {percent}%"),
            Self::Loading(None) => "Updating".into(),
            Self::Reconnect(name) => format!("Reconnect {name}"),
            Self::Space(_) => "Space is low".into(),
            Self::Offline => "Offline".into(),
            Self::SavedCopy(..) => "Saved copy".into(),
        }
    }

    fn long(&self) -> String {
        match self {
            Self::NotConnected(why) | Self::Space(why) => why.clone(),
            Self::SignedOut => options::SIGNED_OUT.1.into(),
            Self::Older(version) => {
                format!("Yoru {version} is still running, so episodes can't play here. Close it to use this version.")
            }
            Self::Device(device) if device.addr.is_empty() => {
                format!("{}, through a proxy", device.name)
            }
            Self::Device(device) => format!("{} · {}", device.name, device.addr),
            Self::Restart(version) => format!("Yoru {version} is downloaded."),
            Self::UpdateFailed(why) if why.is_empty() => "The new version didn't download.".into(),
            Self::UpdateFailed(why) => why.clone(),
            Self::Update(version) => format!("Yoru {version} is out."),
            Self::App(version, _) => format!("Yoru {version} for this device is out."),
            Self::Loading(_) => "The new version is downloading.".into(),
            Self::Reconnect(_) => "Your list stopped syncing.".into(),
            Self::Offline => {
                format!("{} has no internet. What you downloaded still plays.", capital(where_yoru_runs()))
            }
            Self::SavedCopy(what, ago) => {
                format!("AniList isn't answering, so this is Yoru's saved copy from {ago}. {what}")
            }
        }
    }

    fn sign(&self) -> &'static str {
        match self {
            Self::NotConnected(_) => "cloud-off",
            Self::Device(_) | Self::SignedOut => "smartphone",
            Self::Restart(_) => "rotate-cw",
            Self::UpdateFailed(_) | Self::Older(_) => "triangle-alert",
            Self::Update(_) | Self::App(..) | Self::Loading(_) => "arrow-up",
            Self::Reconnect(_) => "key-round",
            Self::Space(_) => "hard-drive",
            Self::Offline => "wifi-off",
            Self::SavedCopy(..) => "database",
        }
    }

    fn tone(&self) -> Tone {
        match self {
            Self::NotConnected(_) | Self::SignedOut | Self::Older(_) => Tone::Bad,
            Self::Restart(_) => Tone::Good,
            Self::Device(_) | Self::Update(_) | Self::App(..) | Self::Loading(_) => Tone::Accent,
            _ => Tone::Wait,
        }
    }
}

fn load_update(cx: &mut App) {
    Change::new(|yoru| yoru.download_update()).then(took_update).failing("Couldn't start the update").send(cx);
}

fn took_update(update: &Update, cx: &mut App) {
    let update = update.clone();
    store::amend(move |_: &UpdateNow, shown| *shown = update.clone(), cx);
}

fn restart(cx: &mut App) {
    Change::new(|yoru| yoru.restart_into_update()).then(took_update).failing("Couldn't restart").send(cx);
}

fn ask_to_restart(window: &mut Window, cx: &mut App) {
    layers::close_all(window, cx);
    Change::new(|yoru| yoru.update())
        .then({
            let window = window.window_handle();
            move |fresh: &Update, cx| {
                let fresh = fresh.clone();
                let _ = window.update(cx, |_, window, cx| question(Some(&fresh), window, cx));
            }
        })
        .otherwise({
            let window = window.window_handle();
            move |_, cx| {
                let _ = window.update(cx, |_, window, cx| question(None, window, cx));
            }
        })
        .send(cx);
}

fn question(fresh: Option<&Update>, window: &mut Window, cx: &mut App) {
    let lines = options::restart_lines(fresh);
    if lines.is_empty() {
        return restart(cx);
    }
    let known = fresh.cloned().or_else(|| store::known(&UpdateNow, cx).map(|update| (*update).clone()));
    let (title, about) = options::restart_words(&known.unwrap_or_default());
    let question = Question {
        title: title.into(),
        words: format!("{about} {}.", lines.join(", ")).into(),
        yes: "Restart now".into(),
        no: "Not now".into(),
        red: false,
    };
    layers::ask(question, |_, cx| restart(cx), window, cx);
}

fn decide(id: &str, allow: bool, cx: &mut App) {
    let (asked, shown) = (id.to_string(), id.to_string());
    let status = if allow { DeviceStatus::Approved } else { DeviceStatus::Denied };
    Change::new(move |yoru| yoru.decide_device(&asked, allow))
        .show(move |_: &DeviceList, devices| {
            devices.devices.iter_mut().filter(|one| one.id == shown).for_each(|one| one.status = status);
        })
        .failing("Couldn't answer the device")
        .send(cx);
}

fn go(place: Place, window: &mut Window, cx: &mut App) {
    layers::close_all(window, cx);
    nav::open(place, window, cx);
}

pub struct Attention {
    devices: Watch<DeviceList>,
    update: Watch<UpdateNow>,
    access: Watch<AccessNow>,
    accounts: Watch<AccountList>,
    traffic: Watch<DownloadsNow>,
    drive: Watch<DriveSpace>,
    at: Spot,
    focus: FocusHandle,
    cause: String,
    still_down: bool,
    asking: bool,
    checks: Option<Task<()>>,
    _reach: [Subscription; 2],
}

impl Attention {
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self {
            devices: watch(DeviceList, cx),
            update: watch(UpdateNow, cx),
            access: watch(AccessNow, cx),
            accounts: watch(AccountList, cx),
            traffic: watch(DownloadsNow, cx),
            drive: watch(DriveSpace, cx),
            at: Spot::default(),
            focus: cx.focus_handle(),
            cause: String::new(),
            still_down: false,
            asking: false,
            checks: None,
            _reach: [
                cx.observe(&store::here(cx), |attention, _, cx| {
                    attention.follow_catalogue(cx);
                    cx.notify();
                }),
                cx.observe_global::<start::Serving>(|_, cx| cx.notify()),
            ],
        }
    }

    fn follow_catalogue(&mut self, cx: &mut Context<Self>) {
        if store::here(cx).read(cx).saved_since().is_none() {
            (self.checks, self.still_down) = (None, false);
            return self.cause.clear();
        }
        if self.checks.is_some() {
            return;
        }
        self.checks = Some(cx.spawn(async move |attention, cx| {
            loop {
                let asked = attention.update(cx, |attention, cx| {
                    if !store::here(cx).read(cx).hidden() {
                        attention.recheck(false, cx);
                    }
                });
                if asked.is_err() {
                    break;
                }
                cx.background_executor().timer(RECHECK).await;
            }
        }));
    }

    fn recheck(&mut self, by_hand: bool, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.asking, true) {
            return;
        }
        let yoru = store::here(cx).read(cx).yoru().clone();
        cx.spawn(async move |attention, cx| {
            let told = cx.background_spawn(async move { yoru.recheck_catalogue() }).await;
            attention
                .update(cx, |attention, cx| {
                    attention.asking = false;
                    let live = told.as_ref().is_ok_and(|told| told.live);
                    attention.still_down = !live && (by_hand || attention.still_down);
                    if let Ok(told) = told {
                        attention.cause = told.cause;
                    }
                    if live {
                        attention.checks = None;
                        store::try_again(cx);
                    }
                    cx.notify();
                })
                .ok();
        })
        .detach();
        cx.notify();
    }

    fn needs(&self, cx: &App) -> Vec<Need> {
        let (devices, update) = (self.devices.data(cx), self.update.data(cx));
        let (accounts, traffic, cache) = (self.accounts.data(cx), self.traffic.data(cx), self.drive.data(cx));
        let store = store::here(cx).read(cx);
        Known {
            reach: Some(store.reach()),
            on_a_pc: pc::now().is_some(),
            host: self.access.data(cx).is_some_and(|access| access.host),
            why: start::why_not_connected(cx).or((!store.yoru().is_here()).then_some(FAR)),
            reason: start::why_not_started(cx),
            older: start::older_yoru(cx),
            devices: devices.as_deref(),
            update: update.as_deref(),
            own_app: on_phone().then_some(env!("YORU_APP_VERSION")),
            accounts: accounts.as_deref().map_or(&[], Vec::as_slice),
            queue: traffic.as_deref().map(|traffic| &*traffic.queue),
            cache: cache.as_deref(),
            saved: store.saved_since().map(|since| (self.cause.as_str(), since)),
        }
        .needs()
    }
}

impl Render for Attention {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let needs = self.needs(cx);
        let Some(first) = needs.first() else {
            return div();
        };
        let more = needs.len() - 1;
        let words = if more == 0 { first.short() } else { format!("{} · +{more}", first.short()) };
        let space = Space::of(window);
        let beside_downloads =
            || self.traffic.data(cx).is_some_and(|now| now.downloads.busy() || !now.queue.items.is_empty());
        let small = matches!(space.class, Class::S | Class::M) || space.page < ROOM_FOR_TWO && beside_downloads();
        let (at, here) = (self.at.clone(), cx.entity());
        div().relative().child(measured(&self.at)).child(
            chip("attention", first.sign(), words.clone(), format!("Needs you: {words}"), first.tone(), small, cx)
                .on_click(move |_, window, cx| {
                    let list = cx.new(|cx| Needs::new(here.clone(), cx));
                    layers::panel("Needs you", list, At::UnderRight(at.get()), 380., window, cx);
                })
                .test_support(),
        )
    }
}

struct Needs {
    from: Entity<Attention>,
    _from: Subscription,
}

impl Needs {
    fn new(from: Entity<Attention>, cx: &mut Context<Self>) -> Self {
        let seen = cx.observe(&from, |_, _, cx| cx.notify());
        Self { from, _from: seen }
    }
}

impl Focusable for Needs {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.from.read(cx).focus.clone()
    }
}

fn answers(need: &Need, at: usize, from: &Entity<Attention>, cx: &App) -> Vec<Button> {
    let one = |words: &'static str| button(("need", at), words);
    let again = || {
        let (known, from) = (from.read(cx), from.clone());
        one(options::recheck_word(known.asking, known.still_down))
            .busy(known.asking)
            .on_click(move |_, _, cx| from.update(cx, |attention, cx| attention.recheck(true, cx)))
    };
    let saved = || {
        let some = saved::own(cx).is_some_and(|saved| saved.read(cx).count() > 0);
        some.then(|| {
            button(("saved", at), "Saved episodes").on_click(|_, window, cx| {
                go(Place::Downloads(Downloads { this_device: true, free_up: false }), window, cx);
            })
        })
    };
    match need {
        Need::NotConnected(_) => {
            let again = one("Try again").on_click(|_, _, cx| {
                start::start_server(cx);
                store::try_again(cx);
            });
            let ways = connect::anew().into_iter().chain(connect::alone());
            let details = start::why_not_started(cx).map(|why| {
                button(("details", at), "Copy details").on_click(move |_, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(why.clone()));
                    undo::copied("Details copied", cx);
                })
            });
            std::iter::once(again).chain(details).chain(saved().map(Button::main)).chain(ways).collect()
        }
        Need::SignedOut => {
            let pair = one("Pair again").main().on_click(|_, window, cx| {
                layers::close_all(window, cx);
                connect::open(window, cx);
            });
            saved().into_iter().chain([pair]).chain(connect::alone()).collect()
        }
        Need::Older(_) => vec![one("Close it").main().on_click(|_, window, cx| {
            layers::close_all(window, cx);
            start::replace_older_yoru(cx);
        })],
        Need::Device(device) => {
            let (yes, no) = (device.id.clone(), device.id.clone());
            vec![
                button(("decline", at), "Decline").on_click(move |_, _, cx| decide(&no, false, cx)),
                one("Accept").main().on_click(move |_, _, cx| decide(&yes, true, cx)),
            ]
        }
        Need::Restart(_) => vec![one("Restart").main().on_click(|_, window, cx| ask_to_restart(window, cx))],
        Need::UpdateFailed(_) => vec![one("Try again").on_click(|_, _, cx| load_update(cx))],
        Need::Update(_) => vec![one("Update").main().on_click(|_, _, cx| load_update(cx))],
        Need::App(_, link) => {
            let link = link.clone();
            vec![one("Get it").main().on_click(move |_, _, cx| cx.open_url(&link))]
        }
        Need::Loading(_) => Vec::new(),
        Need::Reconnect(_) => vec![one("Reconnect").on_click(|_, window, cx| {
            go(Place::Settings(Settings { tab: Some(Tab::Accounts), ..Settings::default() }), window, cx);
        })],
        Need::Space(_) => vec![one("Free up space").on_click(|_, window, cx| {
            go(Place::Downloads(Downloads { free_up: true, ..Downloads::default() }), window, cx);
        })],
        Need::Offline => vec![
            again(),
            button(("downloaded", at), "Show downloaded")
                .main()
                .on_click(|_, window, cx| go(Place::Downloads(Downloads::default()), window, cx)),
        ],
        Need::SavedCopy(..) => vec![again()],
    }
}

impl Render for Needs {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = look::of(cx);
        let needs = self.from.read(cx).needs(cx);
        let nothing = needs.is_empty();
        div()
            .track_focus(&self.from.read(cx).focus)
            .flex()
            .flex_col()
            .p(u(8.))
            .when(nothing, |list| {
                list.child(div().p(u(12.)).body_words().text_color(look.muted).child("Nothing needs you now."))
            })
            .children(needs.iter().enumerate().map(|(at, need)| {
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(u(12.))
                    .p(u(12.))
                    .child(icon(need.sign()).size(u(20.)).text_color(need.tone().ink(look)))
                    .child(
                        div()
                            .flex_1()
                            .min_w(u(160.))
                            .flex()
                            .flex_col()
                            .gap(u(2.))
                            .child(div().label_words().text_color(look.text).child(need.short()))
                            .child(div().small_words().text_color(look.muted).child(SharedString::from(need.long()))),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .flex_none()
                            .justify_end()
                            .max_w_full()
                            .ml_auto()
                            .gap(u(8.))
                            .children(answers(need, at, &self.from, cx)),
                    )
            }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::server::Fault;
    use crate::server::downloads::{Queued, Short};
    use crate::server::system::Latest;

    fn update(stage: UpdateStage, auto: bool) -> Update {
        let latest = Some(Latest { version: "2027.1.2".into(), ..Latest::default() });
        Update { available: true, latest, stage, auto, bytes: 40, total: 100, ..Update::default() }
    }

    fn from_update(update: &Update) -> Vec<Need> {
        Known { update: Some(update), host: true, ..Known::default() }.needs()
    }

    #[test]
    fn a_guest_is_not_asked_to_update_the_pc() {
        for stage in [UpdateStage::Ready, UpdateStage::Failed, UpdateStage::Idle] {
            let update = update(stage, false);
            assert!(Known { update: Some(&update), ..Known::default() }.needs().is_empty());
        }
    }

    #[test]
    fn nothing_is_said_when_nothing_waits() {
        assert!(Known::default().needs().is_empty());
        assert!(from_update(&Update::default()).is_empty());
        assert!(from_update(&update(UpdateStage::Downloading, true)).is_empty());
        assert!(from_update(&update(UpdateStage::Idle, true)).is_empty());
    }

    #[test]
    fn an_update_is_told_by_its_stage() {
        assert_eq!(from_update(&update(UpdateStage::Idle, false))[0].short(), "Update");
        assert_eq!(from_update(&update(UpdateStage::Downloading, false))[0].short(), "Update 40%");
        assert_eq!(from_update(&update(UpdateStage::Ready, true))[0].short(), "Restart to update");
        assert_eq!(from_update(&update(UpdateStage::Failed, true))[0].short(), "Update failed");
    }

    #[test]
    fn a_lost_connection_hides_what_can_not_be_done() {
        let ready = update(UpdateStage::Ready, true);
        let known = Known { reach: Some(&Reach::Away), update: Some(&ready), saved: Some(("", 1)), ..Known::default() };
        assert!(matches!(known.needs()[..], [Need::NotConnected(_)]));
        let known = Known { reach: Some(&Reach::Away), why: Some("Yoru is starting."), ..Known::default() };
        assert_eq!(known.needs()[0].long(), "Yoru is starting.");
    }

    #[test]
    fn an_older_yoru_comes_before_everything_it_says() {
        let ready = update(UpdateStage::Ready, true);
        let older = Some("2027.01.01".to_string());
        let needs = Known { update: Some(&ready), older: older.clone(), ..Known::default() }.needs();
        assert!(matches!(&needs[..], [Need::Older(version)] if version == "2027.01.01"));
        let needs = Known { reach: Some(&Reach::Away), older, ..Known::default() }.needs();
        assert!(matches!(needs[..], [Need::NotConnected(_)]));
    }

    #[test]
    fn a_signed_out_phone_is_not_just_out_of_reach() {
        let needs = |status, body: &str, on_a_pc| {
            let reach = Reach::Shut(Fault::answered(status, body.as_bytes()));
            Known { reach: Some(&reach), on_a_pc, ..Known::default() }.needs()
        };
        assert_eq!(needs(401, "{}", true), [Need::SignedOut]);
        assert!(matches!(needs(401, "{}", false)[..], [Need::NotConnected(_)]));
        assert!(matches!(needs(403, r#"{"approval":"pending"}"#, true)[..], [Need::NotConnected(_)]));
    }

    #[test]
    fn a_missing_internet_is_told_apart_from_a_silent_anilist() {
        let said = |cause| Known { saved: Some((cause, 1)), ..Known::default() }.needs().remove(0).short();
        assert_eq!(
            (said("dns"), said("certificate"), said("")),
            ("Offline".into(), "Saved copy".into(), "Saved copy".into())
        );
    }

    #[test]
    fn devices_come_before_updates_and_only_while_they_wait() {
        let one = |status| Device { name: "Pixel".into(), status, ..Device::default() };
        let devices =
            Devices { devices: vec![one(DeviceStatus::Approved), one(DeviceStatus::Pending)], ..Devices::default() };
        let ready = update(UpdateStage::Ready, true);
        let accounts = [
            Account { name: "AniList".into(), reconnect: true, ..Account::default() },
            Account { name: "MyAnimeList".into(), connected: true, ..Account::default() },
        ];
        let known = Known {
            host: true,
            devices: Some(&devices),
            update: Some(&ready),
            accounts: &accounts,
            saved: Some(("", 1)),
            ..Known::default()
        };
        let said: Vec<String> = known.needs().iter().map(Need::short).collect();
        assert_eq!(said, ["Device waiting", "Restart to update", "Reconnect AniList", "Saved copy"]);
    }

    #[test]
    fn a_low_drive_only_matters_while_something_downloads() {
        let gigabyte = 1 << 30;
        let cache = Cache {
            free_bytes: Some(5 * gigabyte),
            total_bytes: Some(400 * gigabyte),
            drive: "D:".into(),
            ..Cache::default()
        };
        let idle = Queue::default();
        let known = Known { cache: Some(&cache), queue: Some(&idle), ..Known::default() };
        assert!(known.needs().is_empty());
        let busy = Queue { items: vec![Queued::default()], ..Queue::default() };
        let known = Known { cache: Some(&cache), queue: Some(&busy), ..Known::default() };
        assert_eq!(known.needs()[0].long(), "D: has 5.0 GB left.");
        let short =
            Queue { short: Some(Short { free_bytes: gigabyte, drive: "D:".into(), need_bytes: 2 * gigabyte }), ..busy };
        let known = Known { queue: Some(&short), ..Known::default() };
        assert_eq!(known.needs()[0].long(), "D: has 1.0 GB left, so downloads wait.");
    }
}
