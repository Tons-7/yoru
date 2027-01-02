use std::collections::BTreeSet;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui::prelude::*;
use gpui::{
    AnyElement, App, ClickEvent, Context, FocusHandle, KeyDownEvent, MouseButton, Role, SharedString, Task, Window, div,
};
use gpui_kit::TestSupportExt as _;

use super::send;
use super::strip::{Strip, Track, at, even, step};
use crate::actions::{self, Show, Thing, clock};
use crate::alerts::{BLOCKED, Blocked, blocked, look_again, settings_button};
use crate::images::picture;
use crate::look::{self, Class, Look, Words, u};
use crate::nav;
use crate::pages::settings::own;
use crate::parts::button::button;
use crate::parts::controls::{skeleton, switch};
use crate::parts::layers::At;
use crate::parts::settle::settle;
use crate::parts::{Space, TARGET, icon, on_phone, ring, ring_inside, tip};
use crate::rules::alerts::{self, NO_SHOWS, WATCHING_TOO};
use crate::rules::options::alerts_reach;
use crate::rules::schedule::Clock;
use crate::server::schedule::{AlertShow, Alerts};
use crate::state::fetching::{AlertShows, PrefsOf};
use crate::state::places::{Place, Settings, Tab};
use crate::state::store::{Look as Got, Watch, watch};

const ROW: f32 = 64.;
const SENT_FOR: Duration = Duration::from_secs(3);
const ON_CLOSE: &str = "window.on_close";
const LOST: &str = "Couldn't load the shows that alert you.";
const ONCE_OUT: &str = "The alert comes once an episode is out.";

fn coming(shows: &[AlertShow], silenced: &BTreeSet<i64>) -> usize {
    let over = |show: &AlertShow| matches!(show.status.as_str(), "FINISHED" | "CANCELLED");
    shows.iter().filter(|show| !silenced.contains(&show.anime_id) && !over(show)).count()
}

pub struct Side {
    alerts: Watch<AlertShows>,
    prefs: Watch<PrefsOf>,
    of: Option<Arc<Alerts>>,
    silenced: BTreeSet<i64>,
    busy: BTreeSet<i64>,
    sent: Option<Task<()>>,
    wrong: SharedString,
    open: bool,
    at: usize,
    focus: FocusHandle,
    strip: Strip,
    track: Track,
}

impl Side {
    pub fn new(track: &Track, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let kept = own::install(cx);
        cx.observe(&kept, |_, _, cx| cx.notify()).detach();
        cx.observe_global::<Blocked>(|side, cx| {
            side.wrong = SharedString::default();
            cx.notify();
        })
        .detach();
        look_again(cx);
        let side = Self {
            alerts: watch(AlertShows, cx),
            prefs: watch(PrefsOf(0), cx),
            of: None,
            silenced: BTreeSet::new(),
            busy: BTreeSet::new(),
            sent: None,
            wrong: SharedString::default(),
            open: false,
            at: 0,
            focus: cx.focus_handle().tab_stop(true),
            strip: Strip::new(track),
            track: track.clone(),
        };
        cx.on_focus(&side.focus, window, |side, window, cx| {
            if window.last_input_was_keyboard() {
                side.strip.show(side.at as f32 * ROW, (side.at + 1) as f32 * ROW, window, cx);
            }
            cx.notify();
        })
        .detach();
        side
    }

    pub fn off(&self, cx: &App) -> bool {
        self.prefs.data(cx).is_some_and(|prefs| prefs.word("notify.enabled") == "false")
    }

    pub fn next(&self, clock: &Clock, cx: &App) -> Option<AlertShow> {
        let shows = self.alerts.data(cx)?;
        alerts::next_alert(&shows.shows, &self.silenced, clock).cloned()
    }

    pub fn again(&self, cx: &mut App) {
        self.alerts.again(cx);
    }

    fn settle(&mut self, cx: &App) {
        let now = self.alerts.data(cx);
        let same = match (&self.of, &now) {
            (Some(old), Some(new)) => Arc::ptr_eq(old, new),
            (None, None) => true,
            _ => false,
        };
        if !same {
            self.silenced.clear();
            self.of = now;
        }
    }

