use std::collections::BTreeSet;

use gpui::prelude::*;
use gpui::{App, Context, Entity, Hsla, Role, SharedString, Window, div, relative};
use gpui_kit::TestSupportExt as _;
use gpui_kit::component::input::{InputEvent, InputState};

use super::{free, now_millis, tidy};
use crate::here::alone;
use crate::look::{self, Words, u};
use crate::nav;
use crate::parts::button::{Button, button};
use crate::parts::controls::{Choice, field, select};
use crate::parts::icon;
use crate::parts::settle::{Beneath as _, folds};
use crate::rules::activity::whole_numbers;
use crate::rules::downloads::{Growth, Sections, episode_rows};
use crate::rules::storage::{CustomBudget, Space, Storage, TIDY_CHOICES, budget_choices, budget_in_use};
use crate::server::downloads::Remove;
use crate::state::fetching::{AccessNow, DownloadsNow, DriveSpace, PrefsOf};
use crate::state::places::{Place, Settings, Tab};
use crate::state::store::{Look, Watch, watch};

const FREE_UP: &str = "Free up space";

const CUSTOM: &str = "custom";
const AFTER: &str = "After you finish an episode";

pub struct Room {
    space: Watch<DriveSpace>,
    traffic: Watch<DownloadsNow>,
    prefs: Watch<PrefsOf>,
    access: Watch<AccessNow>,
    custom: Option<Entity<InputState>>,
    wrong: bool,
}

pub fn more_in_settings() -> impl IntoElement {
    let more = button("storage-settings", "More in Settings").plain().after("chevron-right");
    div().child(more.on_click(|_, window, cx| {
        let settings = Settings { tab: Some(Tab::Storage), ..Settings::default() };
        nav::open(Place::Settings(settings), window, cx);
    }))
}

pub fn bar(shares: (f64, f64), low: bool, cx: &App) -> impl IntoElement + use<> {
    let look = look::of(cx);
    let part = |share: f64, colour: Hsla| div().h_full().w(relative((share / 100.).clamp(0., 1.) as f32)).bg(colour);
    div()
        .w_full()
        .h(u(6.))
        .flex()
        .rounded_full()
        .overflow_hidden()
        .bg(look.control)
        .child(part(shares.0, if low { look.wait_mark } else { look.accent }))
        .child(part(shares.1, look.quiet))
}

