use std::time::{SystemTime, UNIX_EPOCH};

use futures::channel::oneshot;
use gpui::{Context, SharedString, Task, Window};

use super::feed::searching;
use super::{Browse, recent};
use crate::nav;
use crate::rules::search::{Link, PER_PAGE, Query, Surprise, link_in, surprise, surprise_from};
use crate::server::{Client, Fault, Reply, Trouble};
use crate::state::links::from_mal;
use crate::state::places::{Place, Watch};
use crate::state::store;

#[derive(Default)]
pub enum Going {
    #[default]
    Idle,
    Busy(SharedString, #[allow(dead_code)] Task<()>),
    Failed(SharedString),
}

impl Going {
    pub fn busy(&self) -> Option<&SharedString> {
        match self {
            Self::Busy(words, _) => Some(words),
            _ => None,
        }
    }

    pub fn failed(&self) -> Option<&SharedString> {
        match self {
            Self::Failed(words) => Some(words),
            _ => None,
        }
    }
}

fn aside<T: Send + 'static>(work: impl FnOnce() -> Reply<T> + Send + 'static) -> oneshot::Receiver<Reply<T>> {
    let (tell, told) = oneshot::channel();
    let named = std::thread::Builder::new().name("browse".into());
    if let Err(error) = named.spawn(move || drop(tell.send(work()))) {
        eprintln!("no thread for the answer: {error}");
    }
    told
}

fn chance() -> f64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    let mixed = (since.as_nanos() as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15);
    (mixed ^ (mixed >> 32)) as u32 as f64 / f64::from(u32::MAX)
}

fn lucky(yoru: &Client, query: &Query, pick: Surprise, loaded: Option<i64>, chance: f64) -> Reply<Option<i64>> {
    match pick {
        Surprise::Show(id) => Ok(Some(id)),
        Surprise::LoadFirst => {
            let found = yoru.browse(&query.for_grid(), 1, PER_PAGE)?;
            Ok(surprise_from(&found.items, chance))
        }
        Surprise::Ask { genres, format, year } => match yoru.random(&genres, &format, year) {
            Err(Fault { trouble: Trouble::Missing, .. }) if loaded.is_some() => Ok(loaded),
            told => told.map(|page| Some(page.id)),
        },
    }
}

impl Browse {
    pub(super) fn surprise(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.luck.busy().is_some() {
            return;
        }
        let query = self.query.clone();
        let loaded = if searching(&query) { Vec::new() } else { self.feed.read(cx).loaded(cx) };
        let chance = chance();
        let pick = surprise(&query, &loaded, chance);
        if let Surprise::Show(id) = pick {
            self.luck = Going::Idle;
            nav::open(Place::Show(id), window, cx);
            return cx.notify();
        }
        let known = surprise_from(&loaded, chance);
        let yoru = store::here(cx).read(cx).yoru().clone();
        let told = aside(move || lucky(&yoru, &query, pick, known, chance));
        let task = cx.spawn_in(window, async move |page, cx| {
            let answer = told.await;
            let done = move |page: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
                page.luck = match answer {
                    Ok(Ok(Some(id))) => {
                        if page.is_here(window, cx) {
                            nav::open(Place::Show(id), window, cx);
                        }
                        Going::Idle
                    }
                    Ok(Ok(None)) => Going::Failed("Nothing matches these filters".into()),
                    Ok(Err(fault)) => Going::Failed(fault.words.into()),
                    Err(_) => Going::Failed("Something went wrong. Try again.".into()),
                };
                cx.notify();
            };
            page.update_in(cx, done).ok();
        });
        self.luck = Going::Busy("Picking…".into(), task);
        cx.notify();
    }

    pub(super) fn follow(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(link) = link_in(text) else { return };
        self.linked = text.to_string();
        let yoru = store::here(cx).read(cx).yoru().clone();
        match link {
            Link::AniList(id) => self.arrive(Place::Show(id), window, cx),
            Link::MyAnimeList(mal) => {
                let ask = move || match yoru.show_from_mal(mal) {
                    Err(fault) if fault.trouble == Trouble::Missing => Ok(None),
                    found => found.map(Some),
                };
                self.wait_for("Opening the show…", ask, move |found| from_mal(found, mal), window, cx);
            }
            Link::Room(link) => {
                let room = link.clone();
                let join = move |state: crate::server::rooms::RoomState| {
                    Place::Watch(Watch {
                        show: state.anime_id,
                        episode: state.episode,
                        release: state.info_hash,
                        room: Some(room),
                    })
                };
                self.wait_for("Looking for the room…", move || link.find().map(|room| room.state), join, window, cx);
            }
        }
    }

    fn wait_for<T: Send + 'static>(
        &mut self,
        says: &'static str,
        ask: impl FnOnce() -> Reply<T> + Send + 'static,
        place: impl FnOnce(T) -> Place + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let told = aside(ask);
        let task = cx.spawn_in(window, async move |page, cx| {
            let answer = told.await;
            let done = move |page: &mut Self, window: &mut Window, cx: &mut Context<Self>| match answer {
                Ok(Ok(got)) if page.is_here(window, cx) => page.arrive(place(got), window, cx),
                Ok(Ok(_)) => page.link = Going::Idle,
                Ok(Err(fault)) => page.link = Going::Failed(fault.words.into()),
                Err(_) => page.link = Going::Failed("Yoru couldn't open this link.".into()),
            };
            page.update_in(cx, |page, window, cx| {
                done(page, window, cx);
                cx.notify();
            })
            .ok();
        });
        self.link = Going::Busy(says.into(), task);
        cx.notify();
    }

    fn arrive(&mut self, place: Place, window: &mut Window, cx: &mut Context<Self>) {
        self.link = Going::Idle;
        let text = self.query.wanted.text.clone();
        self.write_field(&text, window, cx);
        match place {
            Place::Watch(watch) => nav::play(watch, window, cx),
            place => _ = nav::open(place, window, cx),
        }
        cx.notify();
    }

    pub(super) fn enter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let typed = self.typed.clone();
        if link_in(&typed).is_some() {
            return self.follow(&typed, window, cx);
        }
        self.search_now(window, cx);
        recent::keep(&typed, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chance_stays_between_none_and_all() {
        assert!((0..200).all(|_| (0. ..=1.).contains(&chance())));
    }

    #[test]
    fn waiting_and_failing_have_their_words() {
        let busy = Going::Busy("Picking…".into(), Task::ready(()));
        assert_eq!(Going::Idle.busy(), None);
        assert_eq!(busy.busy().map(|it| it.to_string()), Some("Picking…".into()));
        assert_eq!(Going::Failed("No".into()).failed().map(|it| it.to_string()), Some("No".into()));
    }
}