    fn switch(&mut self, show: &AlertShow, cx: &mut Context<Self>) {
        let id = show.anime_id;
        if self.busy.contains(&id) || self.off(cx) {
            return;
        }
        let on = self.silenced.contains(&id);
        let view = cx.weak_entity();
        let told = move |now: bool, busy: bool, cx: &mut App| {
            let _ = view.update(cx, |side, cx| {
                if busy {
                    side.busy.insert(id)
                } else {
                    side.busy.remove(&id)
                };
                if now {
                    side.silenced.remove(&id)
                } else {
                    side.silenced.insert(id)
                };
                cx.notify();
            });
        };
        let title = show.title.clone();
        cx.defer(move |cx| send::alert(id, title, on, true, Rc::new(told), cx));
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(alerts) = self.of.clone().filter(|_| self.focus.is_focused(window)) else { return };
        let press = &event.keystroke;
        if let Some(to) = step(press, self.at, alerts.shows.len()) {
            cx.stop_propagation();
            self.at = to;
            self.strip.show(to as f32 * ROW, (to + 1) as f32 * ROW, window, cx);
            return cx.notify();
        }
        let Some(show) = alerts.shows.get(self.at) else { return };
        let plain = !press.modifiers.modified();
        match press.key.as_str() {
            "enter" if plain => {
                nav::open(Place::Show(show.anime_id), window, cx);
            }
            "space" | "a" if plain => self.switch(show, cx),
            _ if actions::opens_menu(press) => {
                let place = At::Under(self.strip.bounds_of(self.at as f32 * ROW, ROW, window));
                actions::open_menu(&Thing::Show(Show::from(show)), place, window, cx);
            }
            _ => return,
        }
        cx.stop_propagation();
    }

    fn turn(&mut self, on: bool, cx: &mut Context<Self>) {
        self.wrong = own::set(own::ALERTS, if on { "1" } else { "0" }, cx).err().unwrap_or_default();
        cx.notify();
    }

    fn test(&mut self, cx: &mut Context<Self>) {
        match send::test(cx) {
            Ok(()) => {
                self.wrong = SharedString::default();
                let wait = cx.background_executor().timer(SENT_FOR);
                self.sent = Some(cx.spawn(async move |side, cx| {
                    wait.await;
                    let _ = side.update(cx, |side, cx| {
                        side.sent = None;
                        cx.notify();
                    });
                }));
            }
            Err(why) => self.wrong = why,
        }
        cx.notify();
    }

