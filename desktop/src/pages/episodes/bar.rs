use std::rc::Rc;

use gpui::prelude::*;
use gpui::{
    Anchor, AnyElement, App, ClickEvent, Context, Role, SharedString, Window, anchored, canvas, deferred, div, point,
    px,
};
use gpui_kit::TestSupportExt as _;

use super::Episodes;
use super::doing::{self, Done, Failed};
use crate::actions::{Plan, Show, plan_panel};
use crate::here::the_pc;
use crate::look::{self, Words, u};
use crate::parts::button::{Button, button, icon_button};
use crate::parts::layers::At;
use crate::parts::settle::arrives;
use crate::parts::toast;
use crate::rules::choosing::{Bar, PICK_FIRST};
use crate::rules::episodes::Mark;
use crate::rules::library::count_of;
use crate::state::fetching::ShowPage;
use crate::state::{saved, store, undo};

const EDGE: f32 = 16.;
const RISES: f32 = 12.;

#[derive(Clone, Debug, PartialEq)]
pub enum BarAsk {
    Download(Vec<i64>, SharedString, SharedString),
    Mark(Mark),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sending {
    Download,
    LineUp,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Retry {
    Mark(i64, bool),
    Download(Vec<i64>),
    LineUp(Vec<i64>),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Problem {
    pub words: SharedString,
    pub again: Retry,
}

fn row_of_bar() -> gpui::Div {
    div().w_full().min_h(u(44.)).flex().flex_wrap().items_center().gap(u(6.))
}

impl Episodes {
    fn picked(&self) -> Vec<i64> {
        self.picks.picked.iter().copied().collect()
    }

    fn to_get(&self) -> Vec<i64> {
        self.picks.picked.iter().copied().filter(|number| !self.told.here.contains(number)).collect()
    }

    pub(super) fn pick_these(&mut self, numbers: &[i64], window: &mut Window, cx: &mut Context<Self>) {
        if self.sending.is_some() {
            return;
        }
        if !self.picks.on {
            self.start(None, window, cx);
        }
        self.bar_ask = None;
        self.picks.pick(numbers, true);
        cx.notify();
    }

    pub(super) fn pick_all(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let all = self.told.field.listed.clone();
        self.pick_these(&all, window, cx);
    }

    fn failing(&self, what: &'static str, again: Retry, cx: &Context<Self>) -> Failed {
        let list = cx.entity().downgrade();
        Rc::new(move |words, cx| {
            list.update(cx, |list, cx| {
                list.sending = None;
                let words = format!("{what}: {words}").into();
                list.problem = Some(Problem { words, again: again.clone() });
                list.redraw(cx);
            })
            .ok();
        })
    }

    fn after(
        &self,
        window: &Window,
        cx: &Context<Self>,
        run: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> Done {
        let (list, here, run) = (cx.entity().downgrade(), window.window_handle(), Rc::new(run));
        Rc::new(move |cx: &mut App| {
            let (list, run) = (list.clone(), run.clone());
            cx.defer(move |cx| {
                here.update(cx, |_, window, cx| list.update(cx, |list, cx| run(list, window, cx)).ok()).ok();
            });
        })
    }

    pub(super) fn send_downloads(&mut self, numbers: Vec<i64>, window: &mut Window, cx: &mut Context<Self>) {
        if numbers.is_empty() || self.sending.is_some() {
            return;
        }
        (self.problem, self.bar_ask, self.sending) = (None, None, Some(Sending::Download));
        let failed = self.failing("Couldn't queue them", Retry::Download(numbers.clone()), cx);
        let sent = numbers.clone();
        let done = self.after(window, cx, move |list, window, cx| {
            list.sending = None;
            let mut left = list.picks.clone();
            left.queued(&sent);
            left.queued(&list.told.here.iter().copied().collect::<Vec<_>>());
            if list.picks.on && !left.on {
                list.done(window, cx);
            } else {
                list.picks = left;
            }
            cx.notify();
        });
        doing::download(self.show, numbers, done, failed, cx);
        cx.notify();
    }

    pub(super) fn send_line_up(&mut self, numbers: Vec<i64>, window: &mut Window, cx: &mut Context<Self>) {
        if numbers.is_empty() || self.sending.is_some() {
            return;
        }
        (self.problem, self.bar_ask, self.sending) = (None, None, Some(Sending::LineUp));
        let failed = self.failing("Couldn't add them to Up next", Retry::LineUp(numbers.clone()), cx);
        let done = self.after(window, cx, |list, window, cx| {
            list.sending = None;
            if list.picks.on {
                list.done(window, cx);
            }
            cx.notify();
        });
        doing::line_up(self.show, numbers, done, failed, cx);
        cx.notify();
    }

    pub(super) fn send_mark_of_many(&mut self, episode: i64, watched: bool, cx: &mut Context<Self>) {
        self.problem = None;
        let failed = self.failing("Couldn't mark them", Retry::Mark(episode, watched), cx);
        doing::mark(self.show, episode, watched, failed, cx);
        cx.notify();
    }

    pub(super) fn retry(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.problem.take().map(|problem| problem.again) {
            Some(Retry::Mark(episode, watched)) => self.send_mark_of_many(episode, watched, cx),
            Some(Retry::Download(numbers)) => self.send_downloads(numbers, window, cx),
            Some(Retry::LineUp(numbers)) => self.send_line_up(numbers, window, cx),
            None => {}
        }
    }

    pub(super) fn get_picked(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let numbers = self.to_get();
        match self.picks.ask(numbers.len()) {
            Some(ask) => {
                self.bar_ask = Some(BarAsk::Download(numbers, ask.question.into(), ask.yes.into()));
                self.safe.focus(window, cx);
                cx.notify();
            }
            None => self.send_downloads(numbers, window, cx),
        }
    }

    fn plan_picked(&mut self, event: &ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(page) = store::known(&ShowPage(self.show), cx) else { return };
        let plan = Plan::of(&Show::from(&*page), 0, self.to_get());
        let at = At::Point(event.position());
        window.defer(cx, move |window, cx| plan_panel(plan, at, None, window, cx));
    }

    fn to_save(&self, cx: &App) -> Vec<i64> {
        let known = saved::known_of(self.show, cx);
        self.picked().into_iter().filter(|number| !known.contains(number)).collect()
    }

    fn save_picked(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let numbers = self.to_save(cx);
        let title = store::known(&ShowPage(self.show), cx).map(|page| page.title.clone()).unwrap_or_default();
        saved::save(self.show, &title, &numbers, cx);
        undo::say(format!("Saving {} to this device", count_of(numbers.len() as i64, "episode")), cx);
        self.done(window, cx);
    }

    pub(super) fn line_up_picked(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.send_line_up(self.picked(), window, cx);
    }

    pub(super) fn mark_picked(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(mark) = self.told.through.clone().filter(|_| !self.picks.picked.is_empty()) else { return };
        if mark.ask.is_some() {
            self.bar_ask = Some(BarAsk::Mark(mark));
            self.safe.focus(window, cx);
        } else {
            self.marked(&mark, window, cx);
        }
        cx.notify();
    }

    fn marked(&mut self, mark: &Mark, window: &mut Window, cx: &mut Context<Self>) {
        self.done(window, cx);
        self.send_mark_of_many(mark.episode, mark.watched, cx);
    }

    fn bar_yes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.focus.focus(window, cx);
        match self.bar_ask.take() {
            Some(BarAsk::Download(numbers, ..)) => self.send_downloads(numbers, window, cx),
            Some(BarAsk::Mark(mark)) => self.marked(&mark, window, cx),
            None => {}
        }
        cx.notify();
    }

    pub(super) fn trouble(&self, problem: &Problem, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let look = look::of(cx).clone();
        div()
            .id("problem")
            .role(Role::Alert)
            .aria_label(problem.words.clone())
            .w_full()
            .flex()
            .items_center()
            .gap(u(8.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .small_words()
                    .text_color(look.bad)
                    .line_clamp(2)
                    .text_ellipsis()
                    .child(problem.words.clone()),
            )
            .child(button("retry", "Try again").on_click(cx.listener(|list, _, window, cx| list.retry(window, cx))))
            .child(icon_button("forget", "x", "Close").on_click(cx.listener(|list, _, window, cx| {
                list.problem = None;
                list.focus.focus(window, cx);
                cx.notify();
            })))
            .test_support()
    }

    fn count_row(&self, bar: &Bar, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let look = look::of(cx).clone();
        let none = self.picks.picked.is_empty();
        let clear = button("clear-all", "Clear").plain().on_click(cx.listener(|list, _, _, cx| {
            list.picks.clear();
            list.bar_ask = None;
            cx.notify();
        }));
        row_of_bar()
            .child(
                div()
                    .id("selected")
                    .role(Role::Status)
                    .aria_label(bar.text.clone())
                    .pr(u(8.))
                    .label_words()
                    .whitespace_nowrap()
                    .text_color(look.text)
                    .child(bar.text.clone())
                    .test_support(),
            )
            .child(
                button("select-all", "Select all")
                    .plain()
                    .focus(&self.bar_door)
                    .off((bar.all_chosen || bar.none_listed).then(SharedString::default))
                    .on_click(cx.listener(|list, _, window, cx| list.pick_all(window, cx))),
            )
            .when(!none, |row| row.child(clear))
            .child(div().flex_1())
            .child(
                button("done", "Done")
                    .name("Stop selecting")
                    .on_click(cx.listener(|list, _, window, cx| list.done(window, cx))),
            )
    }

    fn act_row(&self, bar: &Bar, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let look = look::of(cx).clone();
        let none = self.picks.picked.is_empty();
        let between = bar.between.map(|(first, last)| {
            button("between", format!("All {first}–{last}"))
                .name(format!("Select all from {first} to {last}"))
                .on_click(cx.listener(|list, _, _, cx| {
                    list.picks.pick_between(&list.told.field);
                    cx.notify();
                }))
        });
        let from = bar.from.filter(|_| !bar.runs.is_empty());
        let runs: Vec<Button> = from.map_or(Vec::new(), |from| {
            let run = |size: &usize| {
                let size = *size;
                let one = button(("run", size), size.to_string()).name(format!("Select {size} episodes from {from}"));
                let one = if bar.run == size { one.icon("check") } else { one };
                one.on_click(cx.listener(move |list, _, _, cx| {
                    list.picks.pick_run(size, &list.told.field);
                    cx.notify();
                }))
            };
            bar.runs.iter().map(run).collect()
        });
        let hint = from.is_none() && between.is_none() && none;
        let why = || none.then(|| SharedString::from("Select an episode first"));
        let busy = |sending: Sending| self.sending == Some(sending);
        let get = SharedString::from(match busy(Sending::Download) {
            true => "Queuing…".to_string(),
            false => self.picks.download_label(self.to_get().len(), self.told.guest),
        });
        let nothing = !none && self.to_get().is_empty();
        let no_get = why().or(nothing.then(|| format!("They are on {} or already queued", the_pc()).into()));
        let mark = self.told.through.as_ref().filter(|_| !none).map(|mark| {
            button("mark-picked", mark.label.clone())
                .plain()
                .on_click(cx.listener(|list, _, window, cx| list.mark_picked(window, cx)))
        });
        let save = saved::takes_more(cx).then(|| {
            let all_here = !none && self.to_save(cx).is_empty();
            let why = why().or(all_here.then(|| "They are on this device already".into()));
            button("save-picked", "Save to this device")
                .icon("save")
                .off(why)
                .on_click(cx.listener(|list, _, window, cx| list.save_picked(window, cx)))
        });
        let acts = div()
            .flex()
            .flex_1()
            .flex_wrap()
            .items_center()
            .justify_end()
            .gap(u(6.))
            .children(mark)
            .children(save)
            .child(
                button("line-up", if busy(Sending::LineUp) { "Adding…" } else { "Add to Up next" })
                    .busy(busy(Sending::LineUp))
                    .off(why())
                    .on_click(cx.listener(|list, _, window, cx| list.line_up_picked(window, cx))),
            )
            .child(
                icon_button("get-later", "calendar-clock", "Download later")
                    .off(no_get.clone())
                    .on_click(cx.listener(|list, event, window, cx| list.plan_picked(event, window, cx))),
            )
            .child(
                button("get-picked", get)
                    .main()
                    .busy(busy(Sending::Download))
                    .off(no_get)
                    .on_click(cx.listener(|list, _, window, cx| list.get_picked(window, cx))),
            );
        row_of_bar()
            .small_words()
            .text_color(look.body)
            .children(between)
            .children(from.map(|from| div().pr(u(4.)).whitespace_nowrap().child(format!("From {from}:"))))
            .children(runs)
            .when(hint, |row| row.child(PICK_FIRST))
            .child(acts)
    }

    fn bar_question(&self, ask: &BarAsk, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let look = look::of(cx).clone();
        let (question, yes, note): (SharedString, SharedString, SharedString) = match ask {
            BarAsk::Download(_, question, yes) => (question.clone(), yes.clone(), SharedString::default()),
            BarAsk::Mark(mark) => {
                let ask = mark.ask.clone();
                let ask = ask.map(|ask| (ask.question.into(), ask.yes.into(), ask.note.into()));
                ask.unwrap_or_else(|| (mark.label.clone().into(), "Mark".into(), SharedString::default()))
            }
        };
        div()
            .w_full()
            .min_h(u(44.))
            .flex()
            .flex_wrap()
            .items_center()
            .gap(u(8.))
            .child(
                div()
                    .id("bar-question")
                    .role(Role::Alert)
                    .aria_label(question.clone())
                    .flex_1()
                    .min_w(u(160.))
                    .child(div().label_words().text_color(look.text).child(question))
                    .when(!note.is_empty(), |all| all.child(div().small_words().text_color(look.wait).child(note)))
                    .test_support(),
            )
            .child(button("bar-back", "Back").plain().focus(&self.safe).on_click(cx.listener(|list, _, window, cx| {
                list.bar_ask = None;
                list.focus.focus(window, cx);
                cx.notify();
            })))
            .child(button("bar-yes", yes).main().on_click(cx.listener(|list, _, window, cx| list.bar_yes(window, cx))))
    }

    pub(super) fn floating_bar(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let on = self.picks.on;
        let part = arrives("picking", on, window, cx);
        if if on { part < 1. } else { part > 0. } {
            let list = cx.entity().downgrade();
            window.on_next_frame(move |_, cx| {
                list.update(cx, |list, cx| list.redraw(cx)).ok();
            });
        }
        if on {
            self.left = Some(self.picks.clone());
            return Some(self.bar(part, false, window, cx));
        }
        let left = self.left.take().filter(|_| part > 0.)?;
        let now = std::mem::replace(&mut self.picks, left);
        let bar = self.bar(part, true, window, cx);
        self.left = Some(std::mem::replace(&mut self.picks, now));
        Some(bar)
    }

    pub(super) fn bar_room(&self) -> f32 {
        super::BAR_ROOM.max(self.bar_tall.get() + EDGE + RISES)
    }

    fn bar(&self, part: f32, leaves: bool, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        toast::raise(self.bar_room() - 12., cx);
        let look = look::of(cx).clone();
        let scale = self.scale(window);
        let (tall, list) = (self.bar_tall.clone(), cx.entity().downgrade());
        let measure = canvas(
            move |bounds, window, _| {
                let now = f32::from(bounds.size.height) / scale;
                if (tall.replace(now) - now).abs() > 1. {
                    window.on_next_frame(move |_, cx| {
                        list.update(cx, |list, cx| list.redraw(cx)).ok();
                    });
                }
            },
            |_, _, _, _| {},
        );
        let bar = self.told.bar.clone().unwrap_or_else(|| self.picks.bar(&self.told.field));
        let under = EDGE - RISES * (1. - part);
        let place = point(self.here.left(), self.sight(window).1 - px(under * scale));
        let words = SharedString::from("Selected episodes");
        let mut rows: Vec<AnyElement> = Vec::new();
        rows.extend(self.problem.as_ref().map(|problem| self.trouble(problem, cx).into_any_element()));
        match &self.bar_ask {
            Some(ask) => rows.push(self.bar_question(ask, cx).into_any_element()),
            None => {
                rows.push(self.count_row(&bar, cx).into_any_element());
                rows.push(self.act_row(&bar, cx).into_any_element());
            }
        }
        let body = div()
            .id("selection")
            .role(Role::Toolbar)
            .aria_label(words)
            .occlude()
            .relative()
            .child(measure.absolute().inset_0())
            .w_full()
            .max_w(u(860.))
            .px(u(16.))
            .py(u(8.))
            .flex()
            .flex_col()
            .gap(u(4.))
            .rounded(u(16.))
            .bg(look.float)
            .border_1()
            .border_color(look.line)
            .shadow(look.lifted())
            .children(rows)
            .test_support();
        let whole = div()
            .relative()
            .w(self.here.size.width)
            .flex()
            .justify_center()
            .opacity(part)
            .child(body)
            .when(leaves, |all| all.child(div().absolute().inset_0().occlude()));
        let float = anchored().anchor(Anchor::BottomLeft).position(place).child(whole);
        deferred(float).with_priority(40).into_any_element()
    }
}
