use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use gpui::prelude::*;
use gpui::{AnyElement, App, Context, Entity, FocusHandle, Focusable, Role, SharedString, Subscription, Task, Window};
use gpui::{ClickEvent, div};
use gpui_kit::TestSupportExt as _;
use gpui_kit::component::input::{InputEvent, InputState};

use super::bits::{input, line, small, stack, told, typed};
use super::carry;
use crate::look::{self, Words, u};
use crate::parts::button::{Button, button};
use crate::parts::card::Tone;
use crate::parts::controls::field;
use crate::parts::layers;
use crate::server::devices::PairState;
use crate::server::watch::{Ask, Pairing};
use crate::server::{Client, Fault, Place, Trouble};
use crate::state::pc::{self, Invite, Pc};
use crate::system::shell::{self, Near};

pub const ROW: &str = "own.pc";
const WIDE: f32 = 460.;
const WAIT: u64 = 8;
const LOOK_AGAIN: Duration = Duration::from_secs(2);
const LISTEN: Duration = Duration::from_millis(300);
const MOST_MISSES: usize = 15;
const NOT_NEAR: &str = "Yoru needs permission to reach devices on your Wi-Fi. Allow it, then connect again.";
const ALLOW_IT: &str = "In Android settings, allow Nearby devices under Permissions.";
const NOT_FOUND: &str = "No answer from that address. Check that Yoru is open on the PC, that Allow other devices is on, \
                         and that this device is on the same Wi-Fi. On a Windows PC, also look at Firewall in \
                         Settings, under Phones and TVs.";
const TOO_OLD: &str = "Yoru on that PC is too old for this. Update it, then connect again.";
const NOT_YORU: &str = "Something else answers at that address, not Yoru.";
const OVER: &str = "The code ran out. Connect again for a new one.";
const NOT_KEPT: &str = "This device couldn't save the connection. Check its free space.";
const NOT_LEFT: &str = "This device couldn't disconnect. Try again.";
const NOT_HOME: &str = "That code doesn't lead to a PC on your Wi-Fi.";

static ASKED: Mutex<Option<(String, String)>> = Mutex::new(None);
static OPEN: AtomicU64 = AtomicU64::new(0);

enum Stage {
    Typing,
    Asking,
    Waiting { code: SharedString, host_only: bool },
    Opening,
}

pub struct Connect {
    address: Entity<InputState>,
    stage: Stage,
    failed: SharedString,
    invite: Option<Invite>,
    safe: FocusHandle,
    work: Option<Task<()>>,
    _ear: Subscription,
}

impl Focusable for Connect {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        if self.invite.is_some() { self.safe.clone() } else { self.address.focus_handle(cx) }
    }
}

fn why(fault: &Fault) -> SharedString {
    match (fault.trouble, fault.status) {
        (Trouble::Unreachable | Trouble::Cut, _) => NOT_FOUND.into(),
        (Trouble::Missing | Trouble::NotPaired, _) => TOO_OLD.into(),
        (Trouble::Unreadable, _) => NOT_YORU.into(),
        _ => fault.words.clone().into(),
    }
}

fn asked(got: Result<Ask, Fault>) -> Result<Ask, SharedString> {
    let ask = got.map_err(|fault| why(&fault))?;
    if ask.code.is_empty() || ask.secret.is_empty() { Err(NOT_YORU.into()) } else { Ok(ask) }
}

