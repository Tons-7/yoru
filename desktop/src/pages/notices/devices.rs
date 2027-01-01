use std::time::{Duration, Instant};

use gpui::prelude::*;
use gpui::{AnyElement, App, Context, FocusHandle, MouseButton, Role, SharedString, Window, div};
use gpui_kit::TestSupportExt as _;

use crate::look::{self, Look, Words, u};
use crate::parts::button::button;
use crate::parts::settle::arrives;
use crate::parts::{below, icon};
use crate::server::devices::{Access, Approval, Device, DeviceStatus, Devices};
use crate::state::fetching::{AccessNow, DeviceList};
use crate::state::store::{Change, Watch, watch};

const SHOWN: usize = 3;
const WIDE: f32 = 340.;
const RISES: f32 = 12.;
const GUARD: Duration = Duration::from_millis(500);

fn waiting(devices: Option<&Devices>, access: Option<&Access>) -> Vec<Device> {
    let asks = access.is_some_and(|access| access.host);
    let devices = devices.filter(|devices| asks && devices.mode != Approval::Never);
    let pending = |device: &&Device| device.status == DeviceStatus::Pending;
    devices.into_iter().flat_map(|devices| &devices.devices).filter(pending).cloned().collect()
}

fn from(device: &Device) -> &str {
    if device.addr.is_empty() { "through a proxy" } else { &device.addr }
}

pub struct DeviceCards {
    devices: Watch<DeviceList>,
    access: Watch<AccessNow>,
    shown: Vec<String>,
    last: Vec<Device>,
    since: Instant,
    declining: Option<String>,
    sending: Option<String>,
    wrong: Option<(String, SharedString)>,
    by_key: bool,
    focus: FocusHandle,
    inside: bool,
}

impl DeviceCards {
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self {
            devices: watch(DeviceList, cx),
            access: watch(AccessNow, cx),
            shown: Vec::new(),
            last: Vec::new(),
            since: Instant::now(),
            declining: None,
            sending: None,
            wrong: None,
            by_key: false,
            focus: cx.focus_handle(),
            inside: false,
        }
    }

    pub fn inside(cx: &mut Context<Self>) -> Self {
        Self { inside: true, ..Self::new(cx) }
    }

    pub fn any(&self, cx: &App) -> bool {
        !waiting(self.devices.data(cx).as_deref(), self.access.data(cx).as_deref()).is_empty()
    }

    fn settle(&mut self, waiting: &[Device], window: &mut Window, cx: &mut Context<Self>) {
        let now: Vec<String> = waiting.iter().map(|device| device.id.clone()).collect();
        if now == self.shown {
            return;
        }
        self.shown = now;
        self.since = Instant::now();
        let gone = |id: &String| !self.shown.contains(id);
        self.declining = self.declining.take().filter(|id| !gone(id));
        self.wrong = self.wrong.take().filter(|(id, _)| !gone(id));
        if std::mem::take(&mut self.by_key) && !self.shown.is_empty() {
            self.focus.focus(window, cx);
        }
    }

    fn early(&self) -> bool {
        self.since.elapsed() < GUARD
    }

    fn answer(&mut self, id: &str, allow: bool, window: &Window, cx: &mut Context<Self>) {
        if self.early() || self.sending.is_some() {
            return;
        }
        self.by_key = window.last_input_was_keyboard();
        self.sending = Some(id.into());
        self.wrong = None;
        let (asked, shown, failed) = (id.to_string(), id.to_string(), id.to_string());
        let status = if allow { DeviceStatus::Approved } else { DeviceStatus::Denied };
        let (good, bad) = (cx.weak_entity(), cx.weak_entity());
        Change::new(move |yoru| yoru.decide_device(&asked, allow))
            .show::<DeviceList>(move |_, devices| {
                let ours = devices.devices.iter_mut().filter(|device| device.id == shown);
                ours.for_each(|device| device.status = status);
            })
            .then(move |_, cx| {
                good.update(cx, |cards, cx| cards.answered(None, cx)).ok();
            })
            .otherwise(move |fault, cx| {
                let wrong = (failed.clone(), SharedString::from(fault.words.clone()));
                bad.update(cx, |cards, cx| cards.answered(Some(wrong), cx)).ok();
            })
            .send(cx);
        cx.notify();
    }

    fn answered(&mut self, wrong: Option<(String, SharedString)>, cx: &mut Context<Self>) {
        self.sending = None;
        self.declining = None;
        self.by_key = self.by_key && wrong.is_none();
        self.wrong = wrong;
        cx.notify();
    }

    fn turn(&mut self, declining: Option<String>, cx: &mut Context<Self>) {
        if !self.early() {
            self.declining = declining;
            cx.notify();
        }
    }

    fn card(&self, at: usize, device: &Device, look: &Look, cx: &Context<Self>) -> AnyElement {
        let busy = self.sending.is_some();
        let sending = self.sending.as_ref() == Some(&device.id);
        let (yes, no, ask) = (device.id.clone(), device.id.clone(), device.id.clone());
        let line = format!("{} · {}", device.name, from(device));
        let buttons = if self.declining.as_ref() == Some(&device.id) {
            [
                button(("decline-yes", at), "Decline")
                    .full_red()
                    .busy(sending)
                    .name(format!("Decline {}", device.name))
                    .on_click(cx.listener(move |cards, _, window, cx| cards.answer(&no, false, window, cx))),
                button(("decline-no", at), "Cancel")
                    .plain()
                    .on_click(cx.listener(|cards, _, _, cx| cards.turn(None, cx))),
            ]
        } else {
            [
                button(("accept", at), "Accept")
                    .main()
                    .busy(sending)
                    .off((busy && !sending).then(SharedString::default))
                    .name(format!("Accept {}", device.name))
                    .on_click(cx.listener(move |cards, _, window, cx| cards.answer(&yes, true, window, cx))),
                button(("decline", at), "Decline")
                    .off(busy.then(SharedString::default))
                    .name(format!("Decline {}", device.name))
                    .on_click(cx.listener(move |cards, _, _, cx| cards.turn(Some(ask.clone()), cx))),
            ]
        };
        let wrong = self.wrong.as_ref().filter(|(id, _)| *id == device.id).map(|(_, words)| words.clone());
        let mark = icon("smartphone").size(u(20.)).mt(u(1.)).text_color(look.accent_text);
        div()
            .id(("device", at))
            .role(Role::Alert)
            .aria_label(SharedString::from(format!("A device wants to use Yoru: {line}")))
            .when(at == 0, |card| card.track_focus(&self.focus))
            .w_full()
            .p(u(16.))
            .flex()
            .gap(u(12.))
            .rounded(u(12.))
            .map(|card| match self.inside {
                true => card.bg(look.card),
                false => card.bg(look.float).border_1().border_color(look.line).shadow(look.floating()),
            })
            .child(mark)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(div().strong_words().text_color(look.text).child("A device wants to use Yoru"))
                    .child(div().pt(u(2.)).small_words().text_color(look.muted).child(line))
                    .child(div().pt(u(8.)).flex().flex_wrap().gap(u(8.)).children(buttons))
                    .children(wrong.map(|words| {
                        div()
                            .id("wrong")
                            .role(Role::Alert)
                            .aria_label(words.clone())
                            .pt(u(4.))
                            .small_words()
                            .text_color(look.bad)
                            .child(words)
                    })),
            )
            .test_support()
            .into_any_element()
    }
}

