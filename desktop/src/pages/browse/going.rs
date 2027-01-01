use futures::channel::oneshot;
use gpui::{Context, SharedString, Task, Window};

use super::{Browse, recent};
use crate::nav;
use crate::rules::search::{Link, link_in};
use crate::server::{Reply, Trouble};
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

impl Browse {
    pub(super) fn surprise(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        super::deck::open(&self.query, window, cx);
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
    fn waiting_and_failing_have_their_words() {
        let busy = Going::Busy("Opening…".into(), Task::ready(()));
        assert_eq!(Going::Idle.busy(), None);
        assert_eq!(busy.busy().map(|it| it.to_string()), Some("Opening…".into()));
        assert_eq!(Going::Failed("No".into()).failed().map(|it| it.to_string()), Some("No".into()));
    }
}
