use std::sync::Arc;

use gpui::prelude::*;
use gpui::{
    AnyWindowHandle, App, Bounds, Context, Entity, Pixels, Role, SharedString, Subscription, WeakEntity, Window,
};
use gpui::{canvas, div, fill, point, px, size};
use gpui_kit::TestSupportExt as _;
use gpui_kit::component::input::{InputEvent, InputState};

use super::bits::{Below, answer, copy, ear, gone, input, item, line, small, stack, told, typed, write};
use super::facts::{Entry, Ground};
use super::follow::Follow;
use super::own;
use super::qr::{self, Code};
use super::{act, carry};
use crate::look::{self, Words, u};
use crate::parts::button::button;
use crate::parts::card::Tone;
use crate::parts::controls::{field, setting_row};
use crate::parts::layers::{self, Question};
use crate::parts::settle::{Beneath as _, settle, under};
use crate::server::carry::Way;
use crate::server::devices::{
    Access, Approval, DeviceStatus, Firewall, Https, HttpsState, Paired, PeersFirewall, Rotated,
};
use crate::state::fetching::{AccessNow, DeviceList, FirewallNow, HttpsNow, PeersFirewallNow};
use crate::state::store::{self, Look};

const PAIR: &str = "pair-device";
const HTTPS: &str = "https";
const WALL: &str = "firewall";
const PEERS: &str = "incoming-peers";
const KNOWN: &str = "known-devices";
const QUIET: usize = 4;
const WAITING: &str = "Waiting for Windows…";
const WALL_FOOT: &str = "Windows will ask for permission. The rule only admits devices on the same local network. \
                         Still can't connect? Guest networks and routers with \"client isolation\" keep devices apart.";

fn drawn(code: Code) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds: Bounds<Pixels>, _, window, _| {
            window.paint_quad(fill(bounds, gpui::white()));
            let scale = window.scale_factor();
            let side = (code.side + 2 * QUIET) as f32;
            let one = (f32::from(bounds.size.width) * scale / side).floor().max(1.);
            let left = ((f32::from(bounds.size.width) * scale - one * side) / 2.).floor();
            let at = |cells: usize| px((left + one * (cells + QUIET) as f32) / scale);
            for (x, y, wide) in code.runs() {
                let place = bounds.origin + point(at(x), at(y));
                let area = size(px(one * wide as f32 / scale), px(one / scale));
                window.paint_quad(fill(Bounds { origin: place, size: area }, gpui::black()));
            }
        },
    )
    .size_full()
}

pub struct Pairing {
    ground: Entity<Ground>,
    made: Option<(String, Option<Code>)>,
    _ear: Subscription,
}

impl Pairing {
    pub fn new(ground: &Entity<Ground>, cx: &mut Context<Self>) -> Self {
        Self { ground: ground.clone(), made: None, _ear: ear(ground, cx) }
    }

    fn access(&self, cx: &App) -> Option<Arc<Access>> {
        self.ground.read(cx).access.data(cx).filter(|access| access.reachable && !access.urls.is_empty())
    }
}

impl Below for Pairing {
    fn empty(&self, cx: &App) -> bool {
        self.access(cx).is_none()
    }
}

impl Render for Pairing {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = look::of(cx).clone();
        let Some(access) = self.access(cx) else { return stack() };
        let first = access.urls[0].clone();
        if self.made.as_ref().is_none_or(|(url, _)| *url != first) {
            let code = qr::encode(&first);
            self.made = Some((first, code));
        }
        let code = self.made.as_ref().and_then(|(_, code)| code.clone());
        let links = access.urls.iter().enumerate().map(|(at, url)| {
            line()
                .flex_nowrap()
                .child(div().flex_1().min_w_0().truncate().body_words().text_color(look.accent_text).child(url.clone()))
                .child(copy(("copy-link", at), "Copy", url.clone()).plain())
        });
        stack().child(
            line()
                .gap(u(20.))
                .items_center()
                .children(code.map(|code| {
                    div()
                        .id("pairing-code")
                        .role(Role::Image)
                        .aria_label("Pairing QR code")
                        .flex_none()
                        .size(u(176.))
                        .rounded(u(8.))
                        .overflow_hidden()
                        .bg(gpui::white())
                        .child(drawn(code))
                        .test_support()
                }))
                .child(stack().flex_1().min_w(u(260.)).children(links)),
        )
    }
}

