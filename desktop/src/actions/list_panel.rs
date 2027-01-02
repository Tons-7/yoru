use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use gpui::prelude::*;
use gpui::{
    App, Context, Div, FocusHandle, Focusable, Hsla, KeyDownEvent, Role, SharedString, Stateful, Subscription, Task,
    Window, div,
};
use gpui_kit::TestSupportExt as _;

use super::things::{Show, clock};
use super::{send, table};
use crate::look::{self, Look, Words, u};
use crate::parts::button::button;
use crate::parts::controls::{stars, stepper};
use crate::parts::layers::{self, At};
use crate::parts::settle::{Beneath as _, folds};
use crate::parts::{TARGET, icon, ring_inside};
use crate::rules::library::{STATUSES, status_after, status_label};
use crate::rules::show::{Edit, REWATCH_NOTE, asks_to_rewatch, remove_note, score_note};
use crate::server::Fault;
use crate::server::shows::ListStatus;
use crate::state::fetching::{AccountList, LibraryPage, ShowPage};
use crate::state::store::{self, Change, Watch};
use crate::state::undo;

const WIDTH: f32 = 312.;
const LIST_WIDTH: f32 = 336.;
const TO_WORDS: f32 = 40.;
const SEND_AFTER: Duration = Duration::from_millis(600);
const SAY_SAVED: Duration = Duration::from_secs(2);

type Sign = (&'static str, Hsla);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Focus {
    #[default]
    Status,
    Episodes,
    Score,
}

impl Focus {
    fn title(self) -> &'static str {
        match self {
            Self::Status => "Your list",
            Self::Episodes => "Episodes watched",
            Self::Score => "Your score",
        }
    }

    fn width(self) -> f32 {
        if self == Self::Status { LIST_WIDTH } else { WIDTH }
    }
}

pub fn list_panel(show: &Show, at: At, focus: Focus, window: &mut Window, cx: &mut App) -> u64 {
    let show = show.now(cx);
    let title = format!("{}: {}", focus.title(), show.title);
    let named = !matches!(at, At::Under(_));
    let panel = cx.new(|cx| Panel::new(show, focus, named, cx));
    let id = layers::panel(title, panel.clone(), at, focus.width(), window, cx);
    panel.update(cx, |panel, _| panel.layer = id);
    let left = panel.clone();
    layers::when_closed(id, move |_, cx| left.update(cx, Panel::leave), window, cx);
    if focus != Focus::Status {
        let start = panel.downgrade();
        window.on_next_frame(move |window, _| {
            window.on_next_frame(move |window, cx| {
                start.update(cx, |panel, cx| panel.step_into(focus, window, cx)).ok();
            });
        });
    }
    id
}

fn changes_number(key: &str) -> bool {
    matches!(key, "backspace" | "delete") || (key.len() == 1 && key.as_bytes()[0].is_ascii_digit())
}

fn library_asks(cx: &mut App) -> Vec<LibraryPage> {
    let asks = Rc::new(RefCell::new(Vec::new()));
    let found = asks.clone();
    store::amend::<LibraryPage>(move |ask, _| found.borrow_mut().push(ask.clone()), cx);
    asks.take()
}

struct Panel {
    focus: Focus,
    named: bool,
    show: Show,
    edit: Edit,
    count: i64,
    sent: i64,
    page: Option<Watch<ShowPage>>,
    accounts: Watch<AccountList>,
    held: Vec<Watch<LibraryPage>>,
    sending: Option<Task<()>>,
    saved: Option<Task<()>>,
    asking: bool,
    error: Option<SharedString>,
    layer: u64,
    left: bool,
    typed: bool,
    dropped: bool,
    drops: usize,
    start: usize,
    pills: Vec<FocusHandle>,
    counting: FocusHandle,
    scoring: FocusHandle,
    _keys: Subscription,
}

impl Focusable for Panel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        match self.focus {
            Focus::Status => self.pills[self.start].clone(),
            Focus::Episodes => self.counting.clone(),
            Focus::Score => self.scoring.clone(),
        }
    }
}

