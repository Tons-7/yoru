use gpui::prelude::*;
use gpui::{App, Context, FocusHandle, KeyDownEvent, Role, SharedString, Window, div, relative};
use gpui_kit::TestSupportExt as _;

use super::lay::episodes_of;
use crate::look::{self, Words, u};
use crate::nav;
use crate::pages::library::views;
use crate::parts::button::button;
use crate::parts::settle::settle;
use crate::parts::{icon, ring, tip};
use crate::rules::schedule::{Bar, day_bars, hours, last_day_label, watch_time_tiles};
use crate::server::library::WatchTime;
use crate::state::fetching::TimeWatched;
use crate::state::places::Place;
use crate::state::store::{Look, Watch, watch};

const BARS: f32 = 64.;

pub struct Time {
    told: Watch<TimeWatched>,
    picked: Option<usize>,
    open: bool,
    pub narrow: bool,
    pub flat: bool,
    focus: FocusHandle,
}

fn walked(key: &str, at: usize, last: usize) -> Option<usize> {
    Some(match key {
        "left" => at.saturating_sub(1),
        "right" => (at + 1).min(last),
        "home" => 0,
        "end" => last,
        _ => return None,
    })
}

impl Time {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let (told, focus) = (watch(TimeWatched, cx), cx.focus_handle());
        Self { told, picked: None, open: false, narrow: false, flat: false, focus }
    }

    pub fn again(&self, cx: &mut Context<Self>) {
        self.told.again(cx);
    }

    pub fn there(&self, cx: &App) -> bool {
        let seen = self.told.look(cx);
        matches!(seen, Look::Failed(_)) || seen.data().is_some_and(|told| told.total_seconds > 0.)
    }

    fn key(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let count = self.told.data(cx).map_or(0, |told| told.days.len());
        if event.keystroke.modifiers.modified() || count == 0 {
            return;
        }
        let last = count - 1;
        let at = self.picked.unwrap_or(last).min(last);
        let to = match event.keystroke.key.as_str() {
            "enter" | "space" if self.picked.is_some() => None,
            "enter" | "space" => Some(last),
            key => match walked(key, at, last) {
                None => return,
                to => to,
            },
        };
        cx.stop_propagation();
        self.picked = to;
        cx.notify();
    }

    fn bars(&self, told: &WatchTime, window: &Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let look = look::of(cx).clone();
        let bars = day_bars(told);
        let last = bars.len().saturating_sub(1);
        let picked = self.picked.filter(|at| *at <= last);
        let spoken = match picked.and_then(|at| bars.get(at)) {
            Some(bar) => format!("Watch time, last 30 days. {}", bar.text),
            None => "Watch time, last 30 days. Arrow keys go through the days".into(),
        };
        let here = self.focus.is_focused(window) && window.last_input_was_keyboard();
        let one = |(at, bar): (usize, &Bar)| {
            let ink = match (bar.empty, at == last) {
                (true, _) => look.control,
                (_, true) => look.accent,
                _ => look.accent.opacity(0.7),
            };
            let on = picked == Some(at);
            div()
                .id(("day", at))
                .role(Role::Button)
                .aria_label(SharedString::from(bar.text.clone()))
                .aria_selected(on)
                .h_full()
                .flex_1()
                .min_w_0()
                .px(u(1.))
                .flex()
                .items_end()
                .cursor_pointer()
                .tooltip(tip(bar.text.clone()))
                .on_click(cx.listener(move |time, _, _, cx| {
                    time.picked = if time.picked == Some(at) { None } else { Some(at) };
                    cx.notify();
                }))
                .child(
                    div()
                        .w_full()
                        .h(relative((bar.height / 100.) as f32))
                        .rounded(u(2.))
                        .bg(ink)
                        .when(on, |bar| bar.border_2().border_color(look.text)),
                )
                .test_support()
        };
        let made: Vec<_> = bars.iter().enumerate().map(one).collect();
        let day = picked.and_then(|at| bars.get(at)).map(|bar| bar.text.clone()).unwrap_or_default();
        div()
            .child(
                div()
                    .id("days")
                    .role(Role::Group)
                    .aria_label(SharedString::from(spoken))
                    .track_focus(&self.focus)
                    .tab_index(0)
                    .on_key_down(cx.listener(Self::key))
                    .h(u(BARS))
                    .w_full()
                    .flex()
                    .rounded(u(4.))
                    .when(here, |all| all.shadow(ring(&look)))
                    .children(made)
                    .test_support(),
            )
            .child(
                div()
                    .pt(u(6.))
                    .flex()
                    .justify_between()
                    .gap(u(8.))
                    .small_words()
                    .text_color(look.muted)
                    .child("30 days ago")
                    .child(div().text_color(look.text).child(day))
                    .child(last_day_label(told, &views::clock())),
            )
    }

    fn whole(&self, told: &WatchTime, window: &Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let look = look::of(cx).clone();
        let narrow = self.narrow;
        let facts = watch_time_tiles(told).map(|(name, value)| {
            let name = div().small_words().text_color(look.muted).child(name);
            if narrow {
                let value = div().section_words().text_color(look.text).child(value);
                return div().flex_1().min_w(u(110.)).child(name).child(value);
            }
            let value = div().strong_words().text_color(look.text).child(value);
            div().flex().items_center().justify_between().gap(u(8.)).child(name).child(value)
        });
        let facts = div().flex().gap(u(if narrow { 12. } else { 8. })).children(facts);
        let every = button("all-statistics", "All statistics").plain().on_click(|_, window, cx| {
            nav::open(Place::Statistics, window, cx);
        });
        let head = div()
            .flex()
            .items_center()
            .justify_between()
            .gap(u(8.))
            .child(div().strong_words().text_color(look.text).child("Watch time"))
            .child(div().flex_none().mr(u(-12.)).child(every));
        div()
            .w_full()
            .px(u(16.))
            .pt(u(8.))
            .pb(u(16.))
            .rounded(u(12.))
            .bg(look.card)
            .when(look.outline > 0., |all| all.border_1().border_color(look.line))
            .flex()
            .flex_col()
            .child(head)
            .child(div().pt(u(4.)).pb(u(16.)).child(if narrow { facts.flex_wrap() } else { facts.flex_col() }))
            .child(self.bars(told, window, cx))
    }
}