impl Room {
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self {
            space: watch(DriveSpace, cx),
            traffic: watch(DownloadsNow, cx),
            prefs: watch(PrefsOf(0), cx),
            access: watch(AccessNow, cx),
            custom: None,
            wrong: false,
        }
    }

    pub fn again(&mut self, cx: &mut Context<Self>) {
        self.space.again(cx);
    }

    pub fn sections(&self, cx: &App) -> Sections {
        let traffic = self.traffic.data(cx).unwrap_or_default();
        let rows = episode_rows(&traffic.downloads.items, &mut Growth::default(), now_millis());
        Sections::sort(rows, &traffic.queue.items, &BTreeSet::new())
    }

    fn host(&self, cx: &App) -> bool {
        self.access.data(cx).is_none_or(|access| access.host)
    }

    pub fn storage(&self, sections: &Sections, cx: &App) -> Option<Storage> {
        let (cache, traffic) = (self.space.data(cx), self.traffic.data(cx));
        Space {
            cache: cache.as_deref(),
            items: traffic.as_ref().map(|traffic| traffic.downloads.items.as_slice()),
            hidden: &BTreeSet::new(),
            sections,
            short: traffic.as_ref().and_then(|traffic| traffic.queue.short.as_ref()),
            host: self.host(cx),
        }
        .card()
    }

    fn is_away(&self, cx: &App) -> bool {
        self.space.data(cx).is_some_and(|cache| cache.away)
    }

    pub fn away(&self, cx: &App) -> Option<SharedString> {
        let own = self.is_away(cx).then(|| self.storage(&Sections::default(), cx));
        own.flatten().map(|storage| storage.line.into())
    }

    fn open_custom(&mut self, budget: i64, window: &mut Window, cx: &mut Context<Self>) {
        let state = cx.new(|cx| InputState::new(window, cx).default_value(CustomBudget::start(budget)));
        cx.subscribe_in(&state, window, |room, _, event: &InputEvent, window, cx| match event {
            InputEvent::PressEnter { .. } => room.save_custom(window, cx),
            InputEvent::Change => {
                room.wrong = false;
                cx.notify();
            }
            _ => {}
        })
        .detach();
        let focus = state.clone();
        window.defer(cx, move |window, cx| focus.update(cx, |state, cx| state.focus(window, cx)));
        (self.custom, self.wrong) = (Some(state), false);
        cx.notify();
    }

    fn save_custom(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(state), Some(prefs)) = (self.custom.clone(), self.prefs.data(cx)) else { return };
        let Some(range) = prefs.ranges.get(tidy::BUDGET) else { return };
        match CustomBudget::new(range).read(&state.read(cx).value()) {
            Some(to) => {
                self.custom = None;
                tidy::set_budget(prefs.number(tidy::BUDGET), to, window, cx);
            }
            None => self.wrong = true,
        }
        cx.notify();
    }

    fn budget(&self, sections: &Sections, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let prefs = self.prefs.data(cx)?;
        let look = look::of(cx).clone();
        let now = prefs.number(tidy::BUDGET);
        let range = prefs.ranges.get(tidy::BUDGET);
        let mut choices: Vec<Choice> = budget_choices(now, range)
            .into_iter()
            .map(|(value, words)| Choice::new(value.to_string(), whole(&words)))
            .collect();
        if range.is_some() {
            choices.push(Choice::new(CUSTOM, "Custom…"));
        }
        let cache = self.space.data(cx);
        let away = self.is_away(cx);
        let (words, over, percent) = budget_in_use(cache.as_deref(), sections, now);
        let room = cx.weak_entity();
        let pick = select("budget", "Room for watched episodes", now.to_string(), choices).wide().on_change(
            move |value, window, cx| {
                room.update(cx, |room, cx| match value.parse::<i64>() {
                    Ok(to) => {
                        room.custom = None;
                        tidy::set_budget(now, to, window, cx);
                        cx.notify();
                    }
                    Err(_) => room.open_custom(now, window, cx),
                })
                .ok();
            },
        );
        let custom = self.custom.as_ref().zip(range).map(|(state, range)| {
            let limits = CustomBudget::new(range).limits();
            let wrong = self.wrong.then(|| SharedString::from(format!("Type a size from {limits}")));
            div()
                .flex()
                .flex_col()
                .gap(u(8.))
                .child(field("custom-budget", state, "Room in GB").labelled().help(limits).error(wrong))
                .child(
                    div()
                        .flex()
                        .gap(u(8.))
                        .child(button("save-budget", "Save").main().on_click(cx.listener(|room, _, window, cx| {
                            room.save_custom(window, cx);
                        })))
                        .child(button("cancel-budget", "Cancel").plain().on_click(cx.listener(|room, _, _, cx| {
                            room.custom = None;
                            cx.notify();
                        }))),
                )
        });
        Some(
            div()
                .flex()
                .flex_col()
                .gap(u(8.))
                .child(title("Room for watched episodes", &look))
                .child(about("Episodes you keep don't count.", look.muted))
                .child(pick.beneath(folds("custom-slot", 8., custom)))
                .when(now > 0 && !away, |all| all.child(bar((percent, 0.), over, cx)))
                .when(!away, |all| all.child(about(whole(&words), if over { look.wait } else { look.muted }))),
        )
    }

    fn auto(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let prefs = self.prefs.data(cx)?;
        let look = look::of(cx).clone();
        let now = match Remove::from(prefs.word(tidy::AUTO)) {
            Remove::Other => Remove::Never,
            mode => mode,
        };
        let choices: Vec<Choice> = TIDY_CHOICES.iter().map(|(mode, words)| Choice::new(mode.word(), *words)).collect();
        let kept_too = now != Remove::Never && prefs.on("cache.autodelete_downloads");
        let words = if kept_too { "Kept ones go too." } else { "Kept ones stay." };
        let pick = select("autodelete", AFTER, now.word(), choices)
            .wide()
            .on_change(move |value, window, cx| tidy::set_auto(now, Remove::from(value.as_ref()), window, cx));
        Some(
            div()
                .flex()
                .flex_col()
                .gap(u(8.))
                .child(title(AFTER, &look))
                .child(pick)
                .when(now != Remove::Never, |all| all.child(about(words, look.muted))),
        )
    }

    fn no_settings(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        if !matches!(self.prefs.look(cx), Look::Failed(_) | Look::Away) {
            return None;
        }
        let muted = look::of(cx).muted;
        let again = button("settings-again", "Try again").on_click(cx.listener(|room, _, _, cx| room.prefs.again(cx)));
        Some(
            div()
                .flex()
                .flex_col()
                .items_start()
                .gap(u(8.))
                .child(about("Couldn't load these settings.", muted))
                .child(again),
        )
    }

    pub fn slim(&self, narrow: bool, cx: &App) -> Option<impl IntoElement + use<>> {
        let look = look::of(cx);
        let storage = self.storage(&self.sections(cx), cx)?;
        let line = whole_numbers(&if narrow { fact(&storage.line) } else { storage.line.to_string() });
        let free = free_button("free-up-slim", if narrow { "Free up" } else { FREE_UP }, &storage);
        let ink = if storage.low { look.wait } else { look.body };
        Some(
            div()
                .w_full()
                .min_h(u(48.))
                .pl(u(16.))
                .pr(u(4.))
                .py(u(2.))
                .flex()
                .items_center()
                .gap(u(12.))
                .rounded(u(12.))
                .bg(look.card)
                .when(look.outline > 0., |all| all.border_1().border_color(look.line))
                .child(icon("hard-drive").size(u(20.)).text_color(if storage.low { look.wait } else { look.muted }))
                .child(div().flex_1().min_w_0().small_words().text_color(ink).child(line))
                .child(free),
        )
    }
}