fn whole_code(typed: &str) -> bool {
    typed.chars().filter(|letter| !letter.is_whitespace() && *letter != '-').count() == 6
}

pub struct Pair {
    code: Entity<InputState>,
    _ears: [Subscription; 2],
}

impl Pair {
    pub fn new(ground: &Entity<Ground>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let code = input("K7Q-2MX", "", window, cx);
        code.update(cx, |code, cx| {
            code.set_validator(|text: &str, _: &mut App| text.chars().count() <= 8, cx);
        });
        let typing = cx.subscribe_in(&code, window, |pair: &mut Self, _, event: &InputEvent, window, cx| match event {
            InputEvent::PressEnter { .. } => pair.send(window, cx),
            InputEvent::Change => {
                let words = pair.code.read(cx).value();
                let upper = words.to_uppercase();
                if *words != upper {
                    write(&pair.code, upper, window, cx);
                }
                cx.notify();
            }
            _ => {}
        });
        Self { code, _ears: [typing, ear(ground, cx)] }
    }

    fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let code = typed(&self.code, cx);
        if whole_code(&code) && !own::busy(PAIR, cx) {
            pair_with(code, false, cx.weak_entity(), window.window_handle(), cx);
        }
    }
}

fn pair_with(code: String, confirm: bool, view: WeakEntity<Pair>, handle: AnyWindowHandle, cx: &mut App) {
    let sent = code.clone();
    let took = move |got: &Paired, cx: &mut App| {
        let (got, view, code) = (got.clone(), view.clone(), code.clone());
        let _ = handle.update(cx, |_, window, cx| {
            if let Some(question) = copies(&got) {
                let run = move |window: &mut Window, cx: &mut App| {
                    pair_with(code.clone(), true, view.clone(), window.window_handle(), cx);
                };
                return layers::ask(question, run, window, cx);
            }
            match got.carry {
                Way::Give => own::done(PAIR, cx),
                _ => own::tell(PAIR, paired_words(&got), cx),
            }
            let _ = view.update(cx, |pair, cx| write(&pair.code, "", window, cx));
            if got.carry == Way::Give {
                carry::receive(window, cx);
            }
        });
    };
    act::ask_yoru(PAIR, move |yoru| yoru.pair_device(&sent, confirm), took, cx);
}

fn copies(got: &Paired) -> Option<Question> {
    let device = carry::device(&got.paired);
    let (title, words, yes) = match got.carry {
        _ if got.allowed => return None,
        Way::Take => (
            format!("Copy this Yoru's setup to {device}?"),
            "It gets your release sites, AniList sign-in, settings and list. Only do this for your own device.",
            "Copy",
        ),
        Way::Give => (
            format!("Take the setup from {device}?"),
            "You pick what to copy when it arrives. Nothing changes before that.",
            "Continue",
        ),
        Way::Other => return None,
    };
    Some(Question { title: title.into(), words: words.into(), yes: yes.into(), no: "Cancel".into(), red: false })
}

fn paired_words(got: &Paired) -> String {
    let device = carry::device(&got.paired);
    match got.carry {
        Way::Take => format!("Allowed. Pick what to copy on {device}."),
        Way::Give | Way::Other => format!("Paired {}.", got.paired),
    }
}

impl Render for Pair {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let busy = own::busy(PAIR, cx);
        let short = !whole_code(&typed(&self.code, cx));
        let short = short.then(|| SharedString::from("Type the 6 letters the device shows"));
        stack()
            .child(
                line().child(field("pair-code", &self.code, "The code the device shows").width(150.)).child(
                    button("pair", if busy { "Pairing…" } else { "Pair" })
                        .main()
                        .busy(busy)
                        .off(gone(cx).or(short))
                        .on_click(cx.listener(|pair, _, window, cx| pair.send(window, cx))),
                ),
            )
            .beneath(under("answer", 8., answer(PAIR, cx)))
    }
}

pub fn proxy(ground: &Entity<Ground>, cx: &App) -> Option<impl IntoElement + use<>> {
    let look = look::of(cx);
    let access = ground.read(cx).access.data(cx)?;
    let site = access.proxy.as_ref().map(|proxy| proxy.site.clone()).filter(|site| !site.is_empty())?;
    let link = format!("{site}/?token={}", access.token);
    Some(
        line()
            .flex_nowrap()
            .child(div().flex_1().min_w_0().truncate().body_words().text_color(look.accent_text).child(link.clone()))
            .child(copy("copy-proxy", "Copy", link).plain()),
    )
}

