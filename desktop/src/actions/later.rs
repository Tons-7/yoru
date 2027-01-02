use gpui::prelude::*;
use gpui::{
    AnyElement, App, Context, Div, FocusHandle, Focusable, KeyDownEvent, Role, SharedString, Stateful, Window, div,
};
use gpui_kit::TestSupportExt as _;
use jiff::civil::Date;

use super::pc::again;
use super::things::{Show, clock};
use crate::here::alone;
use crate::look::{self, Words, u};
use crate::parts::button::{button, icon_button};
use crate::parts::controls::{Choice, select, switch};
use crate::parts::layers::{self, Act, At};
use crate::parts::{TARGET, ring};
use crate::rules::choosing::{episode_bytes, wont_fit};
use crate::rules::downloads::{self, Item, PutBack};
use crate::rules::later::{Pick, can_pick, how_many, month_of, next_month, times, weeks};
use crate::rules::schedule::month_name;
use crate::server::Client;
use crate::server::downloads::{Later, QueueState, Queued};
use crate::server::live::Stale;
use crate::state::fetching::{DownloadsNow, DriveSpace};
use crate::state::store::{self, Change, Watch, watch};
use crate::state::{saved, undo};

const WIDTH: f32 = 348.;
const LINE: &str = "downloads";
const DAYS: [&str; 7] = ["Mo", "Tu", "We", "Th", "Fr", "Sa", "Su"];

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Set {
    pub words: SharedString,
    pub note: SharedString,
    pub numbers: Vec<i64>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Plan {
    pub id: i64,
    pub title: String,
    pub film: bool,
    pub season: i64,
    pub sets: Vec<Set>,
    pub chosen: usize,
    pub was: Option<i64>,
}

impl Plan {
    pub fn of(show: &Show, season: i64, numbers: Vec<i64>) -> Self {
        let sets = vec![Set { numbers, ..Set::default() }];
        Self { id: show.id, title: show.title.clone(), film: show.film(), season, sets, ..Self::default() }
    }

    fn named(&self) -> &'static str {
        if self.was.is_some() { "Change day and time" } else { "Download later" }
    }
}

impl From<&Later> for Plan {
    fn from(later: &Later) -> Self {
        Self {
            id: later.anime_id,
            title: later.title.clone(),
            film: later.film,
            season: later.season,
            sets: vec![Set { numbers: later.episodes.clone(), ..Set::default() }],
            chosen: 0,
            was: Some(later.start_at),
        }
    }
}

fn change<T: Send + 'static>(run: impl Fn(&Client) -> crate::server::Reply<T> + Send + Sync + 'static) -> Change<T> {
    Change::new(run).in_line(LINE).makes_old(Stale::after_download_change())
}

fn whose(plan: &Plan, count: usize) -> String {
    if plan.film { plan.title.clone() } else { format!("{} of {}", how_many(count, false), plan.title) }
}

fn planned_before(id: i64, numbers: &[i64], cx: &App) -> Vec<(i64, i64, Vec<i64>)> {
    let Some(now) = store::known(&DownloadsNow, cx) else { return Vec::new() };
    let own = now.queue.later.iter().filter(|later| later.anime_id == id);
    let mine = |later: &Later| -> Vec<i64> {
        later.episodes.iter().copied().filter(|number| numbers.contains(number)).collect()
    };
    own.map(|later| (later.season, later.start_at, mine(later))).filter(|(_, _, some)| !some.is_empty()).collect()
}

type Waited = Vec<(Queued, Vec<PutBack>)>;

fn waited_before(id: i64, numbers: &[i64], cx: &App) -> Waited {
    let Some(now) = store::known(&DownloadsNow, cx) else { return Vec::new() };
    let waits = |wish: &&Queued| {
        let held = matches!(wish.state, QueueState::Pending | QueueState::Paused);
        held && wish.anime_id == id && numbers.contains(&wish.episode)
    };
    let line: Vec<Item> = now.queue.items.iter().map(|wish| Item::Wish(wish.clone(), None)).collect();
    now.queue.items.iter().filter(waits).map(|wish| (wish.clone(), downloads::put_back(wish, &line))).collect()
}

