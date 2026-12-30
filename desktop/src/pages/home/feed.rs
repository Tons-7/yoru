use std::rc::Rc;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use gpui::{App, Context, SharedString, Task};

use super::faces::Face;
use super::kept;
use super::slides::Slide;
use super::strip::{Body, View};
use crate::pages::episodes::is_revealed;
use crate::pages::settings::own;
use crate::rules::home::{
    Layout, Load, Period, QueueCard, RELEASED_HOURS, Row, RowState, Told, airing_today, half_watched, hero_slides,
    queue_cards, recently_released, released, row_state, top_ten, up_next_state, up_next_summary, without_repeats,
};
use crate::rules::library::{count_of, whole_list};
use crate::rules::schedule::Clock;
use crate::server::browse::{Card, Discover};
use crate::server::library::{Next, Shelf, Shelved};
use crate::server::shows::ListStatus;
use crate::state::fetching::{
    AccountList, Ask, ContinueWatching, DiscoverRow, HomePicks, JustAired, LibraryCounts, LibraryPage, Picks, PrefsOf,
    UpNext, WeekAhead,
};
use crate::state::store::{Change, Look, Watch, Why, watch};
use crate::system::motion;

const TICK: Duration = Duration::from_secs(30);
const BEFORE_OTHER_PERIODS: Duration = Duration::from_secs(3);
const PICKS: i64 = 20;
const WATCHING: i64 = 100;

pub fn clock() -> Clock {
    static DAY_CLOCK: OnceLock<bool> = OnceLock::new();
    let hour24 = *DAY_CLOCK.get_or_init(|| motion::now().day_clock);
    Clock { now_millis: jiff::Timestamp::now().as_millisecond(), zone: jiff::tz::TimeZone::system(), hour24 }
}

#[derive(Default)]
pub struct Page {
    pub slides: Vec<Slide>,
    pub waiting: bool,
    pub rows: Vec<(Row, View)>,
    pub first: Option<(i64, i64)>,
    pub next_today: Option<(String, usize)>,
    pub away: bool,
}

pub struct Feed {
    prefs: Watch<PrefsOf>,
    trending: Watch<DiscoverRow>,
    top: Watch<DiscoverRow>,
    period: Period,
    queue: Option<Watch<UpNext>>,
    going: Option<Watch<ContinueWatching>>,
    released: Option<Watch<JustAired>>,
    airing: Option<Watch<WeekAhead>>,
    for_you: Option<Watch<HomePicks>>,
    sequels: Option<Watch<HomePicks>>,
    season: Option<Watch<DiscoverRow>>,
    upcoming: Option<Watch<DiscoverRow>>,
    counts: Option<Watch<LibraryCounts>>,
    accounts: Option<Watch<AccountList>>,
    watching: Option<Watch<LibraryPage>>,
    others: Vec<Watch<DiscoverRow>>,
    soon: Option<Task<()>>,
    asked_day: String,
    page: Page,
    _ticks: Task<()>,
}

fn list(sort: &str, count: i64) -> DiscoverRow {
    DiscoverRow(sort.into(), count)
}

fn period_list(period: Period) -> DiscoverRow {
    list(period.sort(), period.ask())
}

fn want<A: Ask>(held: &mut Option<Watch<A>>, wanted: bool, ask: impl FnOnce() -> A, cx: &mut Context<Feed>) {
    match (wanted, held.is_some()) {
        (true, false) => *held = Some(watch(ask(), cx)),
        (false, true) => *held = None,
        _ => {}
    }
}

fn look_of<A: Ask>(held: &Option<Watch<A>>, cx: &App) -> Look<A::Got> {
    held.as_ref().map_or(Look::Loading, |held| held.look(cx))
}

fn load<T>(look: &Look<T>) -> Load {
    match look {
        Look::Loading => Load::Waiting,
        look if look.data().is_some() => Load::Ready,
        _ => Load::Failed,
    }
}

fn again<A: Ask>(held: &Option<Watch<A>>, cx: &mut Context<Feed>) {
    if let Some(held) = held {
        held.again(cx);
    }
}

