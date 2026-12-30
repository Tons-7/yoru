use std::sync::{Arc, OnceLock};
use std::time::Duration;

use gpui::{Context, Task};

use super::lead::{Main, Part, Told};
use crate::rules::schedule::Clock;
use crate::rules::show::{NextSeason, Watching, is_film};
use crate::server::browse::Card;
use crate::server::episodes::{Episode, Episodes};
use crate::server::settings::Prefs;
use crate::server::shows::{Extra, Franchise, Page};
use crate::state::fetching::{CastOf, EpisodeList, ExtrasOf, PrefsOf, SeasonsOf, ShowCard, ShowPage};
use crate::state::store::{self, Change, Look, Watch, watch};
use crate::system::motion;

const TICK: Duration = Duration::from_secs(30);
const SLOW: Duration = Duration::from_secs(5);

pub fn clock() -> Clock {
    static DAY_CLOCK: OnceLock<bool> = OnceLock::new();
    let hour24 = *DAY_CLOCK.get_or_init(|| motion::now().day_clock);
    Clock { now_millis: jiff::Timestamp::now().as_millisecond(), zone: jiff::tz::TimeZone::system(), hour24 }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Known {
    pub title: String,
    pub cover: Option<String>,
    pub colour: Option<String>,
    pub film: bool,
}

fn told(text: &str) -> Option<String> {
    (!text.is_empty()).then(|| text.to_string())
}

impl Known {
    fn of_page(page: &Page) -> Self {
        let facts = &page.facts;
        Self {
            title: page.title.clone(),
            cover: told(&facts.cover).or_else(|| page.cover.clone()),
            colour: told(&facts.color),
            film: is_film(facts),
        }
    }

    fn of_card(card: &Card) -> Self {
        Self {
            title: card.title.clone(),
            cover: card.cover_large.clone().or_else(|| card.cover.clone()),
            colour: card.color.clone(),
            film: card.format.as_deref().is_some_and(|format| format.eq_ignore_ascii_case("MOVIE")),
        }
    }
}

pub struct Whole {
    pub id: i64,
    page: Watch<ShowPage>,
    episodes: Watch<EpisodeList>,
    seasons: Watch<SeasonsOf>,
    prefs: Watch<PrefsOf>,
    following: Option<Watch<EpisodeList>>,
    extra: Option<Watch<ExtrasOf>>,
    prepared: Option<i64>,
    mal: Option<i64>,
    starting: bool,
    late: bool,
    _late: Task<()>,
    _ticks: Task<()>,
}

pub fn is_in<T>(look: &Look<T>) -> bool {
    !matches!(look, Look::Loading)
}

fn part<'a, T, R>(look: &'a Look<T>, items: impl Fn(&'a T) -> &'a [R]) -> Part<'a, R> {
    match look {
        Look::Loading => Part::Coming,
        look => Part::In(look.data().map_or(&[], |data| items(data))),
    }
}

impl Whole {
    pub fn new(id: i64, cx: &mut Context<Self>) -> Self {
        let ticks = cx.spawn(async move |whole, cx| {
            loop {
                cx.background_executor().timer(TICK).await;
                if whole.update(cx, |_, cx| cx.notify()).is_err() {
                    return;
                }
            }
        });
        let late = cx.spawn(async move |whole, cx| {
            cx.background_executor().timer(SLOW).await;
            whole
                .update(cx, |whole, cx| {
                    whole.late = true;
                    cx.notify();
                })
                .ok();
        });
        cx.observe_self(|whole, cx| whole.settle(cx)).detach();
        Self {
            id,
            page: watch(ShowPage(id), cx),
            episodes: watch(EpisodeList(id), cx),
            seasons: watch(SeasonsOf(id), cx),
            prefs: watch(PrefsOf(id), cx),
            following: None,
            extra: None,
            prepared: None,
            mal: None,
            starting: false,
            late: false,
            _late: late,
            _ticks: ticks,
        }
    }

    pub fn is_slow(&self, cx: &gpui::App) -> bool {
        self.late && matches!(self.page.look(cx), Look::Loading)
    }

    pub fn look(&self, cx: &gpui::App) -> Look<Page> {
        self.page.look(cx)
    }

    pub fn page(&self, cx: &gpui::App) -> Option<Arc<Page>> {
        self.page.data(cx)
    }

    pub fn card(&self, cx: &gpui::App) -> Option<Arc<Card>> {
        store::known(&ShowCard(self.id), cx)
    }

    pub fn known(&self, cx: &gpui::App) -> Known {
        let page = self.page(cx).map(|page| Known::of_page(&page));
        page.or_else(|| self.card(cx).map(|card| Known::of_card(&card))).unwrap_or_default()
    }

    pub fn film(&self, cx: &gpui::App) -> bool {
        self.known(cx).film && self.episodes(cx).is_none_or(|list| list.items.len() <= 1)
    }

    pub fn episodes_look(&self, cx: &gpui::App) -> Look<Episodes> {
        self.episodes.look(cx)
    }

    pub fn episodes(&self, cx: &gpui::App) -> Option<Arc<Episodes>> {
        self.episodes.data(cx)
    }

    pub fn seasons(&self, cx: &gpui::App) -> Look<Franchise> {
        self.seasons.look(cx)
    }

    pub fn prefs(&self, cx: &gpui::App) -> Option<Arc<Prefs>> {
        self.prefs.data(cx)
    }