    fn status(&self, look: &Look, cx: &Context<Self>) -> AnyElement {
        let words = |title: &'static str, hint: &'static str| {
            div()
                .flex_1()
                .min_w_0()
                .child(div().strong_words().text_color(look.text).child(title))
                .child(div().pt(u(2.)).small_words().text_color(look.muted).child(hint))
        };
        if self.off(cx) {
            let on = |_: &ClickEvent, _: &mut Window, cx: &mut App| {
                actions::pref_change(0, "notify.enabled", "true", cx).send(cx);
            };
            return card(look)
                .child(words("Alerts are off for every show", "Nothing alerts you until they're back on."))
                .child(div().pt(u(8.)).flex().child(button("alerts-on", "Turn on").main().on_click(on)))
                .into_any_element();
        }
        let on = own::alerts(cx);
        let stuck = on && blocked(cx);
        let stays = self.prefs.data(cx).is_some_and(|prefs| prefs.word(ON_CLOSE) == "tray");
        let hint = if on { alerts_reach(stays) } else { concat!(here!(This), " doesn't get alerts yet.") };
        let stop = on && !stuck && !stays && !on_phone() && self.prefs.data(cx).is_some();
        let ink = look.bad;
        let why = stuck.then(|| {
            let sign = icon("triangle-alert").flex_none().size(u(16.)).text_color(ink);
            let words = div().flex_1().min_w_0().small_words().text_color(ink).child(BLOCKED);
            div()
                .id("alerts-blocked")
                .role(Role::Status)
                .aria_label(BLOCKED)
                .pt(u(8.))
                .flex()
                .items_center()
                .gap(u(8.))
                .child(sign)
                .child(words)
                .test_support()
        });
        let settings = settings_button().filter(|_| stuck);
        let tests = on && settings.is_none() && send::can_test(cx);
        let hint = if stuck { "New episodes can't show until you allow them." } else { hint };
        let view = cx.weak_entity();
        let change = move |on: bool, _: &mut Window, cx: &mut App| {
            let _ = view.update(cx, |side, cx| side.turn(on, cx));
        };
        let line = div()
            .flex()
            .items_start()
            .gap(u(12.))
            .child(words(concat!("Alerts on ", here!()), hint))
            .child(switch("alerts-here", concat!("Alerts on ", here!()), on).on_change(change));
        let test = button("send-a-test", if self.sent.is_some() { "Sent" } else { "Send a test" })
            .plain()
            .on_click(cx.listener(|side, _, _, cx| side.test(cx)));
        card(look)
            .child(line)
            .children(why)
            .children(settings.map(|settings| div().pt(u(8.)).flex().child(settings)))
            .when(tests || stop, |all| {
                let keep = button("keep-running", "Keep Yoru running").plain().on_click(|_, window, cx| {
                    let place = Settings { tab: Some(Tab::Computer), row: ON_CLOSE.into(), ..Settings::default() };
                    nav::open(Place::Settings(place), window, cx);
                });
                all.child(
                    div()
                        .pt(u(4.))
                        .ml(u(-16.))
                        .flex()
                        .flex_wrap()
                        .when(tests, |line| line.child(test))
                        .when(stop, |line| line.child(keep)),
                )
            })
            .when(!self.wrong.is_empty(), |all| {
                let words = self.wrong.clone();
                all.child(
                    div()
                        .id("alerts-wrong")
                        .role(Role::Alert)
                        .aria_label(words.clone())
                        .pt(u(8.))
                        .small_words()
                        .text_color(look.bad)
                        .child(words),
                )
            })
            .into_any_element()
    }

    fn pill(&self, show: &AlertShow, off: bool, look: &Look, cx: &Context<Self>) -> AnyElement {
        let on = !self.silenced.contains(&show.anime_id);
        let busy = self.busy.contains(&show.anime_id);
        let (over, ink) = (look.control_hover, if on { look.accent_text } else { look.muted });
        let chosen = show.clone();
        let sign = if on { "bell-fill" } else { "bell" };
        div()
            .id(("alert", show.anime_id.unsigned_abs() as usize))
            .role(Role::Switch)
            .aria_label(SharedString::from(format!("Alert me about {}", show.title)))
            .aria_toggled(on.into())
            .tooltip(tip(if on { "Alerts are on" } else { "Alerts are off" }))
            .flex_none()
            .size(u(TARGET))
            .flex()
            .items_center()
            .justify_center()
            .rounded_full()
            .when(off || busy, |pill| pill.opacity(if off { 0.4 } else { 0.7 }))
            .when(off, |pill| pill.aria_disabled(true))
            .when(!off && !busy, |pill| {
                pill.cursor_pointer().hover(move |pill| pill.bg(over)).on_click(cx.listener(move |side, _, _, cx| {
                    cx.stop_propagation();
                    side.switch(&chosen, cx);
                }))
            })
            .child(icon(sign).size(u(18.)).text_color(ink))
            .test_support()
            .into_any_element()
    }