fn short_name(name: &str) -> String {
    let name = name.trim().to_lowercase();
    name.strip_suffix(".duckdns.org").unwrap_or(&name).to_string()
}

fn renames(saved: &str, typed: &str) -> bool {
    !saved.is_empty() && !typed.trim().is_empty() && short_name(saved) != short_name(typed)
}

fn took_https(got: &Https, cx: &mut App) {
    let got = got.clone();
    store::amend::<HttpsNow>(move |_, now| *now = got.clone(), cx);
}

pub struct Duck {
    ground: Entity<Ground>,
    editing: bool,
    domain: Entity<InputState>,
    token: Entity<InputState>,
    _ears: Vec<Subscription>,
}

impl Duck {
    pub fn new(ground: &Entity<Ground>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let domain = input("myyoru.duckdns.org", "", window, cx);
        let token = input("Token from duckdns.org", "", window, cx);
        token.update(cx, |input, cx| input.set_masked(true, window, cx));
        let mut ears = vec![ear(ground, cx)];
        for typed in [&domain, &token] {
            ears.push(cx.subscribe(typed, |duck: &mut Self, _, event: &InputEvent, cx| match event {
                InputEvent::PressEnter { .. } => duck.save(cx),
                InputEvent::Change => cx.notify(),
                _ => {}
            }));
        }
        Self { ground: ground.clone(), editing: false, domain, token, _ears: ears }
    }

    fn turn(&mut self, editing: bool, saved: &str, window: &mut Window, cx: &mut Context<Self>) {
        own::done(HTTPS, cx);
        self.editing = editing;
        write(&self.domain, if editing { saved.to_string() } else { String::new() }, window, cx);
        write(&self.token, "", window, cx);
        let empty = if editing { "Token (blank keeps the saved one)" } else { "Token from duckdns.org" };
        self.token.update(cx, |input, cx| input.set_placeholder(empty, window, cx));
        if editing {
            self.domain.update(cx, |input, cx| input.focus(window, cx));
        }
        cx.notify();
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        let (domain, token) = (typed(&self.domain, cx), typed(&self.token, cx));
        if domain.is_empty() || own::busy(HTTPS, cx) {
            return;
        }
        let (view, ground) = (cx.weak_entity(), self.ground.downgrade());
        let took = move |got: &Https, cx: &mut App| {
            took_https(got, cx);
            let _ = view.update(cx, |duck, cx| {
                duck.editing = false;
                cx.notify();
            });
            let _ = ground.update(cx, |ground, cx| ground.access.again(cx));
        };
        act::ask_yoru(HTTPS, move |yoru| yoru.set_https(&domain, &token), took, cx);
    }

    fn check(&self, cx: &mut App) {
        let ground = self.ground.downgrade();
        let took = move |got: &Https, cx: &mut App| {
            took_https(got, cx);
            let _ = ground.update(cx, |ground, cx| ground.access.again(cx));
        };
        act::ask_yoru(HTTPS, |yoru| yoru.check_https(), took, cx);
    }

    fn turn_off(&self, window: &mut Window, cx: &mut App) {
        let words = "Phones that installed Yoru as an app stop working until it is set up again. Episodes saved on \
                     them stay at that address, so remove those first.";
        let ground = self.ground.downgrade();
        let run = move |_: &mut Window, cx: &mut App| {
            let ground = ground.clone();
            let took = move |got: &Https, cx: &mut App| {
                took_https(got, cx);
                let _ = ground.update(cx, |ground, cx| ground.access.again(cx));
            };
            act::ask_yoru(HTTPS, |yoru| yoru.set_https("", ""), took, cx);
        };
        act::sure("Turn off the secure address?", words, "Turn off HTTPS", run, window, cx);
    }
}