impl Render for DeviceCards {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let waiting = waiting(self.devices.data(cx).as_deref(), self.access.data(cx).as_deref());
        self.settle(&waiting, window, cx);
        let on = !waiting.is_empty();
        let part = if self.inside { 1. } else { arrives("device-cards", on, window, cx) };
        if !on && (self.inside || part == 0.) {
            self.last.clear();
            return div();
        }
        if on {
            self.last = waiting;
        }
        let waiting = &self.last;
        let look = look::of(cx).clone();
        let shown = if self.inside { 1 } else { SHOWN };
        let cards: Vec<_> =
            waiting.iter().take(shown).enumerate().map(|(at, device)| self.card(at, device, &look, cx)).collect();
        let more = waiting.len().saturating_sub(shown);
        div()
            .flex()
            .flex_col()
            .gap(u(8.))
            .map(|all| match self.inside {
                true => all.w_full(),
                false => all
                    .absolute()
                    .right(u(16.))
                    .bottom(u(16. + below(cx) - RISES * (1. - part)))
                    .w(u(WIDE))
                    .opacity(part)
                    .occlude()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()),
            })
            .children(cards)
            .when(more > 0, |all| {
                let words = format!("+{more} more waiting");
                let chip = div().px(u(12.)).py(u(4.)).rounded_full().bg(look.float).small_words();
                all.child(div().flex().justify_end().child(chip.text_color(look.body).child(words)))
            })
            .when(!on, |all| all.child(div().absolute().inset_0().occlude()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asked(id: &str, status: DeviceStatus) -> Device {
        Device { id: id.into(), status, ..Device::default() }
    }

    #[test]
    fn only_the_pc_yoru_runs_on_is_asked() {
        let devices = |mode| Devices {
            mode,
            devices: vec![asked("a", DeviceStatus::Pending), asked("b", DeviceStatus::Approved)],
            ..Devices::default()
        };
        let host = Access { host: true, ..Access::default() };
        let ids = |devices: &Devices, access: &Access| -> Vec<String> {
            waiting(Some(devices), Some(access)).into_iter().map(|device| device.id).collect()
        };
        assert_eq!(ids(&devices(Approval::Once), &host), ["a"]);
        assert!(ids(&devices(Approval::Never), &host).is_empty());
        assert!(ids(&devices(Approval::Once), &Access::default()).is_empty());
        assert!(waiting(None, Some(&host)).is_empty());
    }

    #[test]
    fn a_device_without_an_address_came_through_a_proxy() {
        assert_eq!(from(&asked("a", DeviceStatus::Pending)), "through a proxy");
        assert_eq!(from(&Device { addr: "10.0.0.4".into(), ..Device::default() }), "10.0.0.4");
    }
}