fn put_back(id: i64, numbers: Vec<i64>, before: Vec<(i64, i64, Vec<i64>)>, waited: Waited, cx: &mut App) {
    let fresh: Vec<i64> =
        numbers.into_iter().filter(|number| before.iter().all(|(_, _, some)| !some.contains(number))).collect();
    change(move |yoru| {
        if !fresh.is_empty() {
            yoru.drop_planned(id, &fresh)?;
        }
        before.iter().try_for_each(|(season, at, some)| yoru.plan_downloads(id, *season, some, *at).map(|_| ()))?;
        waited.iter().rev().try_for_each(|(wish, steps)| again(yoru, wish, steps))
    })
    .failing("Couldn't undo it")
    .send(cx);
}

fn plan_it(plan: &Plan, numbers: Vec<i64>, at: i64, here_too: bool, cx: &mut App) {
    let (id, season, title) = (plan.id, plan.season, plan.title.clone());
    let before = planned_before(id, &numbers, cx);
    let waited = waited_before(id, &numbers, cx);
    let on_device = saved::planned(id, &numbers, cx);
    let (sent, plan) = (numbers.clone(), plan.clone());
    change(move |yoru| yoru.plan_downloads(id, season, &sent, at))
        .failing(format!("Couldn't schedule {title}"))
        .then(move |planned, cx| {
            let words = planned_words(&plan, *planned, &clock().planned(at));
            saved::forget_plan(id, &numbers, cx);
            if here_too {
                saved::save_later(id, &title, &numbers, at, cx);
            }
            if *planned == 0 {
                undo::say(words, cx);
                return;
            }
            let (numbers, before, waited, title, on_device) =
                (numbers.clone(), before.clone(), waited.clone(), title.clone(), on_device.clone());
            let back = move |cx: &mut App| {
                saved::forget_plan(id, &numbers, cx);
                if let Some((_, at, _)) = before.first().filter(|_| !on_device.is_empty()) {
                    saved::save_later(id, &title, &on_device, *at, cx);
                }
                put_back(id, numbers, before, waited, cx);
            };
            undo::offer(words, &format!("later:{id}"), back, cx);
        })
        .send(cx);
}

fn planned_words(plan: &Plan, planned: usize, when: &str) -> String {
    if planned == 0 {
        return format!("{} is already downloading", plan.title);
    }
    let ending = if plan.film || planned == 1 { "s" } else { "" };
    format!("{} start{ending} {when}", whose(plan, planned))
}

pub fn drop_plan(later: &Later, cx: &mut App) {
    let (id, numbers, season, at) = (later.anime_id, later.episodes.clone(), later.season, later.start_at);
    let on_device = saved::planned(id, &numbers, cx);
    let (sent, title, chosen) = (numbers.clone(), later.title.clone(), later.chosen.clone());
    let words = format!("{} won't be downloaded", whose(&Plan::from(later), numbers.len()));
    change(move |yoru| yoru.drop_planned(id, &sent))
        .show::<DownloadsNow>(move |_, traffic| {
            let queue = std::sync::Arc::make_mut(&mut traffic.queue);
            queue.later.retain(|own| (own.anime_id, own.season, own.start_at) != (id, season, at));
        })
        .failing(format!("Couldn't cancel the download of {title}"))
        .then(move |(), cx| {
            saved::forget_plan(id, &numbers, cx);
            let (numbers, title, on_device, chosen) =
                (numbers.clone(), title.clone(), on_device.clone(), chosen.clone());
            let back = move |cx: &mut App| {
                saved::save_later(id, &title, &on_device, at, cx);
                change(move |yoru| yoru.plan_chosen(id, season, &numbers, at, &chosen))
                    .failing("Couldn't undo it")
                    .send(cx);
            };
            undo::offer(words.clone(), &format!("later:{id}"), back, cx);
        })
        .send(cx);
}

pub fn start_plan(later: &Later, cx: &mut App) {
    let (id, season, at, title) = (later.anime_id, later.season, later.start_at, later.title.clone());
    let on_device = saved::planned(id, &later.episodes, cx);
    let show = Show { id, title: title.clone(), format: later.film.then(|| "MOVIE".into()), ..Show::default() };
    let (also, name) = (on_device.clone(), title.clone());
    let done = move |cx: &mut App| {
        if !also.is_empty() {
            saved::save(id, &name, &also, cx);
        }
    };
    let (numbers, chosen) = (later.episodes.clone(), later.chosen.clone());
    let back = move |gone: Vec<i64>, cx: &mut App| {
        let (numbers, title, on_device, chosen) = (numbers.clone(), title.clone(), on_device.clone(), chosen.clone());
        change(move |yoru| {
            yoru.cancel_queued(id, &gone)?;
            yoru.plan_chosen(id, season, &numbers, at, &chosen)
        })
        .failing("Couldn't undo it")
        .then(move |_, cx| {
            on_device.iter().for_each(|number| saved::cancel((id, *number), cx));
            saved::save_later(id, &title, &on_device, at, cx);
        })
        .send(cx);
    };
    super::send::download_then(&show, season, later.episodes.clone(), done, back, cx);
}