impl Render for Duck {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (busy, off) = (own::busy(HTTPS, cx), gone(cx));
        let watch = self.ground.read(cx).https.as_ref();
        let Some(https) = watch.and_then(|https| https.data(cx)) else {
            let failed = watch.is_some_and(|https| matches!(https.look(cx), Look::Failed(_)));
            return stack().when(failed, |all| {
                all.child(line().child(button("https-again", "Try again").off(off).on_click(cx.listener(
                    |duck, _, _, cx| {
                        duck.ground.update(cx, |ground, cx| {
                            if let Some(https) = &ground.https {
                                https.again(cx);
                            }
                        });
                    },
                ))))
            });
        };
        let nothing = https.state == HttpsState::Off;
        if !(nothing && https.own.is_empty() || self.editing) {
            let blocked = https.state == HttpsState::Ready && https.at_home == Some(false);
            let saved = https.domain.clone();
            let status =
                stack()
                    .when(!nothing, |all| {
                        all.child(
                            line()
                                .when(blocked, |all| {
                                    all.child(
                                        button("https-check", if busy { "Checking…" } else { "Check again" })
                                            .main()
                                            .busy(busy)
                                            .off(off.clone())
                                            .on_click(cx.listener(|duck, _, _, cx| duck.check(cx))),
                                    )
                                })
                                .child(button("https-change", "Change").off(off.clone()).on_click(
                                    cx.listener(move |duck, _, window, cx| duck.turn(true, &saved, window, cx)),
                                ))
                                .child(
                                    button("https-off", "Turn off")
                                        .plain()
                                        .off(off)
                                        .on_click(cx.listener(|duck, _, window, cx| duck.turn_off(window, cx))),
                                ),
                        )
                    })
                    .beneath(under("answer", if nothing { 0. } else { 8. }, answer(HTTPS, cx)));
            return stack().child(settle("duck", false, status));
        }
        let name = typed(&self.domain, cx);
        let empty = name.is_empty().then(|| SharedString::from("Type the name first"));
        let warns = (self.editing && renames(&https.domain, &name)).then(|| {
            format!(
                "Phones that installed Yoru from {} stop working. Scan the code again on each one. Episodes saved on \
                 them stay at the old address, so remove those first.",
                https.domain
            )
        });
        let form = stack()
            .child(
                line()
                    .child(div().flex_1().min_w(u(200.)).child(field("duck-name", &self.domain, "DuckDNS name")))
                    .child(div().flex_1().min_w(u(200.)).child(field("duck-token", &self.token, "DuckDNS token"))),
            )
            .child(
                line()
                    .child(
                        button("duck-save", if busy { "Saving…" } else { "Save" })
                            .main()
                            .busy(busy)
                            .off(off.or(empty))
                            .on_click(cx.listener(|duck, _, _, cx| duck.save(cx))),
                    )
                    .when(self.editing, |all| {
                        all.child(
                            button("duck-cancel", "Cancel")
                                .plain()
                                .on_click(cx.listener(|duck, _, window, cx| duck.turn(false, "", window, cx))),
                        )
                    })
                    .child(
                        button("duck-site", "duckdns.org")
                            .plain()
                            .after("external-link")
                            .on_click(|_, _, cx| cx.open_url("https://www.duckdns.org")),
                    ),
            )
            .beneath(under("warns", 8., warns.map(|words| told("duck-rename", Tone::Wait, words, cx))))
            .child(under("answer", 8., answer(HTTPS, cx)));
        stack().child(settle("duck", true, form))
    }
}

pub struct Wall {
    ground: Entity<Ground>,
    also_public: bool,
    _ear: Subscription,
}

fn public(firewall: &Firewall) -> bool {
    firewall.status.networks.iter().any(|network| network.category == "Public")
}

impl Wall {
    pub fn new(ground: &Entity<Ground>, cx: &mut Context<Self>) -> Self {
        Self { ground: ground.clone(), also_public: false, _ear: ear(ground, cx) }
    }

    fn now(&self, cx: &App) -> Option<Arc<Firewall>> {
        self.ground.read(cx).firewall.as_ref()?.data(cx)
    }

    fn allow(&self, cx: &mut App) {
        let (also_public, ground) = (self.also_public, self.ground.downgrade());
        let took = move |got: &Firewall, cx: &mut App| {
            let got = got.clone();
            store::amend::<FirewallNow>(move |_, now| *now = got.clone(), cx);
            let _ = ground.update(cx, |ground, cx| ground.look_at_firewall(cx));
        };
        act::ask_yoru(WALL, move |yoru| yoru.allow_through_firewall(also_public), took, cx);
    }
}

impl Below for Wall {
    fn empty(&self, cx: &App) -> bool {
        self.now(cx).is_some_and(|firewall| !firewall.status.supported)
    }
}

