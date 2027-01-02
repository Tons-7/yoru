use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui::{App, Context, SharedString, Task};

use super::card::Card;
use crate::pages::browse::plan::Block;
use crate::rules::library::count_of;
use crate::rules::schedule::{Clock, my_list_line, out_days, out_now, show_count};
use crate::server::library::Next;
use crate::server::schedule::{Aired, Schedule as Week};
use crate::state::fetching::{JustAired, PrefsOf, UpNext, WeekAhead};
use crate::state::store::{Look, Watch, Why, watch};
use crate::system::motion;

const TICK: Duration = Duration::from_secs(30);
const DAYS: i64 = 7;
pub const OUT_MINE: &str = "recent.mine";
pub const COMING_MINE: &str = "schedule.mine";
pub const AWAY: &str = "Yoru isn't answering.";

pub fn clock() -> Clock {
    let hour24 = motion::day_clock();
    Clock { now_millis: jiff::Timestamp::now().as_millisecond(), zone: jiff::tz::TimeZone::system(), hour24 }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub enum State {
    #[default]
    Loading,
    Shown,
    Failed(SharedString),
}

#[derive(Clone, Default)]
pub struct Told {
    pub state: State,
    pub old: Option<&'static str>,
    pub partial: bool,
    pub faded: bool,
}

#[derive(Clone, Default)]
pub struct Out {
    pub told: Told,
    pub blocks: Vec<Block>,
    pub cards: Vec<Card>,
    pub line: Option<SharedString>,
    pub unwatched: usize,
}

#[derive(Clone, Default)]
pub struct Coming {
    pub told: Told,
    pub week: Option<Arc<Week>>,
    pub whole: Option<Arc<Week>>,
}

#[derive(Clone)]
pub struct View {
    pub clock: Clock,
    pub alerts_off: bool,
    pub mine: bool,
    pub out: Out,
    pub coming: Coming,
}

pub struct Feed {
    prefs: Watch<PrefsOf>,
    aired: Watch<JustAired>,
    queue: Option<Watch<UpNext>>,
    ahead: Option<Watch<WeekAhead>>,
    hours: i64,
    coming: bool,
    here: bool,
    view: Rc<View>,
    _ticks: Task<()>,
}

fn told_of<T>(look: &Look<T>) -> Told {
    let old = match look {
        Look::Old(_, Why::Failed(_)) => Some("Couldn't refresh, showing what was loaded."),
        Look::Old(_, Why::Away) => Some("Yoru isn't answering. This is what was loaded."),
        _ => None,
    };
    let state = match look {
        Look::Loading => State::Loading,
        Look::Shown(_) | Look::Old(..) => State::Shown,
        Look::Failed(fault) => State::Failed(fault.words.clone().into()),
        Look::Away => State::Failed(AWAY.into()),
    };
    Told { state, old, partial: false, faded: matches!(look, Look::Old(_, Why::Before)) }
}

fn out_of(items: &[Aired], queued: &[Next], hours: i64, mine: bool, clock: &Clock) -> Out {
    let aired = out_now(items, hours, clock);
    let own: Vec<&Aired> = aired.iter().copied().filter(|item| !mine || item.on_list).collect();
    let mut out = Out {
        line: my_list_line(&aired).filter(|_| mine).map(Into::into),
        unwatched: show_count(aired.iter().copied().filter(|item| item.on_list && !item.watched)),
        ..Out::default()
    };
    for day in out_days(&own, clock) {
        let note = count_of(day.shows.len() as i64, "show").into();
        out.blocks.push(Block { title: day.heading.into(), note, count: day.shows.len(), ..Block::default() });
        out.cards.extend(day.shows.iter().map(|show| {
            let id = show.newest.anime_id;
            let waits: Vec<i64> = queued.iter().filter(|it| it.anime_id == id).map(|it| it.episode).collect();
            Card::of(show, &waits, clock)
        }));
    }
    out
}

fn only_mine(week: &Week) -> Week {
    let mut own = week.clone();
    own.items.retain(|item| item.on_list);
    for day in &mut own.days {
        day.items.retain(|item| item.on_list);
    }
    own
}

impl Feed {
    pub fn new(coming: bool, hours: i64, cx: &mut Context<Self>) -> Self {
        let ticks = cx.spawn(async move |feed, cx| {
            loop {
                cx.background_executor().timer(TICK).await;
                let _ = feed.update(cx, |feed: &mut Self, cx| {
                    if feed.here {
                        cx.notify();
                    }
                });
            }
        });
        cx.observe_self(|feed, cx| feed.settle(cx)).detach();
        let clock = clock();
        let view = View {
            clock: clock.clone(),
            alerts_off: false,
            mine: false,
            out: Out::default(),
            coming: Coming::default(),
        };
        let mut feed = Self {
            prefs: watch(PrefsOf(0), cx),
            aired: watch(JustAired(hours, clock.ask_today().minutes_east), cx),
            queue: None,
            ahead: None,
            hours,
            coming,
            here: true,
            view: Rc::new(view),
            _ticks: ticks,
        };
        feed.settle(cx);
        feed
    }

    pub fn view(&self) -> Rc<View> {
        self.view.clone()
    }

    pub fn show(&mut self, coming: bool, hours: i64, cx: &mut Context<Self>) {
        if (self.coming, self.hours) != (coming, hours) {
            (self.coming, self.hours) = (coming, hours);
            cx.notify();
        }
    }

    pub fn here(&mut self, here: bool, cx: &mut Context<Self>) {
        if self.here != here {
            self.here = here;
            cx.notify();
        }
    }

    pub fn again(&mut self, cx: &mut Context<Self>) {
        if !self.coming {
            return self.aired.again(cx);
        }
        if let Some(ahead) = &self.ahead {
            ahead.again(cx);
        }
    }

    fn mine(&self, key: &str, cx: &App) -> bool {
        self.prefs.data(cx).is_some_and(|prefs| prefs.on(key))
    }

    fn settle(&mut self, cx: &mut Context<Self>) {
        let clock = clock();
        self.ask(&clock, cx);
        self.view = Rc::new(self.build(clock, cx));
    }

    fn ask(&mut self, clock: &Clock, cx: &mut Context<Self>) {
        let today = clock.ask_today();
        self.aired.turn(JustAired(self.hours, today.minutes_east), cx);
        self.aired.hold(!self.here, cx);
        self.prefs.hold(!self.here, cx);
        if !self.coming && self.queue.is_none() {
            self.queue = Some(watch(UpNext, cx));
        }
        if let Some(queue) = &self.queue {
            queue.hold(!self.here || self.coming, cx);
        }
        let known = !matches!(self.prefs.look(cx), Look::Loading);
        if self.coming && known {
            let week = crate::server::schedule::Week { days: DAYS, ..today };
            let ask = WeekAhead(week, 1);
            match &mut self.ahead {
                Some(ahead) => ahead.turn(ask, cx),
                None => self.ahead = Some(watch(ask, cx)),
            }
        }
        if let Some(ahead) = &self.ahead {
            ahead.hold(!self.here || !self.coming, cx);
        }
    }

    fn build(&self, clock: Clock, cx: &App) -> View {
        let look = self.aired.look(cx);
        let mine = self.mine(if self.coming { COMING_MINE } else { OUT_MINE }, cx);
        let queued = self.queue.as_ref().and_then(|queue| queue.data(cx));
        let queued = queued.as_ref().map_or(&[][..], |all| all.as_slice());
        let own = !self.coming && mine;
        let shown = |week: &Arc<Week>| out_of(&week.items, queued, self.hours, own, &clock);
        let mut out = look.data().map_or_else(Out::default, shown);
        out.told = told_of(&look);
        out.told.partial = look.data().is_some_and(|week| week.partial);
        let ahead = self.ahead.as_ref().map(|ahead| ahead.look(cx));
        let mut coming = Coming::default();
        if let Some(look) = ahead {
            coming.told = told_of(&look);
            coming.whole = look.data().cloned();
            coming.week = look.data().map(|week| if mine { Arc::new(only_mine(week)) } else { week.clone() });
            coming.told.partial = coming.week.as_ref().is_some_and(|week| week.partial);
        }
        let alerts_off = self.prefs.data(cx).is_some_and(|prefs| prefs.word("notify.enabled") == "false");
        View { clock, alerts_off, mine, out, coming }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_798_545_600;

    fn clock() -> Clock {
        Clock { now_millis: NOW * 1000, zone: jiff::tz::TimeZone::UTC, hour24: true }
    }

    fn aired(id: i64, episode: i64, hours: i64, on_list: bool, watched: bool) -> Aired {
        let title = format!("Show {id}");
        Aired { anime_id: id, episode, airing_at: NOW - hours * 3600, title, on_list, watched, ..Aired::default() }
    }

    fn items() -> Vec<Aired> {
        vec![
            aired(1, 4, 1, true, false),
            aired(1, 3, 2, true, true),
            aired(2, 9, 3, false, false),
            aired(3, 1, 30, true, true),
            aired(4, 1, 200, true, false),
            aired(5, 1, -2, true, false),
        ]
    }

    #[test]
    fn one_card_for_each_show_and_day() {
        let out = out_of(&items(), &[], 72, false, &clock());
        assert_eq!(out.blocks.iter().map(|block| block.count).collect::<Vec<_>>(), [2, 1]);
        assert_eq!(out.blocks[0].note, "2 shows");
        assert_eq!(out.cards.iter().map(|card| card.id).collect::<Vec<_>>(), [1, 2, 3]);
        assert_eq!((out.unwatched, out.line), (1, None));
    }

    #[test]
    fn only_my_list_says_what_it_leaves_out() {
        let out = out_of(&items(), &[], 72, true, &clock());
        assert_eq!(out.cards.iter().map(|card| card.id).collect::<Vec<_>>(), [1, 3]);
        assert_eq!(out.line, Some("Your list · 2 of 3 shows.".into()));
        assert_eq!(out_of(&items(), &[], 24, true, &clock()).cards.len(), 1);
    }
}
