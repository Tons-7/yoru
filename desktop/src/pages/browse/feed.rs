use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;
use std::time::Duration;

use gpui::{App, Context, SharedString, Task};

use super::faces::Face;
use super::plan::Block;
use crate::actions::clock;
use crate::rules::schedule::Clock;
use crate::rules::search::{
    Answers, COUNT_WAIT, PER_PAGE, Query, coming_groups, nothing_found, results, searches, tally, uses_library,
};
use crate::server::browse::{Card, Found, Wanted};
use crate::state::fetching::{BrowseCount, BrowsePage, PrefsOf, SearchMine};
use crate::state::store::{Look, Watch, Why, watch};

const TICK: Duration = Duration::from_secs(600);
const MOST_PAGES: usize = 120;
const EMPTY_PAGES: usize = 3;
const MINE: i64 = 8;
pub const AWAY: &str = "Yoru isn't answering.";

#[derive(Clone, Debug, Default, PartialEq)]
pub enum Tail {
    #[default]
    End,
    Loading(SharedString),
    More,
    AskMore,
    MoreFailed,
    Failed(SharedString),
    Nothing {
        title: SharedString,
        hint: &'static str,
        can_clear: bool,
        later_page: bool,
    },
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct View {
    pub blocks: Vec<Block>,
    pub faces: Vec<Face>,
    pub faded: bool,
    pub tail: Tail,
    pub count: Option<SharedString>,
    pub old: Option<&'static str>,
    pub saved_only: bool,
    pub japanese: bool,
    pub hidden: usize,
    pub alerts_off: bool,
    pub can_grow: bool,
    pub first_page: i64,
}

pub struct Feed {
    query: Query,
    loads: Vec<Watch<BrowsePage>>,
    wanted: usize,
    near: Range<usize>,
    here: bool,
    mine: Option<Watch<SearchMine>>,
    count: Option<Watch<BrowseCount>>,
    may_count: bool,
    wait: Option<Task<()>>,
    prefs: Watch<PrefsOf>,
    hide_mine: bool,
    known: HashMap<i64, bool>,
    view: Rc<View>,
    _ticks: Task<()>,
}

pub fn searching(query: &Query) -> bool {
    searches(&query.wanted.text)
}

fn grid_ask(query: &Query) -> Wanted {
    if !searching(query) {
        return query.for_grid();
    }
    Wanted { text: query.wanted.text.trim().into(), ..query.wanted.clone() }
}

fn merged<'a>(pages: &'a [std::sync::Arc<Found>]) -> Vec<(usize, &'a Card)> {
    let mut seen = std::collections::HashSet::new();
    let all = pages.iter().enumerate().flat_map(|(page, found)| found.items.iter().map(move |card| (page, card)));
    all.filter(|(_, card)| seen.insert(card.id)).collect()
}

fn block(title: &'static str, count: usize, alerts: bool) -> Block {
    Block { title: title.into(), count, alerts, ..Block::default() }
}