impl Render for Wall {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.empty(cx) {
            return stack();
        }
        let firewall = self.now(cx);
        let (busy, off) = (own::busy(WALL, cx), gone(cx));
        if firewall.as_ref().is_some_and(|firewall| firewall.reachable) {
            return stack().child(told("firewall-open", Tone::Good, "Allowed.", cx)).child(small(WALL_FOOT, cx));
        }
        let public = firewall.as_deref().is_some_and(public);
        let view = cx.entity();
        stack()
            .child(
                line()
                    .child(
                        button("firewall-allow", if busy { WAITING } else { "Allow through Windows Firewall" })
                            .main()
                            .busy(busy)
                            .off(off.clone())
                            .on_click(cx.listener(|wall, _, _, cx| wall.allow(cx))),
                    )
                    .when(public, |all| {
                        all.child(button("firewall-networks", "Open network settings").off(off.clone()).on_click(
                            |_, _, cx| act::ask_yoru(WALL, |yoru| yoru.open_network_settings(), |_, _| {}, cx),
                        ))
                    })
                    .child(button("firewall-check", "Check again").plain().off(off).on_click(cx.listener(
                        |wall, _, _, cx| {
                            wall.ground.update(cx, |ground, cx| {
                                if let Some(firewall) = &ground.firewall {
                                    firewall.again(cx);
                                }
                            });
                        },
                    ))),
            )
            .when(public, |all| {
                all.child(
                    div().mx(u(-16.)).child(
                        setting_row("firewall-public", "Also allow on Public networks")
                            .help("Cafés and hotels. The link's token still keeps strangers out.")
                            .switch(self.also_public, move |on, _, cx| {
                                view.update(cx, |wall, cx| {
                                    wall.also_public = on;
                                    cx.notify();
                                });
                            }),
                    ),
                )
            })
            .beneath(under("answer", 8., answer(WALL, cx)))
            .when(firewall.is_some(), |all| all.child(small(WALL_FOOT, cx).pt(u(8.))))
    }
}

pub fn peers(entry: &Entry, ground: &Entity<Ground>, cx: &App) -> Option<gpui::AnyElement> {
    let peers = ground.read(cx).peers.as_ref()?.data(cx)?;
    if !peers.status.supported {
        return None;
    }
    if peers.allowed && peers.using != 0 && peers.using != peers.port {
        return None;
    }
    if peers.allowed {
        return Some(div().label_words().text_color(look::of(cx).good).child("Allowed").into_any_element());
    }
    let words = if entry.busy { WAITING } else { "Allow" };
    let ground = ground.downgrade();
    let allow = move |_: &gpui::ClickEvent, _: &mut Window, cx: &mut App| {
        let ground = ground.clone();
        let took = move |got: &PeersFirewall, cx: &mut App| {
            let got = got.clone();
            store::amend::<PeersFirewallNow>(move |_, now| *now = got.clone(), cx);
            let _ = ground.update(cx, |ground, cx| ground.look_at_firewall(cx));
        };
        act::ask_yoru(PEERS, |yoru| yoru.allow_peers(), took, cx);
    };
    Some(button("peers-allow", words).busy(entry.busy).off(gone(cx)).on_click(allow).into_any_element())
}

fn decide(id: &str, allow: Option<bool>, cx: &mut App) {
    let (device, kept) = (id.to_string(), id.to_string());
    let took = move |_: &(), cx: &mut App| {
        let id = kept.clone();
        let change = move |_: &DeviceList, now: &mut crate::server::devices::Devices| match allow {
            None => now.devices.retain(|device| device.id != id),
            Some(allow) => {
                for device in now.devices.iter_mut().filter(|device| device.id == id) {
                    device.status = if allow { DeviceStatus::Approved } else { DeviceStatus::Denied };
                }
            }
        };
        store::amend::<DeviceList>(change, cx);
    };
    let run = move |yoru: &crate::server::Client| match allow {
        Some(allow) => yoru.decide_device(&device, allow),
        None => yoru.remove_device(&device),
    };
    act::ask_yoru(KNOWN, run, took, cx);
}