pub fn plan_panel(plan: Plan, at: At, back: Option<Act>, window: &mut Window, cx: &mut App) {
    if plan.sets.iter().all(|set| set.numbers.is_empty()) {
        return;
    }
    let title = plan.named();
    let goes_back = back.is_some();
    let panel = cx.new(|cx| Panel::new(plan, goes_back, cx));
    let id = layers::panel(title, panel.clone(), at, WIDTH, window, cx);
    if let Some(back) = back {
        layers::goes_back(id, back, window, cx);
    }
    panel.update(cx, |panel, _| panel.layer = id);
}

struct Panel {
    plan: Plan,
    pick: Pick,
    month: Date,
    here_too: bool,
    goes_back: bool,
    layer: u64,
    focus: FocusHandle,
    traffic: Watch<DownloadsNow>,
    drive: Watch<DriveSpace>,
}

impl Focusable for Panel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Panel {
    fn new(plan: Plan, goes_back: bool, cx: &mut Context<Self>) -> Self {
        let clock = clock();
        let pick = plan.was.map_or_else(|| Pick::first(&clock), |was| Pick::of(&clock, was));
        let here_too = plan.was.is_some()
            && plan.sets.first().is_some_and(|set| !saved::planned(plan.id, &set.numbers, cx).is_empty());
        let focus = cx.focus_handle().tab_stop(true);
        let (traffic, drive) = (watch(DownloadsNow, cx), watch(DriveSpace, cx));
        Self { plan, pick, month: month_of(pick.day), here_too, goes_back, layer: 0, focus, traffic, drive }
    }

    fn wont_fit(&self, cx: &App) -> Option<String> {
        let (now, drive) = (self.traffic.data(cx)?, self.drive.data(cx)?);
        wont_fit(self.set().numbers.len(), episode_bytes(&now.downloads.items, self.plan.id), &drive)
    }

    fn head(&self, cx: &App) -> Div {
        let look = look::of(cx);
        let back = self.goes_back.then(|| {
            div().flex_none().ml(u(-10.)).child(icon_button("later-back", "arrow-left", "Back").on_click(
                |_, window, cx| {
                    window.defer(cx, |window, cx| {
                        layers::step_back(window, cx);
                    });
                },
            ))
        });
        let count = self.set().numbers.len();
        let whose = (self.plan.sets.len() < 2)
            .then(|| div().truncate().small_words().text_color(look.muted).child(whose(&self.plan, count)));
        let name = div()
            .id("later-name")
            .role(Role::Heading)
            .aria_label(self.plan.named())
            .strong_words()
            .text_color(look.text)
            .child(self.plan.named());
        let words = div().flex_1().min_w_0().child(name).children(whose);
        div().flex().items_center().gap(u(4.)).children(back).child(words)
    }

    fn set(&self) -> &Set {
        &self.plan.sets[self.plan.chosen.min(self.plan.sets.len() - 1)]
    }

    fn turn(&mut self, pick: Pick, cx: &mut Context<Self>) {
        self.pick = pick;
        self.month = month_of(pick.day);
        cx.notify();
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if !self.focus.is_focused(window) || event.keystroke.modifiers.modified() {
            return;
        }
        let clock = clock();
        let pick = match event.keystroke.key.as_str() {
            "left" => self.pick.moved(-1, &clock),
            "right" => self.pick.moved(1, &clock),
            "up" => self.pick.moved(-7, &clock),
            "down" => self.pick.moved(7, &clock),
            "pageup" => self.pick.moved(-28, &clock),
            "pagedown" => self.pick.moved(28, &clock),
            "home" => self.pick.on(clock.today(), &clock),
            "enter" => return self.done(window, cx),
            _ => return,
        };
        cx.stop_propagation();
        self.turn(pick, cx);
    }

    fn done(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        cx.stop_propagation();
        let clock = clock();
        let at = self.pick.at(&clock);
        if at <= clock.now() {
            return self.turn(self.pick.on(self.pick.day, &clock), cx);
        }
        let (plan, numbers, here_too) = (self.plan.clone(), self.set().numbers.clone(), self.here_too);
        let layer = self.layer;
        window.defer(cx, move |window, cx| {
            layers::close_one(layer, window, cx);
            plan_it(&plan, numbers, at, here_too, cx);
        });
    }