enum Answer {
    Wait,
    Stop(&'static str),
    Take(Pc),
}

fn answer(base: &str, got: Result<Pairing, Fault>, misses: &mut usize) -> Answer {
    let Ok(now) = got else {
        *misses += 1;
        return if *misses < MOST_MISSES { Answer::Wait } else { Answer::Stop(NOT_FOUND) };
    };
    *misses = 0;
    match now.status {
        PairState::Approved if now.token.is_empty() || now.device.is_empty() => Answer::Stop(NOT_YORU),
        PairState::Approved => {
            Answer::Take(Pc { base: base.into(), token: now.token, device: now.device, ..Pc::default() })
        }
        PairState::Expired => Answer::Stop(OVER),
        PairState::Waiting | PairState::Other => Answer::Wait,
    }
}

fn opened_by(got: Result<Pairing, Fault>, base: &str) -> Result<Option<Pc>, SharedString> {
    let got = got.map_err(|fault| why(&fault))?;
    match answer(base, Ok(got), &mut 0) {
        Answer::Take(pc) => Ok(Some(pc)),
        Answer::Stop(NOT_YORU) => Err(NOT_YORU.into()),
        Answer::Stop(_) | Answer::Wait => Ok(None),
    }
}

pub fn open(window: &mut Window, cx: &mut App) {
    show(None, window, cx);
}

pub fn open_scanned(query: &str, window: &mut Window, cx: &mut App) {
    match pc::invite(query) {
        Some(invite) => show(Some(invite), window, cx),
        None => {
            crate::state::undo::warn(NOT_HOME, None, cx);
        }
    }
}

fn show(invite: Option<Invite>, window: &mut Window, cx: &mut App) {
    layers::close_one(OPEN.load(Ordering::Relaxed), window, cx);
    let view = cx.new(|cx| Connect::new(invite, window, cx));
    OPEN.store(layers::dialog("Use Yoru on your PC", view, WIDE, window, cx), Ordering::Relaxed);
}

pub fn ask_leave(window: &mut Window, cx: &mut App) {
    let question = layers::Question {
        title: "Use this device on its own?".into(),
        words: "Your PC keeps its list and episodes. This device goes back to its own.".into(),
        yes: "Disconnect".into(),
        no: "Cancel".into(),
        red: false,
    };
    let leave = |_: &mut Window, cx: &mut App| match pc::forget() {
        Ok(()) => shell::again(),
        Err(_) => {
            crate::state::undo::warn(NOT_LEFT, None, cx);
        }
    };
    layers::ask(question, leave, window, cx);
}

impl Connect {
    fn new(invite: Option<Invite>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let before = pc::now().map(|pc| pc.name().to_string()).unwrap_or_default();
        let address = input("192.168.1.20", before, window, cx);
        let ear = cx.subscribe_in(&address, window, |connect: &mut Self, _, event: &InputEvent, _, cx| match event {
            InputEvent::PressEnter { .. } => connect.begin(cx),
            InputEvent::Change => {
                connect.failed = SharedString::default();
                cx.notify();
            }
            _ => {}
        });
        let (failed, safe) = (SharedString::default(), cx.focus_handle());
        Self { address, stage: Stage::Typing, failed, invite, safe, work: None, _ear: ear }
    }

    fn fail(&mut self, words: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.stage = Stage::Typing;
        self.failed = words.into();
        cx.notify();
    }

    fn stop(&mut self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.work = None;
        self.fail("", cx);
    }

    fn begin(&mut self, cx: &mut Context<Self>) {
        if !matches!(self.stage, Stage::Typing) {
            return;
        }
        let (base, key) = match &self.invite {
            Some(invite) => (invite.base.clone(), invite.key.clone()),
            None => match pc::address(&typed(&self.address, cx)) {
                Ok(base) => (base, String::new()),
                Err(wrong) => return self.fail(wrong.words(), cx),
            },
        };
        self.stage = Stage::Asking;
        self.failed = SharedString::default();
        self.work = Some(cx.spawn(async move |view, cx| {
            let paired = Self::pair(base, key, &view, cx).await;
            let _ = view.update(cx, |connect, cx| match paired {
                Ok(pc) => connect.keep(&pc, cx),
                Err(words) => connect.fail(words, cx),
            });
        }));
        cx.notify();
    }

    async fn pair(
        base: String,
        key: String,
        view: &gpui::WeakEntity<Self>,
        cx: &mut gpui::AsyncApp,
    ) -> Result<Pc, SharedString> {
        loop {
            match shell::near() {
                Near::Yes => break,
                Near::No => return Err(NOT_NEAR.into()),
                Near::Asking => cx.background_executor().timer(LISTEN).await,
            }
        }
        let yoru = Client::new(Place::at(&base)).within(WAIT).once();
        if !key.is_empty() {
            let yoru = yoru.clone();
            let got = cx.background_spawn(async move { yoru.pairing(&key) }).await;
            if let Some(pc) = opened_by(got, &base)? {
                return Ok(pc);
            }
        }
        let before = ASKED.lock().unwrap().clone().filter(|(at, _)| *at == base).map(|(_, secret)| secret);
        let asking = Client::new(Place { token: before, ..Place::at(&base) }).within(WAIT).once();
        let ask = asked(cx.background_spawn(async move { asking.ask_to_pair() }).await)?;
        *ASKED.lock().unwrap() = Some((base.clone(), ask.secret.clone()));
        let (code, host_only) = (SharedString::from(ask.code), ask.host_only);
        let _ = view.update(cx, |connect, cx| {
            connect.stage = Stage::Waiting { code, host_only };
            cx.notify();
        });
        let mut misses = 0;
        loop {
            cx.background_executor().timer(LOOK_AGAIN).await;
            let (yoru, secret) = (yoru.clone(), ask.secret.clone());
            let got = cx.background_spawn(async move { yoru.pairing(&secret) }).await;
            match answer(&base, got, &mut misses) {
                Answer::Wait => {}
                Answer::Stop(words) => return Err(words.into()),
                Answer::Take(pc) => return Ok(pc),
            }
        }
    }