pub fn known(entry: &Entry, ground: &Entity<Ground>, cx: &App) -> impl IntoElement + use<> {
    let off = gone(cx).or_else(|| entry.busy.then(|| "Saving…".into()));
    let devices = ground.read(cx).devices.as_ref().and_then(|devices| devices.data(cx));
    let asks = devices.as_ref().is_some_and(|devices| devices.mode != Approval::Never);
    let status = |id: &str| {
        let mut all = devices.iter().flat_map(|devices| &devices.devices);
        all.find(|device| device.id == id).map(|device| device.status.clone())
    };
    let rows: Vec<_> = entry
        .lines
        .iter()
        .filter_map(|line| {
            let status = status(&line.id)?;
            let pending = status == DeviceStatus::Pending;
            let accept = !matches!(status, DeviceStatus::Approved | DeviceStatus::Lapsed);
            let (yes, no, name) = (line.id.clone(), line.id.clone(), line.title.clone());
            let asked = line.title.clone();
            let key = |part: &str| SharedString::from(format!("{part}-{}", line.id));
            let said = if pending { "Decline" } else { "Remove" };
            let row = item(key("device"), line.title.clone(), line.about.clone(), cx)
                .when(accept, |row| {
                    let made = button(key("accept"), "Accept").name(format!("Accept {name}")).off(off.clone());
                    let made = if pending { made.main() } else { made };
                    row.child(made.on_click(move |_, _, cx| decide(&yes, Some(true), cx)))
                })
                .child(button(key("remove"), said).plain().name(format!("{said} {name}")).off(off.clone()).on_click(
                    move |_, window, cx| {
                        let id = no.clone();
                        let run = move |_: &mut Window, cx: &mut App| {
                            decide(&id, pending.then_some(false), cx);
                        };
                        let (title, words) = if pending {
                            ("Decline this device?", format!("{asked} doesn't get in."))
                        } else if asks {
                            ("Remove this device?", format!("{asked} has to ask again to get in."))
                        } else {
                            let words = "can still get in with the link. To shut it out, sign out all devices.";
                            ("Remove this device?", format!("{asked} {words}"))
                        };
                        act::sure(title, words, said, run, window, cx);
                    },
                ));
            Some(row)
        })
        .collect();
    let nothing = rows.is_empty().then(|| if asks { "No device has asked yet." } else { "No device is remembered." });
    let rows = Follow::each(ground.read(cx).follow.as_ref(), "device", rows, cx);
    stack().gap(u(0.)).children(rows).children(nothing.map(|words| small(words, cx)))
}

pub fn sign_out(entry: &Entry, cx: &App) -> impl IntoElement + use<> {
    button("sign-out-all", "Sign out all devices").busy(entry.busy).off(gone(cx)).on_click(|_, window, cx| {
        let words = "Every phone and TV that has the link has to pair again.";
        let run = |_: &mut Window, cx: &mut App| {
            let took = |got: &Rotated, cx: &mut App| {
                let got = got.clone();
                let change = move |_: &AccessNow, now: &mut crate::server::devices::Access| {
                    (now.token, now.urls) = (got.token.clone(), got.urls.clone());
                };
                store::amend::<AccessNow>(change, cx);
                own::tell("paired-devices", "Every device was signed out. Scan the new code to pair again.", cx);
            };
            act::ask_yoru("paired-devices", |yoru| yoru.change_link(), took, cx);
        };
        act::sure("Sign out all devices?", words, "Sign them out", run, window, cx);
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_code_is_whole_with_or_without_its_dash() {
        assert!(whole_code("K7Q-2MX") && whole_code("k7q2mx") && whole_code("K7Q 2MX"));
        assert!(!whole_code("K7Q-2M") && !whole_code(""));
    }

    #[test]
    fn a_copied_setup_is_asked_about_before_it_leaves_or_lands() {
        let got = |carry, allowed| Paired { paired: "Yoru app on Android".into(), carry, allowed };
        let title = |got: &Paired| copies(got).map(|question| question.title.to_string());
        assert_eq!(title(&got(Way::Take, false)).unwrap(), "Copy this Yoru's setup to the Android device?");
        assert_eq!(title(&got(Way::Give, false)).unwrap(), "Take the setup from the Android device?");
        assert!(copies(&got(Way::Take, true)).is_none() && copies(&got(Way::Other, false)).is_none());
        assert_eq!(paired_words(&got(Way::Take, true)), "Allowed. Pick what to copy on the Android device.");
        assert_eq!(paired_words(&got(Way::Other, false)), "Paired Yoru app on Android.");
    }

    #[test]
    fn only_another_name_breaks_phones() {
        assert!(!renames("mine.duckdns.org", "Mine "));
        assert!(!renames("mine.duckdns.org", ""));
        assert!(!renames("", "mine"));
        assert!(renames("mine.duckdns.org", "other.duckdns.org"));
    }
}