    fn which(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.plan.sets.len() < 2 {
            return None;
        }
        let one = |(at, set): (usize, &Set)| Choice::new(at.to_string(), set.words.clone()).note(set.note.clone());
        let choices: Vec<Choice> = self.plan.sets.iter().enumerate().map(one).collect();
        let panel = cx.weak_entity();
        let made = select("later-which", "Episodes", self.plan.chosen.to_string(), choices).wide().on_change(
            move |value, _, cx| {
                panel
                    .update(cx, |panel, cx| {
                        panel.plan.chosen = value.parse().unwrap_or(0);
                        cx.notify();
                    })
                    .ok();
            },
        );
        Some(made.into_any_element())
    }

    fn quick(&self, cx: &mut Context<Self>) -> Div {
        let clock = clock();
        let ahead = |days: i64| Pick { day: clock.today(), ..self.pick }.moved(days, &clock);
        let tonight = Pick::tonight(&clock).map(|pick| ("later-tonight", "Tonight", pick));
        let rest = [("later-tomorrow", "Tomorrow", ahead(1)), ("later-week", "In a week", ahead(7))];
        div().flex().flex_wrap().gap(u(8.)).children(tonight.into_iter().chain(rest).map(|(id, words, pick)| {
            button(id, words)
                .pill()
                .on(self.pick == pick)
                .on_click(cx.listener(move |panel, _, _, cx| panel.turn(pick, cx)))
        }))
    }

    fn day(&self, day: Option<Date>, place: usize, cx: &mut Context<Self>) -> Stateful<Div> {
        let look = look::of(cx);
        let cell = div().id(("later-day", place)).flex_1().h(u(TARGET)).flex().items_center().justify_center();
        let Some(day) = day else { return cell };
        let clock = clock();
        let (picked, today, fits) = (day == self.pick.day, day == clock.today(), can_pick(&clock, day));
        let over = look.hover_row;
        let ink = match (picked, fits) {
            (true, _) => look.on_accent,
            (_, true) => look.text,
            _ => look.muted,
        };
        let face = div()
            .size(u(40.))
            .flex()
            .items_center()
            .justify_center()
            .rounded_full()
            .label_words()
            .text_color(ink)
            .when(picked, |face| face.bg(look.accent))
            .when(today && !picked, |face| face.border_1().border_color(look.edge))
            .when(fits && !picked, |face| face.group_hover("day", move |face| face.bg(over)))
            .when(!fits, |face| face.opacity(0.4))
            .child(day.day().to_string());
        let named = clock.planned_day(day);
        cell.group("day")
            .role(Role::RadioButton)
            .aria_label(if fits { named } else { format!("{named}, can't be picked") })
            .aria_toggled(picked.into())
            .when(picked, |cell| cell.aria_active_descendant())
            .when(fits, |cell| {
                cell.cursor_pointer().on_click(cx.listener(move |panel, _, window, cx| {
                    panel.focus.focus(window, cx);
                    panel.turn(panel.pick.on(day, &super::things::clock()), cx);
                }))
            })
            .child(face)
    }

    fn calendar(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let look = look::of(cx).clone();
        let clock = clock();
        let first = self.month <= month_of(clock.today());
        let last = self.month >= month_of(crate::rules::later::last_day(&clock));
        let turn = |by: i64| {
            cx.listener(move |panel: &mut Self, _: &gpui::ClickEvent, _, cx| {
                panel.month = next_month(panel.month, by);
                cx.notify();
            })
        };
        let (back, ahead) = (turn(-1), turn(1));
        let name = SharedString::from(month_name(self.month));
        let bar = div()
            .flex()
            .items_center()
            .child(
                div()
                    .id("later-month")
                    .role(Role::Heading)
                    .aria_label(name.clone())
                    .flex_1()
                    .strong_words()
                    .text_color(look.text)
                    .child(name),
            )
            .child(
                icon_button("month-back", "chevron-left", "Month before")
                    .off(first.then(SharedString::default))
                    .on_click(back),
            )
            .child(
                icon_button("month-ahead", "chevron-right", "Next month")
                    .off(last.then(SharedString::default))
                    .on_click(ahead),
            );
        let names = div().flex().children(
            DAYS.map(|short| div().flex_1().h(u(24.)).text_center().tiny_words().text_color(look.muted).child(short)),
        );
        let mut place = 0;
        let mut rows = Vec::new();
        for week in weeks(self.month) {
            let cells: Vec<_> = week
                .into_iter()
                .map(|day| {
                    place += 1;
                    self.day(day, place, cx).test_support()
                })
                .collect();
            rows.push(div().flex().children(cells));
        }
        let ring = ring(&look);
        div().flex().flex_col().child(bar).child(names).child(
            div()
                .id("later-days")
                .role(Role::RadioGroup)
                .aria_label("Day")
                .track_focus(&self.focus)
                .rounded(u(12.))
                .focus_visible(move |days| days.shadow(ring))
                .flex()
                .flex_col()
                .children(rows),
        )
    }