    fn row(
        &self,
        index: usize,
        show: &AlertShow,
        off: bool,
        lit: bool,
        clock: &Clock,
        cx: &Context<Self>,
    ) -> AnyElement {
        let look = look::of(cx);
        let (over, ring) = (look.hover_row, ring_inside(look));
        let words = alerts::show_words(show, clock);
        let (place, thing) = (Place::Show(show.anime_id), Thing::Show(Show::from(show)));
        let aside = place.clone();
        let cover = show.cover.clone().filter(|cover| !cover.is_empty()).map(SharedString::from);
        div()
            .id(("alert-show", show.anime_id.unsigned_abs() as usize))
            .role(Role::ListItem)
            .aria_label(SharedString::from(format!("{}, {words}", show.title)))
            .size_full()
            .px(u(8.))
            .flex()
            .items_center()
            .gap(u(12.))
            .rounded(u(12.))
            .cursor_pointer()
            .hover(move |row| row.bg(over))
            .when(lit && index == self.at, |row| row.aria_active_descendant().shadow(ring))
            .on_click(move |event, window, cx| {
                nav::open_as(place.clone(), nav::how(event, cx), window, cx);
            })
            .on_aux_click(move |event, window, cx| {
                if event.is_middle_click() {
                    nav::open_as(aside.clone(), nav::how(event, cx), window, cx);
                }
            })
            .on_mouse_down(MouseButton::Right, move |event, window, cx| {
                cx.stop_propagation();
                actions::open_menu(&thing, At::Point(event.position), window, cx);
            })
            .child(picture(cover).flex_none().w(u(34.)).h(u(50.)).rounded(u(6.)).bg(look.control))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(div().label_words().text_color(look.text).truncate().child(show.title.clone()))
                    .child(
                        div().small_words().text_color(look.muted).truncate().child(alerts::when_words(show, clock)),
                    ),
            )
            .child(self.pill(show, off, look, cx))
            .test_support()
            .into_any_element()
    }

    fn coming_next(&self, clock: &Clock, look: &Look, cx: &Context<Self>) -> Option<AnyElement> {
        let show = self.next(clock, cx).filter(|_| !self.off(cx))?;
        let (title, words) = (alerts::next_alert_title(&show), alerts::next_alert_words(&show, clock));
        let (over, ring) = (look.hover_row, ring(look));
        let place = Place::Show(show.anime_id);
        let aside = place.clone();
        let cover = show.cover.clone().filter(|cover| !cover.is_empty()).map(SharedString::from);
        Some(
            card(look)
                .id("next-alert")
                .role(Role::Link)
                .aria_label(SharedString::from(format!("Next alert: {title}. {words}")))
                .tab_index(0)
                .flex()
                .items_center()
                .gap(u(12.))
                .cursor_pointer()
                .hover(move |card| card.bg(over))
                .focus_visible(move |card| card.shadow(ring))
                .on_click(move |event, window, cx| {
                    nav::open_as(place.clone(), nav::how(event, cx), window, cx);
                })
                .on_aux_click(move |event, window, cx| {
                    if event.is_middle_click() {
                        nav::open_as(aside.clone(), nav::how(event, cx), window, cx);
                    }
                })
                .child(picture(cover).flex_none().w(u(42.)).h(u(62.)).rounded(u(6.)).bg(look.control))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(div().small_words().text_color(look.muted).child("Next alert"))
                        .child(div().strong_words().text_color(look.text).line_clamp(2).child(title))
                        .child(div().small_words().text_color(look.muted).child(words)),
                )
                .test_support()
                .into_any_element(),
        )
    }

    fn shows(&self, clock: &Clock, look: &Look, window: &Window, cx: &Context<Self>) -> AnyElement {
        let off = self.off(cx);
        let got = self.alerts.look(cx);
        let none = Vec::new();
        let shows = got.data().map_or(&none, |alerts| &alerts.shows);
        let title = alerts::shows_title(shows, &self.silenced, off);
        let body = match &got {
            Got::Loading => skeleton("alerts-wait").rows(ROW, (34., 50.), 4).into_any_element(),
            Got::Failed(_) | Got::Away => div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(u(12.))
                .child(div().body_words().text_color(look.body).child(LOST))
                .child(button("alerts-again", "Try again").on_click(cx.listener(|side, _, _, cx| side.again(cx))))
                .into_any_element(),
            _ if shows.is_empty() => div().body_words().text_color(look.muted).child(NO_SHOWS).into_any_element(),
            _ => {
                let tops = even(shows.len(), ROW);
                let lit = self.focus.is_focused(window) && window.last_input_was_keyboard();
                let rows: Vec<_> = self
                    .strip
                    .seen(&tops, window)
                    .map(|index| at(tops[index], ROW, self.row(index, &shows[index], off, lit, clock, cx)))
                    .collect();
                div()
                    .id("alert-shows")
                    .role(Role::List)
                    .aria_label(SharedString::from(title.clone()))
                    .track_focus(&self.focus)
                    .tab_index(0)
                    .on_key_down(cx.listener(Self::key))
                    .mx(u(-8.))
                    .child(self.strip.draw(shows.len() as f32 * ROW, rows))
                    .test_support()
                    .into_any_element()
            }
        };
        div()
            .flex()
            .flex_col()
            .gap(u(8.))
            .child(div().strong_words().text_color(look.text).child(title))
            .child(body)
            .child(div().small_words().text_color(look.muted).child(format!("{ONCE_OUT} {WATCHING_TOO}")))
            .into_any_element()
    }

    fn folded(&self, look: &Look, cx: &Context<Self>) -> AnyElement {
        let off = self.off(cx);
        let here = own::alerts(cx);
        let state = match (off, here) {
            (true, _) => "Off for every show",
            (_, true) if blocked(cx) => BLOCKED,
            (_, true) => concat!("On for ", here!()),
            _ => concat!("Off for ", here!()),
        };
        let count = self.of.as_ref().map_or(0, |alerts| coming(&alerts.shows, &self.silenced));
        let words = SharedString::from(match count {
            0 => state.to_string(),
            1 => format!("{state} · 1 show"),
            many => format!("{state} · {many} shows"),
        });
        let (over, ring) = (look.hover_row, ring(look));
        let open = self.open;
        div()
            .id("alerts-fold")
            .role(Role::Button)
            .aria_label(SharedString::from(format!("Alerts: {words}")))
            .aria_expanded(open)
            .tab_index(0)
            .min_h(u(52.))
            .px(u(16.))
            .flex()
            .items_center()
            .gap(u(12.))
            .rounded(u(12.))
            .bg(look.card)
            .when(look.outline > 0., |all| all.border_1().border_color(look.line))
            .cursor_pointer()
            .hover(move |line| line.bg(over))
            .focus_visible(move |line| line.shadow(ring))
            .on_click(cx.listener(|side, _, _, cx| {
                side.open = !side.open;
                cx.notify();
            }))
            .child(icon("bell").size(u(20.)).text_color(look.accent_text))
            .child(div().strong_words().text_color(look.text).child("Alerts"))
            .child(div().flex_1().min_w_0().truncate().body_words().text_color(look.muted).child(words))
            .child(icon(if open { "chevron-up" } else { "chevron-down" }).size(u(18.)).text_color(look.muted))
            .test_support()
            .into_any_element()
    }
}

