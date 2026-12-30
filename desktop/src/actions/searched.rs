use std::collections::HashMap;
use std::time::{Duration, Instant};

use futures::FutureExt as _;
use futures::channel::oneshot::Receiver;
use futures::future::Shared;
use gpui::{App, EntityId, Global};

use crate::server::Reply;
use crate::server::episodes::{Audio, Releases};
use crate::state::store;

const KEPT: Duration = Duration::from_secs(10 * 60);

pub type Told = Shared<Receiver<Reply<Releases>>>;

#[derive(Clone, Debug, PartialEq)]
pub struct Asked {
    pub show: i64,
    pub episode: i64,
    pub season: i64,
    pub audio: Option<Audio>,
}

#[derive(Clone)]
pub struct Search {
    pub told: Told,
    pub at: Instant,
}

impl Search {
    pub fn answer(&self) -> Option<Reply<Releases>> {
        self.told.clone().now_or_never()?.ok()
    }

    fn worth_keeping(&self, now: Instant) -> bool {
        match self.told.clone().now_or_never() {
            None => true,
            Some(Ok(Ok(found))) => !found.results.is_empty() && now.duration_since(self.at) < KEPT,
            Some(_) => false,
        }
    }
}

#[derive(Default)]
struct Searches {
    of: Option<(EntityId, u64)>,
    kept: HashMap<(i64, i64), (Asked, Search)>,
}

impl Global for Searches {}

impl Searches {
    fn tidy(&mut self, of: (EntityId, u64), now: Instant) {
        if self.of != Some(of) {
            (self.of, self.kept) = (Some(of), HashMap::new());
        }
        self.kept.retain(|_, (_, search)| search.worth_keeping(now));
    }

    fn find(&self, asked: &Asked) -> Option<Search> {
        let (own, search) = self.kept.get(&(asked.show, asked.episode))?;
        (own == asked).then(|| search.clone())
    }
}

pub fn search(asked: Asked, fresh: bool, ask: impl FnOnce() -> Receiver<Reply<Releases>>, cx: &mut App) -> Search {
    let store = store::here(cx);
    let of = (store.entity_id(), store.read(cx).prefs_changed());
    let now = Instant::now();
    let searches = cx.default_global::<Searches>();
    searches.tidy(of, now);
    if let Some(known) = searches.find(&asked).filter(|_| !fresh) {
        return known;
    }
    let search = Search { told: ask().shared(), at: now };
    searches.kept.insert((asked.show, asked.episode), (asked, search.clone()));
    search
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use futures::channel::oneshot;
    use gpui::TestAppContext;

    use super::*;
    use crate::server::episodes::Release;
    use crate::server::live::Stale;
    use crate::server::{Client, Fault, Place, Trouble};

    fn asked(episode: i64) -> Asked {
        Asked { show: 7, episode, season: 0, audio: None }
    }

    fn some() -> Reply<Releases> {
        Ok(Releases { results: vec![Release::default()], ..Releases::default() })
    }

    #[gpui_kit::test]
    fn opening_the_list_again_does_not_search_again(cx: &mut TestAppContext) {
        cx.executor().allow_parking();
        cx.update(|cx| {
            store::start(Client::new(Place::at("http://127.0.0.1:9")), None, cx);
            let asks = Cell::new(0);
            let look = |episode: i64, fresh: bool, reply: Option<Reply<Releases>>, cx: &mut App| {
                let mut tell = None;
                let ask = || {
                    asks.set(asks.get() + 1);
                    let (own, told) = oneshot::channel();
                    match reply {
                        Some(reply) => drop(own.send(reply)),
                        None => tell = Some(own),
                    }
                    told
                };
                let search = search(asked(episode), fresh, ask, cx);
                (search, tell)
            };
            let (first, tell) = look(1, false, None, cx);
            assert!(first.answer().is_none());
            let (second, _) = look(1, false, None, cx);
            assert_eq!(asks.get(), 1);
            tell.expect("the first look asks").send(some()).expect("someone listens");
            assert_eq!(second.answer(), Some(some()));
            assert_eq!(look(1, false, None, cx).0.answer(), Some(some()));
            assert_eq!(asks.get(), 1);

            look(2, false, Some(some()), cx);
            look(1, true, Some(some()), cx);
            assert_eq!(asks.get(), 3);

            store::make_old(Stale::after_pref("quality.max_size", 0), cx);
            look(1, false, Some(Err(Fault::words(Trouble::Failed, "No."))), cx);
            look(1, false, Some(Ok(Releases::default())), cx);
            look(1, false, Some(some()), cx);
            assert_eq!(asks.get(), 6);
        });
    }

    #[test]
    fn a_list_is_kept_ten_minutes() {
        let (tell, told) = oneshot::channel();
        let search = Search { told: told.shared(), at: Instant::now() };
        assert!(search.worth_keeping(search.at + KEPT * 2));
        tell.send(some()).expect("someone listens");
        assert!(search.worth_keeping(search.at + KEPT / 2));
        assert!(!search.worth_keeping(search.at + KEPT));
    }
}