fn free_button(id: &'static str, words: &'static str, storage: &Storage) -> Button {
    button(id, words)
        .name(FREE_UP)
        .off((!storage.can_free).then(|| SharedString::from("Nothing to remove yet")))
        .on_click(|_, window, cx| free::open(window, cx))
}

fn whole(size: &str) -> String {
    size.replace(".0 GB", " GB")
}

fn fact(line: &str) -> String {
    line.split_once(" Clear episodes").map_or(line, |(fact, _)| fact).to_string()
}

fn title(words: &'static str, look: &look::Look) -> impl IntoElement {
    div().label_words().text_color(look.text).child(words)
}

fn about(words: impl Into<SharedString>, colour: Hsla) -> impl IntoElement {
    div().small_words().text_color(colour).child(words.into())
}

impl Render for Room {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = look::of(cx).clone();
        let sections = self.sections(cx);
        let storage = self.storage(&sections, cx);
        let failed = matches!(self.space.look(cx), Look::Failed(_) | Look::Away);
        let away = self.is_away(cx);
        let head = div().section_words().text_color(look.text).child("Storage");
        let place = match storage {
            Some(storage) => div()
                .flex()
                .flex_col()
                .gap(u(12.))
                .child(
                    div()
                        .flex()
                        .gap(u(8.))
                        .when(storage.low, |line| line.child(icon("triangle-alert").size(u(20.)).text_color(look.wait)))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .body_words()
                                .text_color(if storage.low { look.wait } else { look.body })
                                .child(if away { "Drive not connected".into() } else { fact(&storage.line) }),
                        ),
                )
                .children(storage.bar.map(|shares| bar(shares, storage.low, cx)))
                .child(free_button("free-up", FREE_UP, &storage).wide()),
            None => {
                let drive = if alone() { "this device's storage" } else { "the drive" };
                let words = if failed { format!("Couldn't check {drive}.") } else { format!("Checking {drive}…") };
                div().child(about(words, look.muted))
            }
        };
        let line = || div().h(gpui::px(1.)).w_full().bg(look.line);
        div()
            .id("storage")
            .role(Role::Region)
            .aria_label("Storage")
            .w_full()
            .p(u(20.))
            .flex()
            .flex_col()
            .gap(u(16.))
            .rounded(u(16.))
            .bg(look.card)
            .when(look.outline > 0., |all| all.border_1().border_color(look.line))
            .child(head)
            .child(place)
            .child(line())
            .children(self.budget(&sections, cx))
            .when(self.prefs.data(cx).is_some(), |all| all.child(line()))
            .children(self.auto(cx))
            .children(self.no_settings(cx))
            .child(div().ml(u(-16.)).flex().child(more_in_settings()))
            .test_support()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_and_warnings_are_short_beside_the_button() {
        assert_eq!(whole("700.0 MB in use of 5.0 GB"), "700.0 MB in use of 5 GB");
        assert_eq!(whole("1.5 GB"), "1.5 GB");
        let low = "C: is running low on space: 8.2 GB free. Clear episodes you didn't keep to free 700.0 MB.";
        assert_eq!(fact(low), "C: is running low on space: 8.2 GB free.");
        assert_eq!(fact("Yoru 3.0 GB"), "Yoru 3.0 GB");
    }
}