fn card(look: &Look) -> gpui::Div {
    div()
        .w_full()
        .p(u(16.))
        .rounded(u(12.))
        .bg(look.card)
        .when(look.outline > 0., |all| all.border_1().border_color(look.line))
}

pub fn beside(space: Space) -> bool {
    matches!(space.class, Class::L | Class::XL)
}

impl Render for Side {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.settle(cx);
        let look = look::of(cx).clone();
        let clock = clock();
        let folds = !beside(Space::of(window));
        let whole = !folds || self.open;
        let count = self.of.as_ref().map_or(0, |alerts| alerts.shows.len());
        self.at = self.at.min(count.saturating_sub(1));
        let status = whole.then(|| {
            let status = self.status(&look, cx);
            self.track.hold("status-held", status, window, cx)
        });
        let all = div()
            .w_full()
            .flex()
            .flex_col()
            .gap(u(16.))
            .when(folds, |all| all.child(self.folded(&look, cx)))
            .when_some(status, |all, status| {
                all.child(status)
                    .children(self.coming_next(&clock, &look, cx))
                    .child(self.shows(&clock, &look, window, cx))
            });
        settle("alerts-side", whole, all)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_folded_line_counts_what_the_heading_counts() {
        let show = |anime_id, status: &str| AlertShow { anime_id, status: status.into(), ..AlertShow::default() };
        let shows = [show(1, "RELEASING"), show(2, "FINISHED"), show(3, "NOT_YET_RELEASED"), show(4, "RELEASING")];
        let silenced = BTreeSet::from([4]);
        assert_eq!(coming(&shows, &silenced), 2);
        assert_eq!(alerts::shows_title(&shows, &silenced, false), "Shows that alert you · 2");
    }
}