impl Render for Time {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = look::of(cx).clone();
        let seen = self.told.look(cx);
        let shell = div().id("watch-time").role(Role::Region).aria_label("Watch time").w_full();
        let Some(told) = seen.data().cloned() else {
            if !matches!(seen, Look::Failed(_)) {
                return shell;
            }
            let again = cx.listener(|time: &mut Self, _, _, cx| time.told.again(cx));
            return shell
                .p(u(16.))
                .rounded(u(12.))
                .bg(look.card)
                .flex()
                .flex_col()
                .items_start()
                .gap(u(8.))
                .child(views::note("Couldn't load your watch time.", cx))
                .child(button("time-again", "Try again").on_click(again));
        };
        if told.total_seconds == 0. {
            return shell;
        }
        if !self.narrow {
            return shell.child(self.whole(&told, window, cx));
        }
        let words = format!("Last 7 days: {} · {} finished", hours(told.week_seconds), episodes_of(told.episodes));
        let over = look.hover_row;
        let (flat, open) = (self.flat, self.open && !self.flat);
        let sign = match (flat, open) {
            (true, _) => "chevron-right",
            (_, true) => "chevron-up",
            _ => "chevron-down",
        };
        let line = div()
            .id("time-line")
            .role(Role::Button)
            .aria_label(SharedString::from(words.clone()))
            .when(!flat, |line| line.aria_expanded(open))
            .tab_index(0)
            .h(u(44.))
            .px(u(16.))
            .flex()
            .items_center()
            .gap(u(12.))
            .rounded(u(12.))
            .bg(look.card)
            .cursor_pointer()
            .hover(move |line| line.bg(over))
            .focus_visible({
                let ring = ring(&look);
                move |line| line.shadow(ring)
            })
            .on_click(cx.listener(|time, _, window, cx| {
                if time.flat {
                    nav::open(Place::Statistics, window, cx);
                    return;
                }
                time.open = !time.open;
                cx.notify();
            }))
            .child(div().flex_1().min_w_0().truncate().label_words().text_color(look.text).child(words))
            .child(icon(sign).size(u(16.)).text_color(look.muted))
            .test_support();
        let whole = open.then(|| div().pt(u(8.)).child(self.whole(&told, window, cx)));
        shell.child(line).child(settle("time-whole", open, div().children(whole)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arrow_keys_stay_inside_the_thirty_days() {
        assert_eq!((walked("left", 0, 29), walked("right", 29, 29)), (Some(0), Some(29)));
        assert_eq!((walked("home", 12, 29), walked("end", 12, 29), walked("x", 1, 29)), (Some(0), Some(29), None));
        assert_eq!(walked("left", 29, 29), Some(28));
    }
}