impl Panel {
    fn new(show: Show, focus: Focus, named: bool, cx: &mut Context<Self>) -> Self {
        let unknown = show.score.is_none() || show.favourite.is_none() || show.episodes.is_none();
        let page = unknown.then(|| store::watch(ShowPage(show.id), cx));
        let held: Vec<_> = library_asks(cx).into_iter().map(|ask| store::watch(ask, cx)).collect();
        held.iter().for_each(|page| page.hold(true, cx));
        let own = cx.weak_entity();
        let start = STATUSES.iter().position(|status| show.status == Some(*status)).unwrap_or(0);
        Self {
            focus,
            named,
            edit: Edit::of(&show.shelved(), clock().now()),
            count: show.progress,
            sent: show.progress,
            show,
            page,
            accounts: store::watch(AccountList, cx),
            held,
            sending: None,
            saved: None,
            asking: false,
            error: None,
            layer: 0,
            left: false,
            typed: false,
            dropped: false,
            drops: 0,
            start,
            pills: STATUSES.iter().map(|_| cx.focus_handle().tab_stop(true)).collect(),
            counting: cx.focus_handle(),
            scoring: cx.focus_handle(),
            _keys: cx.intercept_keystrokes(move |event, window, cx| {
                if event.keystroke.key == "escape" {
                    own.update(cx, |panel, cx| panel.drop_typed(window, cx)).ok();
                }
            }),
        }
    }