fn body<T>(row: Row, look: &Look<T>, folded: bool, faces: Vec<Face>) -> Body {
    if matches!(look, Look::Away) {
        return Body::Nothing;
    }
    match row_state(row, load(look), faces.is_empty(), folded) {
        RowState::Nothing => Body::Nothing,
        RowState::Heading => Body::Folded,
        RowState::Failed => Body::Failed,
        RowState::Loading => Body::Grey,
        RowState::Shown if faces.is_empty() && row == Row::Airing => Body::NoneToday,
        RowState::Shown => Body::Cards(Rc::new(faces)),
    }
}

fn next_out<'a>(shows: &'a [Shelved], now: i64) -> Option<(&'a Shelved, i64, i64)> {
    let coming = shows.iter().filter_map(|show| Some((show, show.next_episode?, show.next_airing_at?)));
    coming.filter(|(_, _, at)| *at > now).min_by_key(|(_, _, at)| *at)
}

pub fn caught_up_words(next: Option<(&str, i64, i64)>, clock: &Clock) -> String {
    let Some((title, episode, at)) = next else { return "You're all caught up.".into() };
    format!("You're all caught up. Next: {title} Ep {episode}, {}.", clock.day_and_time_inside(at))
}

impl Feed {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let ticks = cx.spawn(async move |feed, cx| {
            loop {
                cx.background_executor().timer(TICK).await;
                if feed.update(cx, |_, cx| cx.notify()).is_err() {
                    return;
                }
            }
        });
        own::install(cx);
        cx.observe_self(|feed, cx| feed.settle(cx)).detach();
        let mut feed = Self {
            prefs: watch(PrefsOf(0), cx),
            trending: watch(period_list(Period::Today), cx),
            top: watch(period_list(Period::Today), cx),
            period: Period::Today,
            queue: None,
            going: None,
            released: None,
            airing: None,
            for_you: None,
            sequels: None,
            season: None,
            upcoming: None,
            counts: None,
            accounts: None,
            watching: None,
            others: Vec::new(),
            soon: None,
            asked_day: String::new(),
            page: Page::default(),
            _ticks: ticks,
        };
        feed.settle(cx);
        feed
    }

    pub fn page(&self) -> &Page {
        &self.page
    }

    pub fn period(&self) -> Period {
        self.period
    }

    pub fn layout(&self, cx: &App) -> Layout {
        kept::layout(self.prefs.data(cx).as_deref(), cx)
    }

    pub fn turn(&mut self, period: Period, cx: &mut Context<Self>) {
        if self.period != period {
            self.period = period;
            self.top.turn(period_list(period), cx);
            cx.notify();
        }
    }

    pub fn again(&mut self, row: Row, cx: &mut Context<Self>) {
        match row {
            Row::UpNext => {
                again(&self.queue, cx);
                again(&self.going, cx);
            }
            Row::Released => again(&self.released, cx),
            Row::Airing => again(&self.airing, cx),
            Row::TopTen => self.top.again(cx),
            Row::ForYou => again(&self.for_you, cx),
            Row::Sequels => again(&self.sequels, cx),
            Row::Season => again(&self.season, cx),
            Row::Upcoming => again(&self.upcoming, cx),
        }
    }

    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        self.prefs.again(cx);
        self.trending.again(cx);
        for row in Row::ALL {
            if row != Row::TopTen || self.period != Period::Today {
                self.again(row, cx);
            }
        }
        again(&self.counts, cx);
        again(&self.watching, cx);
    }

    fn settle(&mut self, cx: &mut Context<Self>) {
        if let Some(prefs) = self.prefs.data(cx) {
            kept::remember(&prefs, cx);
        }
        let (clock, layout) = (clock(), self.layout(cx));
        self.ask(&layout, &clock, cx);
        self.page = self.build(&layout, &clock, cx);
        self.prepare(cx);
    }

    fn ask(&mut self, layout: &Layout, clock: &Clock, cx: &mut Context<Self>) {
        let known = self.prefs.data(cx).is_some();
        let shown = |row| layout.shown(row);
        let week = clock.ask_today();
        want(&mut self.queue, shown(Row::UpNext), || UpNext, cx);
        want(&mut self.going, shown(Row::UpNext), || ContinueWatching, cx);
        want(&mut self.released, shown(Row::Released), || JustAired(RELEASED_HOURS, week.minutes_east), cx);
        want(&mut self.airing, shown(Row::Airing), || WeekAhead(week.clone(), 0), cx);
        want(&mut self.for_you, known && shown(Row::ForYou), || HomePicks(Picks::ForYou), cx);
        want(&mut self.sequels, known && shown(Row::Sequels), || HomePicks(Picks::Sequels), cx);
        want(&mut self.season, shown(Row::Season), || list("season", PICKS), cx);
        want(&mut self.upcoming, shown(Row::Upcoming), || list("upcoming", PICKS), cx);
        let nothing = self.nothing_to_watch(cx);
        want(&mut self.counts, nothing, || LibraryCounts, cx);
        want(&mut self.accounts, nothing, || AccountList, cx);
        let airing = || Shelf { status: Some(ListStatus::Current), airing: true, ..whole_list() };
        want(&mut self.watching, nothing, || LibraryPage(airing(), 1, WATCHING), cx);
        self.ask_other_periods(layout, cx);
        self.ask_new_day(clock, cx);
    }

    fn nothing_to_watch(&self, cx: &App) -> bool {
        let (queue, going) = (look_of(&self.queue, cx), look_of(&self.going, cx));
        let empty = queue.data().is_some_and(|items| items.is_empty());
        empty && going.data().is_some_and(|page| page.items.is_empty())
    }

    fn ask_other_periods(&mut self, layout: &Layout, cx: &mut Context<Self>) {
        let open = layout.shown(Row::TopTen) && !layout.folded(Row::TopTen);
        if !open || self.soon.is_some() || load(&self.top.look(cx)) != Load::Ready {
            return;
        }
        self.soon = Some(cx.spawn(async move |feed, cx| {
            cx.background_executor().timer(BEFORE_OTHER_PERIODS).await;
            let _ = feed.update(cx, |feed, cx| {
                feed.others = Period::ALL.into_iter().map(|period| watch(period_list(period), cx)).collect();
            });
        }));
    }

    fn ask_new_day(&mut self, clock: &Clock, cx: &mut Context<Self>) {
        let Some(airing) = &self.airing else { return };
        let look = airing.look(cx);
        let old = look.data().is_some_and(|week| airing_today(&week.days, clock).ask_again);
        let today = clock.today().to_string();
        if old && matches!(look, Look::Shown(_)) && self.asked_day != today {
            self.asked_day = today;
            airing.again(cx);
        }
    }

    fn prepare(&mut self, cx: &mut Context<Self>) {
        let (queue, going) = (look_of(&self.queue, cx), look_of(&self.going, cx));
        let sure = matches!((queue, going), (Look::Shown(_), Look::Shown(_)));
        let Some((show, episode)) = self.page.first.filter(|_| sure) else { return };
        if kept::prepares(show, episode, cx) {
            Change::new(move |yoru| yoru.prepare(show, episode, 0)).otherwise(|_, _| {}).send(cx);
        }
    }

    fn build(&self, layout: &Layout, clock: &Clock, cx: &App) -> Page {
        let now = clock.now();
        let trending = self.trending.look(cx);
        let (queue, going) = (look_of(&self.queue, cx), look_of(&self.going, cx));
        let (for_you, sequels) = (look_of(&self.for_you, cx), look_of(&self.sequels, cx));
        let (season, upcoming) = (look_of(&self.season, cx), look_of(&self.upcoming, cx));
        let picks = |look: &Look<Vec<Card>>| look.data().cloned().unwrap_or_default();
        let listed = |look: &Look<Discover>| look.data().cloned().unwrap_or_default();
        let (yours, missed) = (picks(&for_you), picks(&sequels));
        let (trends, seasonal, coming) = (listed(&trending), listed(&season), listed(&upcoming));
        let queued: Arc<Vec<Next>> = queue.data().cloned().unwrap_or_default();
        let resuming = going.data().cloned();
        let resuming = resuming.as_ref().map_or(&[][..], |page| &page.items);
        let told = Told {
            trending: &trends.items,
            queue: &queued,
            resuming,
            for_you: &yours,
            sequels: &missed,
            season: &seasonal.items,
            upcoming: &coming.items,
        };
        let picked = without_repeats(&told, layout, clock);
        let faces = |cards: &[&Card], row: Row| -> Vec<Face> {
            let suggested = matches!(row, Row::ForYou | Row::Sequels);
            cards.iter().map(|card| Face::show(card, row.id(), suggested, clock)).collect()
        };
        let slides = hero_slides(&trends.items, now)
            .iter()
            .map(|slide| {
                let started = slide.next_episode(now).is_some_and(|next| half_watched(resuming, slide.card.id, next));
                Slide::of(slide, started, now)
            })
            .collect();
        let shown: Vec<Row> = layout.order.iter().copied().filter(|row| layout.shown(*row)).collect();
        let alerts_off = self.prefs.data(cx).is_some_and(|prefs| prefs.word("notify.enabled") == "false");
        let mut page = Page { slides, waiting: matches!(trending, Look::Loading), ..Page::default() };
        for row in shown {
            let folded = layout.folded(row);
            let mut view = View::default();
            view.body = match row {
                Row::UpNext => {
                    view.empty_list = queued.is_empty();
                    if !queued.is_empty() {
                        view.note = up_next_summary(&queued).into();
                    }
                    self.up_next(&queued, &picked.resuming, folded, clock, cx)
                }
                Row::Released => self.just_out(&queued, folded, clock, cx),
                Row::Airing => {
                    let (body, next, count) = self.today(folded, clock, cx);
                    page.next_today = next;
                    if count > 0 {
                        view.note = count_of(count as i64, "episode").into();
                    }
                    body
                }
                Row::TopTen => {
                    let look = self.top.look(cx);
                    view.period = self.period;
                    view.old = matches!(look, Look::Old(_, Why::Before));
                    self.ranks(&look, folded, clock)
                }
                Row::ForYou => body(row, &for_you, folded, faces(&picked.for_you, row)),
                Row::Sequels => body(row, &sequels, folded, faces(&picked.sequels, row)),
                Row::Season => body(row, &season, folded, faces(&picked.season, row)),
                Row::Upcoming => {
                    view.alerts_off = alerts_off;
                    if alerts_off {
                        view.note = "Alerts are off for every show".into();
                    }
                    body(row, &upcoming, folded, faces(&picked.upcoming, row))
                }
            };
            if view.body == Body::Folded {
                view.note = SharedString::default();
            }
            page.rows.push((row, view));
        }
        let drawn = |(_, view): &&mut (Row, View)| view.body != Body::Nothing;
        if let Some((_, view)) = page.rows.iter_mut().find(drawn) {
            view.first = true;
        }
        if let Some((_, view)) = page.rows.iter_mut().rfind(drawn) {
            view.last = true;
        }
        page.first = self.first(&queued, &picked.resuming);
        page.away = matches!(trending, Look::Away);
        page
    }

    fn first(&self, queued: &[Next], resuming: &[&Shelved]) -> Option<(i64, i64)> {
        let next = queue_cards(queued).first().map(|card| Face::queued(card, false));
        let face = next.or_else(|| resuming.first().map(|item| Face::going_on(item)))?;
        face.play.as_ref().map(|(episode, _)| (face.id(), *episode))
    }

    fn up_next(&self, queued: &[Next], resuming: &[&Shelved], folded: bool, clock: &Clock, cx: &App) -> Body {
        let (queue, going) = (look_of(&self.queue, cx), look_of(&self.going, cx));
        let cards = queue_cards(queued);
        let empty = cards.is_empty() && resuming.is_empty();
        if empty && (matches!(queue, Look::Away) || matches!(going, Look::Away)) {
            return Body::Nothing;
        }
        match up_next_state(load(&queue), load(&going), empty, folded) {
            RowState::Heading => Body::Folded,
            RowState::Failed => Body::Failed,
            RowState::Shown => {
                let queued =
                    |card: &QueueCard| Face::queued(card, is_revealed(card.first.anime_id, card.first.episode, cx));
                let faces = cards.iter().map(queued).chain(resuming.iter().map(|item| Face::going_on(item)));
                Body::Cards(Rc::new(faces.collect()))
            }
            _ if folded => Body::Folded,
            _ if !self.nothing_to_watch(cx) => Body::Grey,
            _ => self.all_seen(clock, cx),
        }
    }

    fn all_seen(&self, clock: &Clock, cx: &App) -> Body {
        let counts = look_of(&self.counts, cx);
        if matches!(counts, Look::Loading) {
            return Body::Grey;
        }
        if counts.data().is_some_and(|counts| counts.total == 0) {
            let accounts = look_of(&self.accounts, cx);
            return Body::Start(accounts.data().is_some_and(|all| all.iter().any(|one| one.connected)));
        }
        let shows = look_of(&self.watching, cx);
        let next = shows.data().and_then(|page| {
            let (show, episode, at) = next_out(&page.items, clock.now())?;
            Some((show.id, show.title.clone(), episode, at))
        });
        let told = next.as_ref().map(|(_, title, episode, at)| (title.as_str(), *episode, *at));
        Body::CaughtUp(caught_up_words(told, clock).into(), next.as_ref().map(|(id, ..)| *id))
    }

    fn just_out(&self, queued: &[Next], folded: bool, clock: &Clock, cx: &App) -> Body {
        let look = look_of(&self.released, cx);
        let faces = look.data().map(|week| {
            let out = recently_released(&week.items, clock);
            let waits = |show: i64| -> Vec<i64> {
                queued.iter().filter(|it| it.anime_id == show).map(|it| it.episode).collect()
            };
            out.into_iter().map(|item| Face::out(&released(item, &[], &waits(item.anime_id), clock))).collect()
        });
        body(Row::Released, &look, folded, faces.unwrap_or_default())
    }

    fn today(&self, folded: bool, clock: &Clock, cx: &App) -> (Body, Option<(String, usize)>, usize) {
        let look = look_of(&self.airing, cx);
        let mut next = None;
        let faces: Vec<Face> = look.data().map_or_else(Vec::new, |week| {
            let today = airing_today(&week.days, clock);
            let Some(day) = today.day else { return Vec::new() };
            next = today.next.map(|at| (day.date.clone(), at));
            let items = day.items.iter().enumerate();
            items.map(|(at, item)| Face::today(item, today.next == Some(at), clock)).collect()
        });
        let count = faces.len();
        (body(Row::Airing, &look, folded, faces), next, count)
    }

    fn ranks(&self, look: &Look<Discover>, folded: bool, clock: &Clock) -> Body {
        let faces = look.data().map(|list| {
            let cards = top_ten(&list.items).iter().enumerate();
            cards.map(|(at, card)| Face::show(card, "top", false, clock).ranked(at + 1)).collect()
        });
        body(Row::TopTen, look, folded, faces.unwrap_or_default())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clock() -> Clock {
        Clock { now_millis: 1_800_000_000_000, zone: jiff::tz::TimeZone::UTC, hour24: true }
    }

    fn show(id: i64, next: Option<(i64, i64)>) -> Shelved {
        let (episode, at) = next.unzip();
        Shelved { id, title: format!("T{id}"), next_episode: episode, next_airing_at: at, ..Shelved::default() }
    }

    #[test]
    fn the_soonest_episode_still_to_come_is_named() {
        let now = clock().now();
        let nexts = [None, Some((8, now + 90_000)), Some((4, now + 600)), Some((2, now - 5))];
        let shows: Vec<_> = (1..).zip(nexts).map(|(id, next)| show(id, next)).collect();
        let (first, episode, at) = next_out(&shows, now).unwrap();
        assert_eq!((first.id, episode, at), (3, 4, now + 600));
        assert!(next_out(&shows[..1], now).is_none());
    }

    #[test]
    fn caught_up_says_what_comes_next() {
        assert_eq!(caught_up_words(None, &clock()), "You're all caught up.");
        let words = caught_up_words(Some(("Frieren", 8, clock().now() + 600)), &clock());
        assert_eq!(words, "You're all caught up. Next: Frieren Ep 8, today 08:10.");
    }

    #[test]
    fn a_row_hides_while_yoru_is_away_and_says_so_when_it_failed() {
        let fault = Arc::new(crate::server::Fault::words(crate::server::Trouble::Failed, "no"));
        assert_eq!(body::<()>(Row::Season, &Look::Away, false, Vec::new()), Body::Nothing);
        assert_eq!(body::<()>(Row::Season, &Look::Failed(fault.clone()), false, Vec::new()), Body::Failed);
        assert_eq!(body::<()>(Row::Season, &Look::Failed(fault), true, Vec::new()), Body::Folded);
        assert_eq!(body::<()>(Row::Season, &Look::Loading, false, Vec::new()), Body::Grey);
        assert_eq!(body::<()>(Row::ForYou, &Look::Loading, false, Vec::new()), Body::Nothing);
        assert_eq!(body(Row::Airing, &Look::Shown(Arc::new(())), false, Vec::new()), Body::NoneToday);
    }
}