type Groups = Vec<(&'static str, Vec<usize>)>;

fn in_groups(query: &Query, cards: &[(usize, &Card)], first: &[Card], clock: &Clock) -> Option<Groups> {
    coming_groups(first, query, clock)?;
    let next = clock.next_season();
    let forced =
        Query { wanted: Wanted { season: next.season, year: next.year, ..Wanted::default() }, ..Query::default() };
    let owned: Vec<Card> = cards.iter().map(|(_, card)| (*card).clone()).collect();
    let place = |id: i64| owned.iter().position(|card| card.id == id);
    let groups = coming_groups(&owned, &forced, clock)?;
    Some(groups.into_iter().map(|(name, own)| (name, own.iter().filter_map(|card| place(card.id)).collect())).collect())
}

impl Feed {
    pub fn new(query: Query, pages: usize, hide_mine: bool, cx: &mut Context<Self>) -> Self {
        let ticks = cx.spawn(async move |feed, cx| {
            loop {
                cx.background_executor().timer(TICK).await;
                if feed.update(cx, |_: &mut Self, cx| cx.notify()).is_err() {
                    return;
                }
            }
        });
        cx.observe_self(|feed, cx| feed.settle(cx)).detach();
        let mut feed = Self {
            loads: Vec::new(),
            wanted: 1,
            near: 0..1,
            here: true,
            mine: None,
            count: None,
            may_count: false,
            wait: None,
            prefs: watch(PrefsOf(0), cx),
            hide_mine,
            known: HashMap::new(),
            view: Rc::default(),
            query: Query::default(),
            _ticks: ticks,
        };
        feed.start(query, pages, cx);
        feed
    }

    pub fn view(&self) -> Rc<View> {
        self.view.clone()
    }

    pub fn query(&self) -> &Query {
        &self.query
    }

    pub fn pages(&self) -> usize {
        self.loads.len()
    }

    fn ask(&self, at: usize) -> BrowsePage {
        BrowsePage(grid_ask(&self.query), self.query.page() + at as i64, PER_PAGE)
    }

    fn start(&mut self, query: Query, pages: usize, cx: &mut Context<Self>) {
        let keeps = searching(&self.query) && searching(&query) && !self.loads.is_empty();
        self.query = query;
        self.wanted = pages.clamp(1, MOST_PAGES);
        self.near = 0..1;
        self.known.clear();
        let ask = self.ask(0);
        self.loads.truncate(usize::from(keeps));
        match self.loads.first_mut() {
            Some(first) => {
                first.hold(false, cx);
                first.turn(ask, cx);
            }
            None => self.loads.push(watch(ask, cx)),
        }
        let mine = uses_library(&self.query).then(|| SearchMine(self.query.wanted.text.trim().into(), MINE));
        match (mine, &mut self.mine) {
            (Some(ask), Some(held)) => held.turn(ask, cx),
            (Some(ask), None) => self.mine = Some(watch(ask, cx)),
            (None, _) => self.mine = None,
        }
        (self.count, self.may_count) = (None, false);
        self.wait = Some(cx.spawn(async move |feed, cx| {
            cx.background_executor().timer(COUNT_WAIT).await;
            let _ = feed.update(cx, |feed, cx| {
                feed.may_count = true;
                cx.notify();
            });
        }));
        self.settle(cx);
        cx.notify();
    }

    pub fn turn(&mut self, query: Query, pages: usize, cx: &mut Context<Self>) {
        if query != self.query {
            self.start(query, pages, cx);
        }
    }

    pub fn hide_mine(&mut self, on: bool, cx: &mut Context<Self>) {
        if self.hide_mine != on {
            self.hide_mine = on;
            self.known.clear();
            cx.notify();
        }
    }

    pub fn more(&mut self, cx: &mut Context<Self>) {
        if self.view.can_grow {
            self.wanted = self.loads.len() + 1;
            cx.notify();
        }
    }

    pub fn seen(&mut self, near: Range<usize>, here: bool, cx: &mut Context<Self>) {
        if self.near == near && self.here == here {
            return;
        }
        (self.near, self.here) = (near, here);
        self.rest(cx);
    }

    fn rest(&mut self, cx: &mut Context<Self>) {
        for at in 0..self.loads.len() {
            let load = &self.loads[at];
            let rests = load.data(cx).is_some() && !(self.here && self.near.contains(&at));
            load.hold(rests, cx);
        }
        if let Some(mine) = &self.mine {
            mine.hold(!self.here && mine.data(cx).is_some(), cx);
        }
    }

    pub fn again(&mut self, cx: &mut Context<Self>) {
        for at in 0..self.loads.len() {
            if self.near.contains(&at) || self.loads[at].data(cx).is_none() {
                self.loads[at].again(cx);
            }
        }
        if let Some(mine) = &self.mine {
            mine.again(cx);
        }
    }

    fn settle(&mut self, cx: &mut Context<Self>) {
        self.grow(cx);
        self.view = Rc::new(self.build(cx));
        self.ask_count(cx);
    }

    fn grow(&mut self, cx: &mut Context<Self>) {
        let Some(last) = self.loads.last().map(|last| last.look(cx)) else { return };
        let settled = !matches!(last, Look::Old(_, Why::Before));
        let more = last.data().is_some_and(|found| found.has_more);
        if settled && more && self.loads.len() < self.wanted.min(MOST_PAGES) {
            let next = self.ask(self.loads.len());
            self.loads.push(watch(next, cx));
            self.rest(cx);
        }
    }

    fn ask_count(&mut self, cx: &mut Context<Self>) {
        if self.count.is_some() || !self.may_count {
            return;
        }
        let Some((found, page)) = self.last_page(cx) else { return };
        if tally(Some(&found), None, &self.query.on_page(page)).ask {
            self.count = Some(watch(BrowseCount(Wanted { sort: String::new(), ..grid_ask(&self.query) }), cx));
        }
    }

    fn last_page(&self, cx: &App) -> Option<(std::sync::Arc<Found>, i64)> {
        let looks = self.loads.iter().map(|load| load.look(cx));
        let shown: Vec<_> = looks.take_while(|look| !matches!(look, Look::Old(_, Why::Before))).collect();
        let at = shown.iter().rposition(|look| look.data().is_some())?;
        Some((shown[at].data()?.clone(), self.query.page() + at as i64))
    }

    fn count_line(&self, cx: &App) -> Option<SharedString> {
        let (found, page) = self.last_page(cx)?;
        let told = self.count.as_ref().and_then(|count| count.data(cx));
        tally(Some(&found), told.as_deref(), &self.query.on_page(page)).line(Some(&found), page).map(Into::into)
    }

    fn tail(&self, empty_pages: usize, cx: &App) -> Tail {
        match self.loads.last().map(|last| last.look(cx)) {
            Some(Look::Loading) => Tail::More,
            Some(Look::Failed(_) | Look::Away) => Tail::MoreFailed,
            Some(look) if look.data().is_some_and(|found| found.has_more) => {
                if self.loads.len() >= MOST_PAGES {
                    Tail::End
                } else if empty_pages >= EMPTY_PAGES {
                    Tail::AskMore
                } else {
                    Tail::More
                }
            }
            _ => Tail::End,
        }
    }

    fn nothing(&self) -> Tail {
        let told = nothing_found(&self.query, searching(&self.query));
        Tail::Nothing {
            title: told.title.into(),
            hint: told.hint,
            can_clear: told.can_clear,
            later_page: self.query.page() > 1,
        }
    }

    fn build(&mut self, cx: &App) -> View {
        let first = self.loads[0].look(cx);
        let old = match &first {
            Look::Old(_, Why::Failed(_)) => Some("Couldn't refresh, showing what was loaded."),
            Look::Old(_, Why::Away) => Some("Yoru isn't answering. This is what was loaded."),
            _ => None,
        };
        let mut view = View {
            old,
            alerts_off: self.prefs.data(cx).is_some_and(|prefs| prefs.word("notify.enabled") == "false"),
            japanese: first.data().is_some_and(|found| found.japanese_order),
            count: self.count_line(cx),
            first_page: self.query.page(),
            ..View::default()
        };
        if searching(&self.query) {
            self.found(&first, &mut view, cx);
        } else {
            self.listed(&first, &mut view, cx);
        }
        view.can_grow = matches!(view.tail, Tail::More | Tail::AskMore)
            && !matches!(self.loads.last().map(|last| last.look(cx)), None | Some(Look::Loading));
        view
    }

    fn pages_shown(&self, cx: &App) -> Vec<std::sync::Arc<Found>> {
        self.loads.iter().map_while(|load| load.data(cx)).collect()
    }

    fn listed(&mut self, first: &Look<Found>, view: &mut View, cx: &App) {
        let clock = clock();
        let Some(page) = first.data() else {
            view.tail = match first {
                Look::Loading => Tail::Loading(SharedString::default()),
                Look::Failed(fault) => Tail::Failed(fault.words.clone().into()),
                _ => Tail::Failed(AWAY.into()),
            };
            return;
        };
        if page.items.is_empty() {
            view.tail = self.nothing();
            return;
        }
        let pages = self.pages_shown(cx);
        let mut cards = merged(&pages);
        if self.hide_mine {
            let before = cards.len();
            for (_, card) in &cards {
                self.known.entry(card.id).or_insert(card.list_status.is_some());
            }
            cards.retain(|(_, card)| self.known.get(&card.id) != Some(&true));
            view.hidden = before - cards.len();
        }
        let last = cards.last().map(|(page, _)| page + 1).unwrap_or(0);
        view.tail = self.tail(pages.len() - last, cx);
        let face = |(page, card): &(usize, &Card)| Face::of(card, *page, &clock);
        match in_groups(&self.query, &cards, &page.items, &clock) {
            Some(groups) => {
                for (name, own) in groups {
                    let alerts = name != crate::rules::schedule::ALREADY_OUT && !view.alerts_off;
                    view.blocks.push(block(name, own.len(), alerts));
                    view.faces.extend(own.into_iter().map(|at| face(&cards[at])));
                }
            }
            None => {
                view.blocks.push(block("", cards.len(), false));
                view.faces = cards.iter().map(face).collect();
            }
        }
    }

    fn found(&self, first: &Look<Found>, view: &mut View, cx: &App) {
        let clock = clock();
        let mine = self.mine.as_ref().map(|mine| mine.look(cx));
        let shelved = mine.as_ref().and_then(|look| look.data().cloned());
        let answers = Answers {
            all: first.data().map(|found| found.items.as_slice()),
            all_failed: matches!(first, Look::Failed(_) | Look::Away | Look::Old(_, Why::Failed(_) | Why::Away)),
            all_old: matches!(first, Look::Old(_, Why::Before)),
            mine: shelved.as_ref().map(|list| list.as_slice()),
            mine_failed: matches!(mine, Some(Look::Failed(_) | Look::Away)),
            mine_old: matches!(mine, Some(Look::Old(_, Why::Before))),
        };
        let told = results(&self.query, &answers);
        view.saved_only = told.saved_only;
        view.faded = answers.all_old || answers.mine_old;
        view.faces = told.library.iter().chain(&told.all).map(|hit| Face::hit(hit, &clock)).collect();
        let own = told.library.len();
        let mut all = told.all.len();
        if !answers.all_old {
            let pages = self.pages_shown(cx);
            let known: std::collections::HashSet<i64> = view.faces.iter().map(|face| face.show.id).collect();
            let later = merged(&pages).into_iter().filter(|(page, card)| *page > 0 && !known.contains(&card.id));
            view.faces.extend(later.map(|(page, card)| Face::of(card, page, &clock)));
            all = view.faces.len() - own;
        }
        if own > 0 {
            view.blocks.push(block("In your library", own, false));
        }
        let count = view.count.take().unwrap_or_default();
        if all > 0 {
            let count = if own > 0 { SharedString::default() } else { count };
            view.blocks.push(Block { note: count, ..block("All anime", all, false) });
        }
        view.tail = if told.waiting {
            Tail::Loading(if own > 0 { "All anime".into() } else { SharedString::default() })
        } else if told.nothing {
            self.nothing()
        } else if first.data().is_none() && !told.saved_only {
            match first {
                Look::Failed(fault) => Tail::Failed(fault.words.clone().into()),
                _ => Tail::Failed(AWAY.into()),
            }
        } else if first.data().is_none() || answers.all_old {
            Tail::End
        } else {
            self.tail(0, cx)
        };
    }

    pub fn loaded(&self, cx: &App) -> Vec<Card> {
        if searching(&self.query) {
            return Vec::new();
        }
        let pages = self.pages_shown(cx);
        merged(&pages).into_iter().map(|(_, card)| card.clone()).collect()
    }

    pub fn turn_alerts_on(&self, cx: &mut Context<Self>) {
        crate::actions::pref_change(0, "notify.enabled", "true", cx).send(cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    fn card(id: i64, status: &str, start: &str) -> Card {
        Card { id, status: Some(status.into()), start_date: start.into(), ..Card::default() }
    }

    fn clock() -> Clock {
        Clock { now_millis: 1_798_545_600_000, zone: jiff::tz::TimeZone::UTC, hour24: true }
    }

    #[test]
    fn a_show_on_two_pages_is_drawn_once() {
        let page = |ids: &[i64]| {
            Arc::new(Found { items: ids.iter().map(|id| card(*id, "FINISHED", "")).collect(), ..Found::default() })
        };
        let pages = [page(&[1, 2]), page(&[2, 3])];
        let shown: Vec<_> = merged(&pages).iter().map(|(page, card)| (*page, card.id)).collect();
        assert_eq!(shown, [(0, 1), (0, 2), (1, 3)]);
    }

    #[test]
    fn groups_stay_when_a_later_page_brings_shows_that_are_out() {
        let first = [card(1, "NOT_YET_RELEASED", "2027-06-01"), card(2, "NOT_YET_RELEASED", "2026-12-30")];
        let later = [card(3, "RELEASING", "2026-12-01"), card(4, "NOT_YET_RELEASED", "2027-01-05")];
        let all: Vec<(usize, &Card)> =
            first.iter().map(|card| (0, card)).chain(later.iter().map(|card| (1, card))).collect();
        let groups = in_groups(&Query::default(), &all, &first, &clock());
        let want = vec![
            ("This month", vec![1]),
            ("Next month", vec![3]),
            ("Later", vec![0]),
            (crate::rules::schedule::ALREADY_OUT, vec![2]),
        ];
        assert_eq!(groups, Some(want));
        assert_eq!(in_groups(&Query::default(), &all, &later, &clock()), None);
    }

    #[test]
    fn words_that_are_a_link_or_too_short_search_nothing() {
        let typed = |text: &str| Query::default().with_text(text);
        assert!(searching(&typed("frieren")) && !searching(&typed("f")));
        let link = Wanted { text: "https://anilist.co/anime/1".into(), ..Wanted::default() };
        assert!(!searching(&Query { wanted: link, ..Query::default() }));
        assert_eq!(grid_ask(&typed(" frieren ")).text, "frieren");
    }
}