    fn keep(&mut self, pc: &Pc, cx: &mut Context<Self>) {
        if pc::keep(pc).is_err() {
            return self.fail(NOT_KEPT, cx);
        }
        self.stage = Stage::Opening;
        cx.notify();
        shell::again();
    }

    fn scanned(&self, invite: &Invite, busy: bool, cx: &mut Context<Self>) -> AnyElement {
        let look = look::of(cx).clone();
        let words = match pc::now() {
            Some(pc) if pc.base == invite.base => {
                "This device already uses this PC. Connect again only if it stopped working.".to_string()
            }
            Some(pc) => format!("This device now uses {}. It changes to this PC.", pc.name()),
            None => "Your list, downloads and settings stay on the PC, and episodes play from there.".into(),
        };
        let name = invite.name().to_string();
        stack()
            .gap(u(16.))
            .child(small(words, cx))
            .child(
                div()
                    .id("pc-scanned")
                    .role(Role::Label)
                    .aria_label(format!("The PC at {name}"))
                    .w_full()
                    .py(u(16.))
                    .px(u(12.))
                    .rounded(u(12.))
                    .bg(look.tint)
                    .text_color(look.on_tint)
                    .flex()
                    .justify_center()
                    .strong_words()
                    .child(name)
                    .test_support(),
            )
            .when(!self.failed.is_empty(), |all| all.child(told("pc-failed", Tone::Bad, self.failed.clone(), cx)))
            .when(self.failed == NOT_NEAR, |all| all.child(div().flex().child(android_settings())))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .justify_end()
                    .gap(u(8.))
                    .child(button("pc-leave-it", "Cancel").on_click(|_, window, cx| {
                        layers::close(window, cx);
                    }))
                    .child(
                        button("pc-connect", if busy { "Connecting…" } else { "Connect" })
                            .main()
                            .focus(&self.safe)
                            .busy(busy)
                            .on_click(cx.listener(|connect, _, _, cx| connect.begin(cx))),
                    ),
            )
            .when(pc::now().is_none() && !busy, |all| {
                let base = invite.base.clone();
                let copy = button("pc-copy", "Copy its setup to this device").plain().on_click(move |_, window, cx| {
                    layers::close(window, cx);
                    carry::open_to(base.clone(), window, cx);
                });
                all.child(
                    stack()
                        .gap(u(4.))
                        .pt(u(12.))
                        .border_t_1()
                        .border_color(look.line)
                        .child(small("Rather use this device without the PC?", cx))
                        .child(div().flex().ml(u(-16.)).child(copy)),
                )
            })
            .into_any_element()
    }

    fn typing(&self, busy: bool, cx: &mut Context<Self>) -> AnyElement {
        stack()
            .gap(u(16.))
            .child(small("Your list, downloads and settings stay on the PC, and episodes play from there.", cx))
            .child(small("Scan the QR code in the PC's Settings, Phones and TVs, with this device's camera.", cx))
            .child(
                field("pc-address", &self.address, "Or type the PC's address")
                    .labelled()
                    .help("It's beside the code.")
                    .error(self.failed.clone())
                    .tall(),
            )
            .when(self.failed == NOT_NEAR, |all| all.child(div().flex().child(android_settings())))
            .child(
                div().flex().justify_end().child(
                    button("pc-connect", if busy { "Connecting…" } else { "Connect" })
                        .main()
                        .busy(busy)
                        .on_click(cx.listener(|connect, _, _, cx| connect.begin(cx))),
                ),
            )
            .into_any_element()
    }

    fn waiting(&self, code: &SharedString, host_only: bool, cx: &mut Context<Self>) -> AnyElement {
        let look = look::of(cx).clone();
        let where_to = if host_only {
            "On the PC itself, open Yoru's Settings, then Phones and TVs. Under Pair a device, type:"
        } else {
            "In Yoru on the PC, open Settings, then Phones and TVs. Under Pair a device, type:"
        };
        stack()
            .gap(u(16.))
            .child(small(where_to, cx))
            .child(
                div()
                    .id("pc-code")
                    .role(Role::Label)
                    .aria_label(format!("The code is {code}"))
                    .w_full()
                    .py(u(16.))
                    .rounded(u(12.))
                    .bg(look.tint)
                    .text_color(look.on_tint)
                    .flex()
                    .justify_center()
                    .title_words()
                    .child(code.clone())
                    .test_support(),
            )
            .child(
                line()
                    .justify_between()
                    .child(small("Waiting for the PC…", cx))
                    .child(button("pc-stop", "Cancel").on_click(cx.listener(Self::stop))),
            )
            .into_any_element()
    }
}