    pub fn dubbed(&self, cx: &gpui::App) -> bool {
        self.prefs(cx).is_some_and(|prefs| prefs.word("audio.prefer") == "dub")
    }

    pub fn extra(&self, cx: &gpui::App) -> Look<Extra> {
        self.extra.as_ref().map_or(Look::Loading, |extra| extra.look(cx))
    }

    pub fn ready(&self, cx: &gpui::App) -> bool {
        self.page(cx).is_some() && is_in(&self.episodes.look(cx))
    }

    pub fn refresh(&self, cx: &mut Context<Self>) {
        self.page.again(cx);
        self.episodes.again(cx);
        self.seasons.again(cx);
        self.prefs.again(cx);
        if let Some(extra) = &self.extra {
            extra.again(cx);
        }
    }

    pub fn page_again(&self, cx: &mut Context<Self>) {
        self.page.again(cx);
    }

    pub fn episodes_again(&self, cx: &mut Context<Self>) {
        self.episodes.again(cx);
    }

    pub fn seasons_again(&self, cx: &mut Context<Self>) {
        self.seasons.again(cx);
    }

    pub fn extra_again(&self, cx: &mut Context<Self>) {
        if let Some(extra) = &self.extra {
            extra.again(cx);
        }
    }

    fn watching<T>(&self, cx: &gpui::App, read: impl FnOnce(Watching) -> T) -> Option<T> {
        let page = self.page(cx)?;
        let episodes = self.episodes(cx);
        let episodes: &[Episode] = episodes.as_ref().map_or(&[], |list| &list.items);
        let look = self.prefs.look(cx);
        let failed = is_in(&look).then_some(false);
        let skips_filler = look.data().map(|prefs| prefs.on("playback.skip_filler")).or(failed);
        Some(read(Watching { page: &page, episodes, skips_filler }))
    }

    pub fn main(&self, cx: &gpui::App) -> Main {
        if !self.ready(cx) {
            return Main::Unsure;
        }
        let seasons = self.seasons.look(cx);
        let following = self.following.as_ref().map_or(Look::Loading, |list| list.look(cx));
        self.watching(cx, |watching| {
            let seasons = part(&seasons, |all: &Franchise| all.seasons.as_slice());
            let following = part(&following, |list: &Episodes| list.items.as_slice());
            Told { id: self.id, watching, seasons, following }.main(&clock())
        })
        .unwrap_or_default()
    }

    pub fn starts(&mut self, starting: bool, cx: &mut Context<Self>) -> bool {
        let new = self.starting != starting;
        self.starting = starting;
        cx.notify();
        new
    }

    pub fn starting(&self) -> bool {
        self.starting
    }

    fn following_id(&self, cx: &gpui::App) -> Option<i64> {
        if !self.ready(cx) || !self.watching(cx, |watching| watching.finished())? {
            return None;
        }
        let seasons = self.seasons.look(cx);
        let next = NextSeason::after(self.id, &seasons.data()?.seasons)?;
        next.needs_episodes.then_some(next.season.id)
    }

    fn settle(&mut self, cx: &mut Context<Self>) {
        match (self.following_id(cx), &self.following) {
            (Some(id), Some(list)) if list.ask(cx).0 == id => {}
            (Some(id), _) => self.following = Some(watch(EpisodeList(id), cx)),
            (None, _) => {}
        }
        if self.extra.is_none() && self.ready(cx) {
            self.extra = Some(watch(ExtrasOf(self.id), cx));
        }
        self.prepare(cx);
        self.after_mal(cx);
    }

    fn prepare(&mut self, cx: &mut Context<Self>) {
        let main = self.main(cx);
        let Some(play) = main.play().filter(|play| play.show == self.id) else { return };
        let (id, episode) = (self.id, play.episode);
        if self.prepared.replace(episode) != Some(episode) {
            Change::new(move |yoru| yoru.prepare(id, episode, 0)).otherwise(|_, _| {}).send(cx);
        }
    }

    fn after_mal(&mut self, cx: &mut Context<Self>) {
        let mal = self.page(cx).and_then(|page| page.mal_id).filter(|mal| *mal > 0);
        if mal.is_none() || self.mal.is_some() {
            return;
        }
        self.mal = mal;
        if store::known(&ExtrasOf(self.id), cx).is_some_and(|extra| nothing_in(&extra)) {
            self.extra_again(cx);
        }
        if store::known(&CastOf(self.id), cx).is_some_and(|cast| cast.is_empty()) {
            watch(CastOf(self.id), cx).again(cx);
        }
    }
}

fn nothing_in(extra: &Extra) -> bool {
    extra.openings.is_empty() && extra.endings.is_empty() && extra.staff.is_empty() && extra.trailer.is_empty()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_answer_without_music_or_people_is_asked_for_again() {
        assert!(nothing_in(&Extra::default()));
        assert!(!nothing_in(&Extra { trailer: "https://youtu.be/abcdef12345".into(), ..Extra::default() }));
    }

    #[test]
    fn a_failed_part_counts_as_in() {
        assert!(is_in(&Look::<Page>::Away));
        assert!(!is_in(&Look::<Page>::Loading));
        assert!(matches!(part(&Look::<Page>::Away, |page| page.facts.genres.as_slice()), Part::In([])));
    }
}