    fn time(&self, cx: &mut Context<Self>) -> Div {
        let look = look::of(cx);
        let clock = clock();
        let mut all = times(&clock, self.pick.day);
        if !all.contains(&self.pick.minute) {
            all.push(self.pick.minute);
            all.sort_unstable();
        }
        let named = |minute: i64| clock.time(clock.moment(self.pick.day, minute));
        let choices: Vec<Choice> =
            all.into_iter().map(|minute| Choice::new(minute.to_string(), named(minute))).collect();
        let panel = cx.weak_entity();
        let made =
            select("later-time", "Time", self.pick.minute.to_string(), choices).on_change(move |value, _, cx| {
                panel
                    .update(cx, |panel, cx| {
                        panel.pick.minute = value.parse().unwrap_or(panel.pick.minute);
                        cx.notify();
                    })
                    .ok();
            });
        div()
            .flex()
            .items_center()
            .justify_between()
            .gap(u(12.))
            .child(div().label_words().text_color(look.text).child("Time"))
            .child(made)
    }

    fn save_too(&self, cx: &mut Context<Self>) -> Option<Div> {
        if !saved::takes_more(cx) {
            return None;
        }
        let look = look::of(cx);
        let panel = cx.weak_entity();
        let made = switch("later-save", "Save to this device too", self.here_too).on_change(move |on, _, cx| {
            panel
                .update(cx, |panel, cx| {
                    panel.here_too = on;
                    cx.notify();
                })
                .ok();
        });
        let words = div()
            .flex_1()
            .min_w_0()
            .child(div().label_words().text_color(look.text).child("Save to this device too"))
            .child(
                div()
                    .small_words()
                    .text_color(look.muted)
                    .child("When the PC has them and Yoru is open here. Then you can watch without the PC."),
            );
        Some(div().flex().items_center().gap(u(12.)).child(words).child(made))
    }
}

fn needs() -> &'static str {
    if alone() {
        "Yoru has to be open on this device then. If it isn't, this starts the next time you open it."
    } else if crate::parts::on_phone() {
        "The PC has to be on with Yoru running then. If it isn't, this starts the next time Yoru opens there."
    } else {
        concat!(here!(This), " has to be on with Yoru running then. If it isn't, this starts the next time Yoru opens.")
    }
}

impl Render for Panel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = look::of(cx);
        let (muted, wait) = (look.muted, look.wait);
        let clock = clock();
        let paused = self.traffic.data(cx).is_some_and(|now| now.queue.paused);
        let short = self.wont_fit(cx).map(|words| div().small_words().text_color(wait).child(words));
        let act = format!("Download {}", clock.planned_on(self.pick.at(&clock)));
        let which = self.which(cx);
        let head = self.head(cx);
        let quick = self.quick(cx);
        let time = self.time(cx);
        let save = self.save_too(cx);
        let calendar = self.calendar(cx).into_any_element();
        div()
            .id("later-panel")
            .on_key_down(cx.listener(|panel, event, window, cx| panel.key(event, window, cx)))
            .p(u(16.))
            .flex()
            .flex_col()
            .gap(u(12.))
            .child(head)
            .children(which)
            .child(quick)
            .child(calendar)
            .child(time)
            .children(save)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(u(2.))
                    .child(div().small_words().text_color(muted).child(needs()))
                    .children(short)
                    .when(paused, |words| {
                        words.child(
                            div()
                                .small_words()
                                .text_color(wait)
                                .child("Downloads are paused. Resume them before you leave, or nothing starts."),
                        )
                    }),
            )
            .child(
                button("later-plan", act)
                    .main()
                    .wide()
                    .on_click(cx.listener(|panel, _, window, cx| panel.done(window, cx))),
            )
    }
}