impl Render for Connect {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let busy = matches!(self.stage, Stage::Asking);
        match &self.stage {
            Stage::Typing | Stage::Asking => match &self.invite {
                Some(invite) => self.scanned(invite, busy, cx),
                None => self.typing(busy, cx),
            },
            Stage::Waiting { code, host_only } => {
                let (code, host_only) = (code.clone(), *host_only);
                self.waiting(&code, host_only, cx)
            }
            Stage::Opening => small("Connected. Opening your PC's Yoru…", cx).into_any_element(),
        }
    }
}

pub fn about() -> SharedString {
    match pc::now() {
        Some(pc) => format!("Connected to {}. Your list and episodes are the PC's.", pc.name()).into(),
        None => "Use the list and episodes of Yoru on your PC, over Wi-Fi.".into(),
    }
}

pub fn alone() -> Option<Button> {
    pc::now()?;
    Some(button("pc-alone", "Use this device on its own").on_click(|_, window, cx| ask_leave(window, cx)))
}

pub fn anew() -> Option<Button> {
    pc::now()?;
    Some(button("pc-anew", "Connect again").on_click(|_, window, cx| {
        layers::close_all(window, cx);
        open(window, cx);
    }))
}

pub fn allow() -> Option<Button> {
    pc::refused().then(android_settings)
}

pub fn android_settings() -> Button {
    button("pc-allow", "Open Android settings").after("external-link").on_click(|_, _, _| {
        if let Some(shell) = shell::get() {
            (shell.app_settings)();
        }
    })
}

pub fn away() -> Option<String> {
    let name = pc::now()?.name().to_string();
    if pc::refused() {
        return Some(format!("Yoru may not use your Wi-Fi, so it can't reach your PC at {name}. {ALLOW_IT}"));
    }
    let moved = "If its address changed, scan the code on the PC again.";
    Some(format!("Your PC at {name} is off, or not on this Wi-Fi. {moved}"))
}

pub fn control() -> AnyElement {
    match pc::now() {
        Some(_) => button("pc-leave", "Disconnect").on_click(|_, window, cx| ask_leave(window, cx)),
        None => button("pc-open", "Connect").on_click(|_, window, cx| open(window, cx)),
    }
    .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASE: &str = "http://192.168.1.20:4321";

    fn told(status: PairState, token: &str, device: &str) -> Result<Pairing, Fault> {
        Ok(Pairing { status, token: token.into(), device: device.into() })
    }

    #[test]
    fn an_approved_phone_keeps_what_the_pc_gave_it() {
        let Answer::Take(pc) = answer(BASE, told(PairState::Approved, "a", "b"), &mut 0) else { panic!() };
        assert_eq!((pc.base.as_str(), pc.token.as_str(), pc.device.as_str()), (BASE, "a", "b"));
        assert!(matches!(answer(BASE, told(PairState::Approved, "", "b"), &mut 0), Answer::Stop(NOT_YORU)));
        assert!(matches!(answer(BASE, told(PairState::Expired, "", ""), &mut 0), Answer::Stop(OVER)));
        assert!(matches!(answer(BASE, told(PairState::Waiting, "", ""), &mut 0), Answer::Wait));
    }

    #[test]
    fn a_short_gap_in_the_wifi_is_waited_out() {
        let mut misses = 0;
        for _ in 1..MOST_MISSES {
            assert!(matches!(answer(BASE, Err(Fault::unreachable("")), &mut misses), Answer::Wait));
        }
        assert!(matches!(answer(BASE, told(PairState::Waiting, "", ""), &mut misses), Answer::Wait));
        assert_eq!(misses, 0);
        misses = MOST_MISSES - 1;
        assert!(matches!(answer(BASE, Err(Fault::unreachable("")), &mut misses), Answer::Stop(NOT_FOUND)));
    }

    #[test]
    fn a_used_up_key_goes_on_to_the_code() {
        let pc = opened_by(told(PairState::Approved, "a", "b"), BASE).unwrap().unwrap();
        assert_eq!((pc.base.as_str(), pc.token.as_str()), (BASE, "a"));
        assert!(opened_by(told(PairState::Expired, "", ""), BASE).unwrap().is_none());
        assert_eq!(opened_by(told(PairState::Approved, "", ""), BASE).err().as_deref(), Some(NOT_YORU));
        assert_eq!(opened_by(Err(Fault::unreachable("")), BASE).err().as_deref(), Some(NOT_FOUND));
    }

    #[test]
    fn an_answer_without_a_code_is_not_yoru() {
        assert_eq!(asked(Ok(Ask::default())).err().as_deref(), Some(NOT_YORU));
        assert_eq!(asked(Err(Fault::unreachable(""))).err().as_deref(), Some(NOT_FOUND));
    }

    #[test]
    fn a_pc_that_can_not_be_asked_is_too_old() {
        for status in [401, 404] {
            let body = br#"{"error":"invalid or missing token"}"#;
            assert_eq!(asked(Err(Fault::answered(status, body))).err().as_deref(), Some(TOO_OLD));
        }
    }
}