    fn drop_typed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.typed && self.counting.contains_focused(window, cx) {
            cx.stop_propagation();
            (self.typed, self.dropped) = (false, true);
            self.drops += 1;
            self.focus_handle(cx).focus(window, cx);
            cx.notify();
        }
    }

    fn step_into(&self, focus: Focus, window: &mut Window, cx: &mut App) {
        let into = if focus == Focus::Score { &self.scoring } else { &self.counting };
        into.focus(window, cx);
        window.focus_next(cx);
    }

    fn learn(&mut self, cx: &App) {
        let Some(page) = self.page.as_ref().and_then(|page| page.data(cx)) else { return };
        let told = Show::from(&*page);
        if self.show.score.is_some() && self.show.favourite.is_some() && self.show.episodes == told.episodes {
            return;
        }
        let quiet = self.count == self.show.progress && self.sent == self.count;
        self.show.score = self.show.score.or(told.score);
        self.show.favourite = self.show.favourite.or(told.favourite);
        if quiet && told.progress != self.count {
            (self.show.progress, self.count, self.sent) = (told.progress, told.progress, told.progress);
        }
        self.show.status = self.show.status.or(told.status);
        self.show.episodes = told.episodes.or(self.show.episodes);
        self.show.airing = told.airing.or(self.show.airing.take());
        if told.next_episode > 0 {
            (self.show.next_episode, self.show.next_airing_at) = (told.next_episode, told.next_airing_at);
        }
        self.edit = Edit::of(&Show { progress: self.count, ..self.show.clone() }.shelved(), clock().now());
    }

    fn say_saved(&mut self, cx: &mut Context<Self>) {
        self.error = None;
        self.saved = Some(cx.spawn(async move |panel, cx| {
            cx.background_executor().timer(SAY_SAVED).await;
            panel.update(cx, |panel, cx| (panel.saved = None, cx.notify())).ok();
        }));
        cx.notify();
    }

    fn send<T: Send + 'static>(
        &self,
        what: &'static str,
        change: Change<T>,
        done: impl Fn(&T, &mut App) + 'static,
        back: impl Fn(&mut Self) + 'static,
        cx: &mut Context<Self>,
    ) {
        let (good, bad, title) = (cx.entity().downgrade(), cx.entity().downgrade(), self.show.title.clone());
        send::keep_listed(self.show.id, cx);
        change
            .then(move |got, cx| {
                done(got, cx);
                good.update(cx, Self::say_saved).ok();
            })
            .otherwise(move |fault: &Fault, cx| {
                let told = bad.update(cx, |panel, cx| {
                    back(panel);
                    panel.saved = None;
                    panel.error = Some(format!("{what}: {}", fault.words).into());
                    cx.notify();
                    !panel.left
                });
                if !matches!(told, Ok(true)) {
                    undo::warn(format!("{what} for {title}: {}", fault.words), None, cx);
                }
            })
            .send(cx);
    }

    fn turn(&mut self, to: i64, cx: &mut Context<Self>) {
        self.typed = false;
        if self.dropped {
            return cx.notify();
        }
        self.count = self.edit.fit(to);
        self.error = None;
        if self.left {
            return self.flush(cx);
        }
        self.sending = Some(cx.spawn(async move |panel, cx| {
            cx.background_executor().timer(SEND_AFTER).await;
            panel.update(cx, Self::flush).ok();
        }));
        cx.notify();
    }

    fn flush(&mut self, cx: &mut Context<Self>) {
        self.sending = None;
        let (from, to) = (self.sent, self.count);
        if from == to {
            return;
        }
        let was = Show { progress: from, ..self.show.clone() };
        self.sent = to;
        self.show.status = status_after(&was.shelved(), to);
        self.show.progress = to;
        let status = was.status;
        let back = move |panel: &mut Self| {
            (panel.sent, panel.count, panel.show.progress, panel.show.status) = (from, from, from, status);
        };
        self.send("Couldn't save episodes watched", send::progress_change(&was, to), |_, _| {}, back, cx);
        cx.notify();
    }

    fn pick(&mut self, to: ListStatus, window: &Window, cx: &mut Context<Self>) {
        self.asking = asks_to_rewatch(self.show.status, to);
        if self.asking {
            return cx.notify();
        }
        if self.show.status != Some(to) {
            self.set_status(to, cx);
        }
        self.close(window, cx);
    }

    fn close(&self, window: &Window, cx: &mut Context<Self>) {
        let layer = self.layer;
        window.defer(cx, move |window, cx| {
            layers::close_one(layer, window, cx);
        });
    }

    fn set_status(&mut self, to: ListStatus, cx: &mut Context<Self>) {
        let restart = asks_to_rewatch(self.show.status, to);
        self.asking = false;
        let (status, count, sent) = (self.show.status, self.count, self.sent);
        if restart {
            self.sending = None;
            (self.count, self.sent, self.show.progress) = (0, 0, 0);
        } else {
            self.flush(cx);
        }
        self.show.status = Some(to);
        let id = self.show.id;
        let back = move |panel: &mut Self| {
            panel.show.status = status;
            if restart {
                (panel.count, panel.sent, panel.show.progress) = (count, sent, sent);
            }
        };
        let done = move |told: &_, cx: &mut App| {
            send::told_list(told, id, cx);
        };
        self.send("Couldn't change the status", send::status_change(id, to), done, back, cx);
        cx.notify();
    }

    fn set_score(&mut self, score: i64, cx: &mut Context<Self>) {
        let (before, status) = (self.show.score, self.show.status);
        self.show.score = Some(score);
        self.show.status.get_or_insert(ListStatus::Planning);
        let back = move |panel: &mut Self| {
            if panel.show.score == Some(score) {
                (panel.show.score, panel.show.status) = (before, status);
            }
        };
        self.send("Couldn't save your score", send::score_change(self.show.id, score), |_, _| {}, back, cx);
        cx.notify();
    }

    fn set_favourite(&mut self, on: bool, cx: &mut Context<Self>) {
        self.show.favourite = Some(on);
        let back = move |panel: &mut Self| panel.show.favourite = Some(!on);
        self.send("Couldn't change Favourite", send::favourite_change(self.show.id, on), |_, _| {}, back, cx);
        cx.notify();
    }

    fn leave(&mut self, cx: &mut Context<Self>) {
        self.left = true;
        self.flush(cx);
        self.held.clear();
    }

    fn press(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let elsewhere = self.focus != Focus::Status || self.counting.contains_focused(window, cx);
        if event.keystroke.modifiers.modified() || elsewhere {
            return;
        }
        let key = event.keystroke.key.as_str();
        if let Some(status) = table::status_key(key) {
            cx.stop_propagation();
            if let Some(at) = STATUSES.iter().position(|own| *own == status) {
                self.pills[at].focus(window, cx);
            }
            return self.pick(status, window, cx);
        }
        let Some(at) = self.pills.iter().position(|pill| pill.is_focused(window)) else { return };
        let count = self.pills.len();
        let to = match key {
            "right" | "down" => (at + 1) % count,
            "left" | "up" => (at + count - 1) % count,
            "home" => 0,
            "end" => count - 1,
            _ => return,
        };
        cx.stop_propagation();
        self.pills[to].focus(window, cx);
    }

    fn row(&self, id: &'static str, sign: Option<Sign>, words: &'static str, look: &Look) -> Stateful<Div> {
        let (ring, over) = (ring_inside(look), look.control);
        let sign = sign.map(|(sign, ink)| icon(sign).size(u(16.)).text_color(ink));
        div()
            .id(id)
            .aria_label(words)
            .tab_index(0)
            .w_full()
            .min_h(u(TARGET))
            .px(u(12.))
            .flex()
            .items_center()
            .gap(u(12.))
            .rounded(u(8.))
            .cursor_pointer()
            .label_words()
            .text_color(look.text)
            .hover(move |row| row.bg(over))
            .focus_visible(move |row| row.shadow(ring))
            .child(div().size(u(16.)).flex_none().children(sign))
    }

    fn title(&self, look: &Look) -> Option<Div> {
        let name = || div().small_words().text_color(look.muted).truncate().child(self.show.title.clone());
        let head = div().flex_1().min_w_0();
        match self.focus {
            Focus::Status => self.named.then(|| name().px(u(12.)).pt(u(8.)).pb(u(6.))),
            _ => Some(
                div()
                    .flex()
                    .items_start()
                    .gap(u(8.))
                    .child(
                        head.child(div().strong_words().text_color(look.text).child(self.focus.title()))
                            .children(self.named.then(name)),
                    )
                    .children(self.kept(look)),
            ),
        }
    }

    fn kept(&self, look: &Look) -> Option<impl IntoElement + use<>> {
        self.saved.is_some().then(|| {
            div()
                .id("saved")
                .role(Role::Status)
                .aria_label("Saved")
                .flex()
                .flex_none()
                .items_center()
                .gap(u(4.))
                .small_words()
                .text_color(look.good)
                .child(icon("check").size(u(14.)).text_color(look.good))
                .child("Saved")
                .test_support()
        })
    }

    fn statuses(&self, look: &Look, cx: &Context<Self>) -> impl IntoElement + use<> {
        let one = |(at, status): (usize, ListStatus)| {
            let label = status_label(Some(status));
            let on = self.show.status == Some(status);
            self.row(label, on.then_some(("check", look.accent_text)), label, look)
                .when(on, |row| row.text_color(look.accent_text))
                .child(label)
                .role(Role::RadioButton)
                .aria_toggled(on.into())
                .track_focus(&self.pills[at])
                .on_click(cx.listener(move |panel, _, window, cx| panel.pick(status, window, cx)))
                .test_support()
        };
        let rows: Vec<_> = STATUSES.into_iter().enumerate().map(one).collect();
        let asks = self.asking.then(|| {
            let cancel = button("cancel-rewatch", "Cancel").plain().on_click(cx.listener(|panel, _, _, cx| {
                panel.asking = false;
                cx.notify();
            }));
            let yes = button("rewatch", "Rewatch").main().on_click(cx.listener(|panel, _, window, cx| {
                panel.set_status(ListStatus::Repeating, cx);
                panel.close(window, cx);
            }));
            div()
                .px(u(12.))
                .py(u(6.))
                .child(div().small_words().text_color(look.muted).child(REWATCH_NOTE))
                .child(div().flex().justify_end().gap(u(6.)).child(cancel).child(yes))
        });
        let all = div().id("status").role(Role::RadioGroup).aria_label("Status").children(rows);
        all.child(folds("asks", 0., asks))
    }

    fn episodes(&self, look: &Look, cx: &Context<Self>) -> impl IntoElement + use<> {
        let most = if self.edit.can_type() { self.edit.fit(i64::from(99_999)) } else { 0 };
        let note = self.edit.note(self.show.status, self.count);
        let view = cx.entity();
        let under = div().small_words().text_color(look.muted).child(self.edit.under());
        let beside = match (self.focus, self.kept(look)) {
            (Focus::Status, Some(kept)) => kept.into_any_element(),
            _ => under.into_any_element(),
        };
        let label = (self.focus == Focus::Status).then(|| div().label_words().text_color(look.text).child("Watched"));
        div()
            .track_focus(&self.counting)
            .capture_any_mouse_down(cx.listener(|panel, _, _, _| panel.dropped = false))
            .capture_key_down(cx.listener(|panel, event: &KeyDownEvent, _, _| {
                let key = event.keystroke.key.as_str();
                panel.dropped = false;
                panel.typed = key != "enter" && (panel.typed || changes_number(key));
            }))
            .flex()
            .flex_col()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(u(8.))
                    .child(div().flex_1().min_w_0().children(label).child(beside))
                    .child(
                        stepper(("episodes", self.drops), "Episodes watched", self.count, 0..=most)
                            .names("One episode fewer", "One episode more")
                            .off((most == 0).then(|| SharedString::from("Nothing is out yet")))
                            .on_change(move |to, _, cx| view.update(cx, |panel, cx| panel.turn(to, cx))),
                    ),
            )
            .child(folds(
                "note-slot",
                4.,
                (!note.is_empty()).then(|| {
                    div()
                        .id("note")
                        .role(Role::Status)
                        .aria_label(note.clone())
                        .small_words()
                        .text_color(look.muted)
                        .child(note)
                        .test_support()
                }),
            ))
    }

    fn score(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let accounts = self.accounts.data(cx);
        let accounts = accounts.as_ref().map_or(&[][..], |all| &all[..]);
        let score = self.show.score.unwrap_or(0);
        let view = cx.entity();
        div().track_focus(&self.scoring).child(
            stars("score", score)
                .off(self.show.score.is_none())
                .note(score_note(score, false, accounts))
                .on_change(move |to, _, cx| view.update(cx, |panel, cx| panel.set_score(to, cx))),
        )
    }

    fn foot(&self, look: &Look, cx: &Context<Self>) -> impl IntoElement + use<> {
        let on = self.show.favourite == Some(true);
        let accounts = self.accounts.data(cx);
        let note = accounts.as_ref().and_then(|all| remove_note(all));
        let sign = if on { ("heart-fill", look.accent_text) } else { ("heart", look.muted) };
        let love = self
            .row("favourite", Some(sign), "Favourite", look)
            .child("Favourite")
            .role(Role::CheckBox)
            .aria_toggled(on.into())
            .on_click(cx.listener(move |panel, _, _, cx| panel.set_favourite(!on, cx)))
            .test_support();
        let remove = self.show.status.is_some().then(|| {
            let label = Edit::remove_label(self.show.status);
            let note = note.map(|note| div().small_words().text_color(look.muted).child(note));
            self.row("remove", Some(("trash", look.bad)), label, look)
                .py(u(6.))
                .child(div().flex_1().min_w_0().child(label).children(note))
                .role(Role::Button)
                .text_color(look.bad)
                .on_click(cx.listener(|panel, _, window, cx| {
                    panel.flush(cx);
                    panel.close(window, cx);
                    let show = panel.show.clone();
                    window.defer(cx, move |_, cx| send::remove_show(&show, cx));
                }))
                .test_support()
        });
        div().child(love).children(remove)
    }

    fn wrong(&self, look: &Look) -> Option<impl IntoElement + use<>> {
        let error = self.error.clone()?;
        let words = div().id("error").role(Role::Alert).aria_label(error.clone()).small_words();
        Some(words.text_color(look.bad).child(error).test_support())
    }

    fn list(&self, look: &Look, cx: &Context<Self>) -> Div {
        let line = || div().my(u(4.)).h(gpui::px(1.)).w_full().bg(look.line);
        let inside = || div().px(u(12.)).py(u(6.));
        div()
            .p(u(6.))
            .flex()
            .flex_col()
            .children(self.title(look))
            .child(self.statuses(look, cx))
            .when(!self.show.film(), |all| {
                all.child(line()).child(inside().pl(u(TO_WORDS)).child(self.episodes(look, cx)))
            })
            .child(line())
            .child(self.foot(look, cx))
            .child(folds("wrong-slot", 0., self.wrong(look).map(|wrong| inside().child(wrong))))
    }

    fn single(&self, look: &Look, cx: &Context<Self>) -> Div {
        let own = if self.focus == Focus::Score {
            self.score(cx).into_any_element()
        } else {
            self.episodes(look, cx).into_any_element()
        };
        let all = div().p(u(16.)).flex().flex_col().gap(u(10.));
        all.children(self.title(look)).child(own.beneath(folds("wrong-slot", 10., self.wrong(look))))
    }
}

impl Render for Panel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.learn(cx);
        let look = look::of(cx).clone();
        let own = if self.focus == Focus::Status { self.list(&look, cx) } else { self.single(&look, cx) };
        own.on_key_down(cx.listener(Self::press))
    }
}
