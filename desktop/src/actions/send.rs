use std::collections::HashMap;

use gpui::{App, Global, Window};

use super::things::Show;
use crate::nav;
use crate::rules::alerts::{not_switched_words, switched_words};
use crate::rules::choosing::{lined_up_words as added_words, queued_words};
use crate::rules::home::{lined_up_words, not_interested_words, queue_moved, queue_with, removal};
use crate::rules::library::{count_of, marked_words, removed_words, score_text, status_after, status_label};
use crate::server::browse::Card;
use crate::server::downloads::Shift;
use crate::server::episodes::Marked;
use crate::server::library::{Forget, Next, Page as Paged, Shelved, Watched};
use crate::server::live::{Stale, Topic};
use crate::server::settings::Prefs;
use crate::server::shows::{Follow, ListStatus, Listed, Marks, Page};
use crate::server::watching::At;
use crate::server::{Client, Fault, Reply, Trouble};
use crate::state::fetching::{
    AlertShows, BrowsePage, ContinueWatching, DiscoverRow, DownloadsNow, EpisodeList, HistoryPage, HomePicks,
    LibraryPage, LikeThis, PrefsOf, SearchMine, SeasonsOf, ShowCard, ShowPage, UpNext, WholeLibrary,
};
use crate::state::places::Watch;
use crate::state::store::{self, Change};
use crate::state::undo;

const LIST: &str = "list";
const QUEUE: &str = "up next";
const PREFS: &str = "prefs";
const LINE: &str = "downloads";

#[derive(Default)]
struct Last(HashMap<String, u64>);

impl Global for Last {}

pub(super) fn instead(key: &str, say: impl FnOnce(&mut App) -> u64, cx: &mut App) {
    if let Some(old) = cx.default_global::<Last>().0.remove(key) {
        undo::dismiss(old, cx);
    }
    let id = say(cx);
    cx.default_global::<Last>().0.insert(key.into(), id);
}

pub struct Mine<'a> {
    pub status: &'a mut Option<ListStatus>,
    pub progress: &'a mut i64,
    pub score: Option<&'a mut i64>,
    pub favourite: Option<&'a mut bool>,
}

fn of_card(card: &mut Card) -> Mine<'_> {
    let favourite = card.favourite.as_mut();
    Mine { status: &mut card.list_status, progress: &mut card.progress, score: None, favourite }
}

fn of_shelved(item: &mut Shelved) -> Mine<'_> {
    let (score, favourite) = (Some(&mut item.score), Some(&mut item.favourite));
    Mine { status: &mut item.status, progress: &mut item.progress, score, favourite }
}

fn of_page(page: &mut Page) -> Mine<'_> {
    let (score, favourite) = (Some(&mut page.score), Some(&mut page.bookmark.favourite));
    Mine { status: &mut page.list_status, progress: &mut page.progress, score, favourite }
}

fn cards(cards: &mut [Card], id: i64, edit: &impl Fn(Mine)) {
    for card in cards.iter_mut().filter(|card| card.id == id) {
        edit(of_card(card));
        card.on_list = card.list_status.is_some();
    }
}

fn shelf(items: &mut [Shelved], id: i64, edit: &impl Fn(Mine)) {
    items.iter_mut().filter(|item| item.id == id).for_each(|item| edit(of_shelved(item)));
}

pub fn everywhere<T: Send + 'static>(change: Change<T>, id: i64, edit: impl Fn(Mine) + Clone + 'static) -> Change<T> {
    macro_rules! with {
        ($change:expr, $ask:ty, $got:ident, $edit:ident, $do:expr) => {{
            let $edit = edit.clone();
            $change.show::<$ask>(move |_, $got| $do)
        }};
    }
    let page = edit.clone();
    let change = change.show::<ShowPage>(move |ask, got| {
        if ask.0 == id {
            page(of_page(got));
            got.on_list = got.list_status.is_some();
        }
    });
    let own = edit.clone();
    let change = change.show::<ShowCard>(move |ask, got| {
        if ask.0 == id {
            cards(std::slice::from_mut(got), id, &own);
        }
    });
    let change = with!(change, LibraryPage, got, edit, shelf(&mut got.items, id, &edit));
    let change = with!(change, ContinueWatching, got, edit, shelf(&mut got.items, id, &edit));
    let change = with!(change, WholeLibrary, got, edit, shelf(got, id, &edit));
    let change = with!(change, SearchMine, got, edit, shelf(got, id, &edit));
    let change = with!(change, HomePicks, got, edit, cards(got, id, &edit));
    let change = with!(change, DiscoverRow, got, edit, cards(&mut got.items, id, &edit));
    let change = with!(change, BrowsePage, got, edit, cards(&mut got.items, id, &edit));
    let change = with!(change, LikeThis, got, edit, cards(&mut got.items, id, &edit));
    with!(change, SeasonsOf, got, edit, {
        for season in got.seasons.iter_mut().chain(&mut got.related).filter(|season| season.id == id) {
            let (status, progress) = (&mut season.list_status, &mut season.progress);
            edit(Mine { status, progress, score: None, favourite: None });
            season.on_list = season.list_status.is_some();
        }
    })
}

pub fn remember_alert(id: i64, follow: Option<&Follow>, cx: &mut App) {
    let Some(follow) = follow.cloned() else { return };
    let on = follow.on;
    store::amend::<ShowPage>(
        move |ask, page| {
            if ask.0 == id {
                page.notify = follow.clone();
            }
        },
        cx,
    );
    store::amend::<ShowCard>(
        move |ask, card| {
            if ask.0 == id {
                card.alert_on = Some(on);
            }
        },
        cx,
    );
}

fn list(run: impl Fn(&Client) -> Reply<Listed> + Send + Sync + 'static, id: i64) -> Change<Listed> {
    Change::new(run)
        .in_line(LIST)
        .makes_old(Stale::after_list_change())
        .then(move |told, cx| remember_alert(id, told.notify.as_ref(), cx))
}

pub fn status_change(id: i64, to: ListStatus) -> Change<Listed> {
    let edit = move |mine: Mine| {
        if to == ListStatus::Repeating && *mine.status != Some(ListStatus::Repeating) {
            *mine.progress = 0;
        }
        *mine.status = Some(to);
    };
    let change = list(move |yoru| yoru.set_status(id, to, None, false), id);
    everywhere(change, id, edit).failing("Couldn't change your list")
}

pub(super) fn status_back(show: &Show) -> Change<Listed> {
    let (id, before, progress, alert) = (show.id, show.status, show.progress, show.alert);
    let run = move |yoru: &Client| {
        let Some(before) = before else { return yoru.undo_add_to_list(id, alert == Some(true)) };
        let mut told = yoru.set_status(id, before, None, false)?;
        if alert == Some(true) && told.notify.as_ref().is_some_and(|follow| !follow.on) {
            told.notify = Some(yoru.set_alerts(id, true)?);
        }
        Ok(told)
    };
    let edit = move |mine: Mine| {
        *mine.status = before;
        *mine.progress = progress;
    };
    everywhere(list(run, id), id, edit).failing("Couldn't change your list")
}

pub fn status_words(title: &str, to: ListStatus) -> String {
    format!("{title} is on {}", status_label(Some(to)))
}

pub fn keep_listed(id: i64, cx: &mut App) {
    undo::bring_back(&format!("library:{id}"), cx);
    if let Some(removal) = cx.default_global::<Last>().0.remove("library") {
        undo::dismiss(removal, cx);
    }
}

pub fn set_status(show: &Show, to: ListStatus, cx: &mut App) {
    keep_listed(show.id, cx);
    let show = show.now(cx);
    if show.status == Some(to) {
        return;
    }
    let (id, words, key) = (show.id, status_words(&show.title, to), format!("status:{}", show.id));
    let again = show.clone();
    status_change(id, to)
        .then(move |told, cx| {
            remember_alert(id, told.notify.as_ref(), cx);
            let (words, back) = (words.clone(), show.clone());
            let safe = show.list_known && ![show.status, Some(to)].contains(&Some(ListStatus::Repeating));
            let say = |cx: &mut App| {
                if safe {
                    undo::offer(words, &format!("status:{id}"), move |cx| status_back(&back).send(cx), cx)
                } else {
                    undo::say(words, cx)
                }
            };
            instead(&key, say, cx);
        })
        .otherwise(move |fault, cx| {
            let again = again.clone();
            let words = format!("Couldn't change your list: {}", fault.words);
            undo::warn(words, Some(Box::new(move |cx| set_status(&again, to, cx))), cx);
        })
        .send(cx);
}

fn without(id: i64) -> impl Fn(&mut Vec<Shelved>) + Clone {
    move |items| items.retain(|item| item.id != id)
}

pub fn remove_show(show: &Show, cx: &mut App) {
    let show = show.now(cx);
    let (id, listed) = (show.id, show.status.is_some());
    let run = move |yoru: &Client| {
        if listed {
            return yoru.remove_from_list(id);
        }
        yoru.set_marks(id, &Marks { favourite: Some(false), ..Marks::default() })?;
        Ok(Listed { anime_id: id, ..Listed::default() })
    };
    let (gone, resting, whole) = (without(id), without(id), without(id));
    let change = everywhere(list(run, id), id, move |mine| {
        if listed {
            (*mine.status, *mine.progress) = (None, 0);
            mine.score.into_iter().for_each(|score| *score = 0);
        } else {
            mine.favourite.into_iter().for_each(|on| *on = false);
        }
    })
    .show::<LibraryPage>(move |_, page| {
        let before = page.items.len();
        gone(&mut page.items);
        page.total -= (before - page.items.len()) as i64;
    })
    .show::<ContinueWatching>(move |_, page| resting(&mut page.items))
    .show::<WholeLibrary>(move |_, shows| whole(shows))
    .failing(if listed {
        format!("Couldn't remove {}", show.title)
    } else {
        format!("Couldn't take {} out of favourites", show.title)
    });
    undo::later(change, removed_words(&show.shelved()), &format!("library:{id}"), cx);
}

pub fn remove_shows(shows: &[Show], cx: &mut App) {
    let shows: Vec<Show> = shows.iter().map(|show| show.now(cx)).filter(|show| show.status.is_some()).collect();
    if let [only] = &shows[..] {
        return remove_show(only, cx);
    }
    let ids: Vec<i64> = shows.iter().map(|show| show.id).collect();
    if ids.is_empty() {
        return;
    }
    let all = ids.clone();
    let run = move |yoru: &Client| {
        let failed: Vec<Fault> = all
            .iter()
            .filter_map(|id| yoru.remove_from_list(*id).err())
            .filter(|fault| fault.trouble != Trouble::Missing)
            .collect();
        match failed.first() {
            Some(first) => {
                let left = count_of(failed.len() as i64, "show");
                let words = format!("{left} of {} are still there. {}", all.len(), first.words);
                Err(Fault { words, ..first.clone() })
            }
            None => Ok(()),
        }
    };
    let words = format!("Removed {} from your library", count_of(ids.len() as i64, "show"));
    let gone = ids.clone();
    let resting = ids.clone();
    let whole = ids.clone();
    let mut change = Change::new(run)
        .in_line(LIST)
        .makes_old(Stale::after_list_change())
        .failing("Couldn't remove them")
        .show::<LibraryPage>(move |_, page| {
            let before = page.items.len();
            page.items.retain(|item| !gone.contains(&item.id));
            page.total -= (before - page.items.len()) as i64;
        })
        .show::<ContinueWatching>(move |_, page| page.items.retain(|item| !resting.contains(&item.id)))
        .show::<WholeLibrary>(move |_, shows| shows.retain(|item| !whole.contains(&item.id)));
    for id in ids {
        change = change.show::<ShowPage>(move |ask, page| {
            if ask.0 == id {
                (page.list_status, page.progress, page.score, page.on_list) = (None, 0, 0, false);
            }
        });
    }
    instead("library", |cx| undo::later(change, words, "library:many", cx), cx);
}

pub(super) fn told_list(told: &Listed, id: i64, cx: &mut App) -> i64 {
    remember_alert(id, told.notify.as_ref(), cx);
    1
}

pub fn from_start(id: i64, episode: i64, window: &Window, cx: &mut App) {
    let at = At { anime_id: id, episode, paused: true, last: true, ..At::default() };
    let here = window.window_handle();
    let play = move |cx: &mut App| {
        here.update(cx, |_, window, cx| nav::play(Watch::new(id, episode), window, cx)).ok();
    };
    let again = play;
    Change::new(move |yoru: &Client| yoru.report_place(&at))
        .in_line("place")
        .makes_old(Stale::show(id, &[Topic::Show, Topic::Episodes, Topic::Continue]))
        .then(move |_, cx| play(cx))
        .otherwise(move |fault, cx| {
            let words = format!("Couldn't start from the beginning: {}", fault.words);
            undo::warn(words, None, cx);
            again(cx);
        })
        .send(cx);
}

pub fn score_change(id: i64, score: i64) -> Change<i64> {
    let edit = move |mine: Mine| {
        mine.status.get_or_insert(ListStatus::Planning);
        mine.score.into_iter().for_each(|own| *own = score);
    };
    let run = move |yoru: &Client| yoru.set_score(id, score).map(|told| told.score);
    everywhere(Change::new(run), id, edit)
        .in_line(LIST)
        .makes_old(Stale::after_list_change())
        .failing("Couldn't save your score")
}

pub fn favourite_change(id: i64, on: bool) -> Change<bool> {
    let run =
        move |yoru: &Client| yoru.set_marks(id, &Marks { favourite: Some(on), ..Marks::default() }).map(|told| told.ok);
    everywhere(Change::new(run), id, move |mine| mine.favourite.into_iter().for_each(|own| *own = on))
        .in_line(LIST)
        .makes_old(Stale::after_list_change())
        .failing("Couldn't change Favourite")
}

pub fn set_favourite(show: &Show, on: bool, cx: &mut App) {
    let (id, title, known) = (show.id, show.title.clone(), show.favourite.is_some());
    keep_listed(id, cx);
    favourite_change(id, on)
        .then(move |_, cx| {
            let words = if on { format!("{title} is a favourite") } else { format!("Removed {title} from favourites") };
            let back = move |cx: &mut App| favourite_change(id, !on).send(cx);
            let key = format!("favourite:{id}");
            instead(&key, |cx| if known { undo::offer(words, &key, back, cx) } else { undo::say(words, cx) }, cx);
        })
        .send(cx);
}

pub fn set_score(show: &Show, score: i64, cx: &mut App) {
    keep_listed(show.id, cx);
    let show = show.now(cx);
    let (id, title, before) = (show.id, show.title.clone(), show.score.unwrap_or(0));
    score_change(id, score)
        .then(move |_, cx| {
            let words = match score {
                0 => format!("Removed your score for {title}"),
                _ => format!("Gave {title} {}", score_text(score)),
            };
            let key = format!("score:{id}");
            instead(&key, |cx| undo::offer(words, &key, move |cx| score_change(id, before).send(cx), cx), cx);
        })
        .send(cx);
}

pub fn alert_change(id: i64, on: bool) -> Change<Follow> {
    Change::new(move |yoru: &Client| yoru.set_alerts(id, on))
        .show::<ShowPage>(move |ask, page| {
            if ask.0 == id {
                page.notify.on = on;
            }
        })
        .show::<ShowCard>(move |ask, card| {
            if ask.0 == id {
                card.alert_on = Some(on);
            }
        })
        .show::<HomePicks>(move |_, all| {
            all.iter_mut().filter(|card| card.id == id).for_each(|card| card.alert_on = Some(on));
        })
        .show::<DiscoverRow>(move |_, row| {
            row.items.iter_mut().filter(|card| card.id == id).for_each(|card| card.alert_on = Some(on));
        })
        .show::<BrowsePage>(move |_, page| {
            page.items.iter_mut().filter(|card| card.id == id).for_each(|card| card.alert_on = Some(on));
        })
        .makes_old(Stale::after_alert_switch())
}

pub fn switch_alert(show: &Show, on: bool, cx: &mut App) {
    alert(show.id, show.title.clone(), on, true, cx);
}

fn alert(id: i64, title: String, on: bool, undoable: bool, cx: &mut App) {
    let (key, name) = (format!("alert:{id}"), title.clone());
    let failed = key.clone();
    if on {
        keep_listed(id, cx);
    }
    alert_change(id, on)
        .then(move |follow, cx| {
            store::alert_switched(cx);
            remember_alert(id, Some(follow), cx);
            let words = switched_words(&title, on, follow);
            if follow.on != on {
                return instead(&key, |cx| undo::warn(words, None, cx), cx);
            }
            let title = title.clone();
            if undoable {
                let back = move |cx: &mut App| alert(id, title, !on, false, cx);
                instead(&key, |cx| undo::offer(words, &key, back, cx), cx);
            }
        })
        .otherwise(move |fault, cx| {
            let words = not_switched_words(&name, on, &fault.words);
            let title = name.clone();
            let again: Box<dyn FnOnce(&mut App)> = Box::new(move |cx| alert(id, title, on, undoable, cx));
            instead(&failed, |cx| undo::warn(words, Some(again), cx), cx);
        })
        .send(cx);
}

fn seen_until(change: Change<Marked>, show: &Show, target: i64) -> Change<Marked> {
    let (id, before) = (show.id, show.shelved());
    let after = status_after(&before, target);
    let (from, up) = (before.progress, target > before.progress);
    everywhere(change, id, move |mine| {
        (*mine.status, *mine.progress) = (after, target);
    })
    .show::<EpisodeList>(move |ask, list| {
        for episode in list.items.iter_mut().filter(|_| ask.0 == id) {
            if up && episode.number <= target && episode.number > from {
                episode.watched = true;
            } else if !up && episode.number > target {
                episode.watched = false;
            }
        }
    })
    .in_line(LIST)
    .makes_old(Stale::after_list_change())
}

pub fn progress_change(show: &Show, to: i64) -> Change<Marked> {
    let (id, up) = (show.id, to > show.progress);
    let run = move |yoru: &Client| match up {
        true => yoru.mark_watched(id, to, false),
        false => yoru.mark_unwatched(id, to + 1, 0),
    };
    seen_until(Change::new(run), show, to).failing("Couldn't save episodes watched")
}

pub fn mark(show: &Show, episode: i64, cx: &mut App) {
    keep_listed(show.id, cx);
    let show = show.now(cx);
    let (id, title, film) = (show.id, show.title.clone(), show.film());
    let run = move |yoru: &Client| yoru.mark_watched(id, episode, true);
    let again = show.clone();
    let name = title.clone();
    seen_until(Change::new(run), &show, episode.max(show.progress))
        .show::<EpisodeList>(move |ask, list| {
            let same = list.items.iter_mut().filter(|own| ask.0 == id && own.number == episode);
            same.for_each(|own| own.watched = true);
        })
        .then(move |told, cx| {
            let Some(before) = told.undo.clone() else { return };
            let words = marked_words(before.progress, episode, &title, film);
            let what = words.trim_start_matches("Marked ").trim_end_matches(" watched").to_string();
            let back = move |cx: &mut App| {
                Change::new(move |yoru: &Client| yoru.undo_watched(id, episode, &before))
                    .in_line(LIST)
                    .makes_old(Stale::after_list_change())
                    .failing(format!("Couldn't undo {what}"))
                    .send(cx);
            };
            undo::offer(words, &format!("watched:{id}-{episode}"), back, cx);
        })
        .otherwise(move |fault, cx| {
            let what = if film { name.clone() } else { format!("episode {episode} of {name}") };
            let words = format!("Couldn't mark {what} watched: {}", fault.words);
            let again = again.clone();
            undo::warn(words, Some(Box::new(move |cx| mark(&again, episode, cx))), cx);
        })
        .send(cx);
}

pub fn unmark(show: &Show, episode: i64, cx: &mut App) {
    keep_listed(show.id, cx);
    let show = show.now(cx);
    let (id, title, last, film) = (show.id, show.title.clone(), show.progress, show.film());
    let run = move |yoru: &Client| yoru.unmark(id, episode);
    let name = title.clone();
    seen_until(Change::new(run), &show, (episode - 1).min(show.progress))
        .then(move |told, cx| {
            let last = last.max(episode);
            let what = match last > episode {
                _ if film => title.clone(),
                true => format!("episodes {episode} to {last} of {title}"),
                false => format!("episode {episode} of {title}"),
            };
            offer_unmarked(id, episode, &told.kept, format!("Marked {what} not watched"), cx);
        })
        .otherwise(move |fault, cx| {
            let words = format!("Couldn't change {name}: {}", fault.words);
            undo::warn(words, None, cx);
        })
        .send(cx);
}

pub fn offer_unmarked(id: i64, episode: i64, kept: &str, words: String, cx: &mut App) {
    if kept.is_empty() {
        undo::say(words, cx);
        return;
    }
    let kept = kept.to_string();
    let back = move |cx: &mut App| {
        Change::new(move |yoru: &Client| yoru.undo_unmark(id, episode, &kept))
            .in_line(LIST)
            .makes_old(Stale::after_list_change())
            .failing("Couldn't undo it")
            .send(cx);
    };
    undo::offer(words, &format!("watched:{id}-{episode}"), back, cx);
}

fn queued(show: &Show, episode: i64) -> Next {
    let (title, cover) = (show.title.clone(), show.cover.clone());
    Next { anime_id: show.id, episode, title, cover, film: show.film(), ..Next::default() }
}

fn up_next<T: Send + 'static>(run: impl Fn(&Client) -> Reply<T> + Send + Sync + 'static) -> Change<T> {
    Change::new(run).in_line(QUEUE).makes_old(Stale::after_up_next())
}

pub(super) fn add_change(show: &Show, episodes: Vec<i64>) -> Change<i64> {
    let (id, face) = (show.id, show.clone());
    let numbers = episodes.clone();
    let run = move |yoru: &Client| match numbers[..] {
        [only] => yoru.add_up_next(id, only).map(i64::from),
        _ => yoru.add_many_up_next(id, &numbers),
    };
    up_next(run)
        .show::<UpNext>(move |_, items| {
            for episode in &episodes {
                *items = queue_with(items, queued(&face, *episode));
            }
        })
        .failing(format!("Couldn't add {} to Up next", show.title))
}

fn not_waiting(waiting: &[Next], id: i64, episodes: &[i64]) -> Vec<i64> {
    let waits = |episode: &i64| waiting.iter().any(|it| it.anime_id == id && it.episode == *episode);
    episodes.iter().copied().filter(|episode| !waits(episode)).collect()
}

pub fn line_up(show: &Show, episodes: Vec<i64>, cx: &mut App) {
    if episodes.is_empty() {
        return;
    }
    let (title, count, of) = (show.title.clone(), episodes.len(), show.clone());
    let waiting = store::known(&UpNext, cx).map(|items| items.to_vec()).unwrap_or_default();
    let numbers = not_waiting(&waiting, show.id, &episodes);
    add_change(show, episodes)
        .then(move |added, cx| {
            let words = match count {
                _ if *added == 0 => added_words(0),
                1 => lined_up_words(true, &numbers, &title, of.film()),
                _ => format!("{} from {title}", added_words(*added)),
            };
            let (show, numbers) = (of.clone(), numbers.clone());
            if *added != numbers.len() as i64 || numbers.is_empty() {
                undo::say(words, cx);
            } else {
                let back = move |cx: &mut App| drop_change(show.id, numbers).send(cx);
                undo::offer(words, &format!("up-next:{}", of.id), back, cx);
            }
        })
        .send(cx);
}

pub(super) fn drop_change(id: i64, episodes: Vec<i64>) -> Change<()> {
    let gone = episodes.clone();
    up_next(move |yoru: &Client| episodes.iter().try_for_each(|episode| yoru.remove_up_next(id, *episode)))
        .show::<UpNext>(move |_, items| items.retain(|it| it.anime_id != id || !gone.contains(&it.episode)))
        .failing("Couldn't change Up next")
}

pub fn unline(show: &Show, episodes: Option<Vec<i64>>, cx: &mut App) {
    let items = store::known(&UpNext, cx).map(|items| items.to_vec()).unwrap_or_default();
    let one = episodes.as_deref().filter(|some| some.len() == 1).map(|some| some[0]);
    let told = removal(&items, show.id, one, &show.title, show.film());
    let gone = episodes.unwrap_or_else(|| told.episodes.clone());
    if gone.is_empty() {
        return;
    }
    let all = items.iter().filter(|it| it.anime_id == show.id).all(|it| gone.contains(&it.episode));
    let words = if one.is_some() || all { told.words } else { lined_up_words(false, &gone, &show.title, show.film()) };
    let place = told.back_to.or_else(|| {
        let mut order: Vec<i64> = items.iter().map(|it| it.anime_id).collect();
        order.dedup();
        order.iter().position(|id| *id == show.id)
    });
    let (id, back_show, key) = (show.id, show.clone(), format!("up-next:{}", show.id));
    let numbers = gone.clone();
    drop_change(id, gone)
        .then(move |(), cx| {
            let (show, numbers) = (back_show.clone(), numbers.clone());
            let place = place.filter(|_| all);
            let back = move |cx: &mut App| {
                add_change(&show, numbers).send(cx);
                if let Some(place) = place {
                    move_change(id, place).send(cx);
                }
            };
            undo::offer(words.clone(), &key, back, cx);
        })
        .send(cx);
}

fn move_change(id: i64, to: usize) -> Change<()> {
    up_next(move |yoru: &Client| yoru.move_up_next(id, to as i64))
        .show::<UpNext>(move |_, items| *items = queue_moved(items, id, to))
        .failing("Couldn't move it")
}

pub fn move_in_line(show: &Show, to: usize, cx: &mut App) {
    move_change(show.id, to).send(cx);
}

fn hide_change(id: i64, episode: i64, undone: bool) -> Change<bool> {
    let change = Change::new(move |yoru: &Client| yoru.dismiss_continue(id, episode, undone))
        .makes_old(Stale::of(&[Topic::Continue]))
        .failing("Couldn't change Up next");
    if undone {
        return change;
    }
    let gone = without(id);
    change.show::<ContinueWatching>(move |_, page| gone(&mut page.items))
}

pub fn hide_from_up_next(show: &Show, episode: i64, cx: &mut App) {
    let id = show.id;
    let what = if show.film() { show.title.clone() } else { format!("Episode {episode} of {}", show.title) };
    hide_change(id, episode, false)
        .then(move |_, cx| {
            let words = format!("{what} hidden from Up next");
            undo::offer(words, &format!("hidden:{id}"), move |cx| hide_change(id, episode, true).send(cx), cx);
        })
        .send(cx);
}

fn interest_change(id: i64, hidden: bool) -> Change<bool> {
    let change = Change::new(move |yoru: &Client| {
        yoru.set_marks(id, &Marks { hidden: Some(hidden), ..Marks::default() }).map(|told| told.ok)
    })
    .show::<ShowPage>(move |ask, page| {
        if ask.0 == id {
            page.bookmark.hidden = hidden;
        }
    })
    .makes_old(Stale::after_not_interested());
    if !hidden {
        return change;
    }
    change.show::<HomePicks>(move |_, all| all.retain(|card| card.id != id))
}

pub fn not_interested(show: &Show, cx: &mut App) {
    let (id, title) = (show.id, show.title.clone());
    let name = title.clone();
    interest_change(id, true)
        .failing(format!("Couldn't hide {title}"))
        .then(move |_, cx| {
            let back = format!("Couldn't bring back {name}");
            let undo = move |cx: &mut App| interest_change(id, false).failing(back).send(cx);
            undo::offer(not_interested_words(&title), &format!("hidden:{id}"), undo, cx);
        })
        .send(cx);
}

fn queued_one(name: &str, film: bool, episode: i64, paused: bool) -> String {
    let after = if paused { ". Downloads are paused." } else { "" };
    if film { format!("Queued {name}{after}") } else { format!("Queued episode {episode} of {name}{after}") }
}

pub fn download(show: &Show, season: i64, episodes: Vec<i64>, cx: &mut App) {
    let id = show.id;
    let back = move |gone: Vec<i64>, cx: &mut App| {
        Change::new(move |yoru: &Client| yoru.cancel_queued(id, &gone))
            .in_line(LINE)
            .makes_old(Stale::after_download_change())
            .failing("Couldn't take it out of the queue")
            .send(cx);
    };
    download_then(show, season, episodes, |_| {}, back, cx);
}

pub(super) fn download_then(
    show: &Show,
    season: i64,
    episodes: Vec<i64>,
    done: impl Fn(&mut App) + 'static,
    back: impl Fn(Vec<i64>, &mut App) + Clone + 'static,
    cx: &mut App,
) {
    if episodes.is_empty() {
        return;
    }
    let (id, asked, film) = (show.id, episodes.len(), show.film());
    let title = show.title.clone();
    let numbers = episodes.clone();
    let run = move |yoru: &Client| yoru.queue_episodes(id, season, &numbers);
    let name = title.clone();
    Change::new(run)
        .in_line(LINE)
        .makes_old(Stale::after_download_change())
        .failing(format!("Couldn't download {title}"))
        .then(move |told, cx| {
            done(cx);
            let paused = store::known(&DownloadsNow, cx).is_some_and(|now| now.queue.paused);
            let words = match episodes[..] {
                [only] if told.queued > 0 => queued_one(&name, film, only, paused),
                _ => queued_words(told.queued, asked, paused),
            };
            let (gone, back) = (told.added.clone(), back.clone());
            if gone.is_empty() {
                undo::say(words, cx);
                return;
            }
            undo::offer(words, &format!("queued:{id}"), move |cx| back(gone, cx), cx);
        })
        .send(cx);
}

pub fn queued_change(id: i64, key: String, shift: Shift) -> Change<bool> {
    Change::new(move |yoru: &Client| yoru.arrange_queued(id, &key, shift, None))
        .in_line(LINE)
        .makes_old(Stale::of(&[Topic::Downloads]))
        .failing("Couldn't change the queue")
}

pub fn forget_seen(show: &Show, episode: Option<(i64, String)>, cx: &mut App) {
    let id = show.id;
    let (key, what) = match &episode {
        Some((_, key)) if show.film() => (format!("history:{id}-{key}"), show.title.clone()),
        Some((number, key)) => (format!("history:{id}-{key}"), format!("episode {number} of {}", show.title)),
        None => (format!("history:{id}-*"), show.title.clone()),
    };
    let only = episode.map(|(_, key)| key);
    let gone = only.clone();
    let run = move |yoru: &Client| match &only {
        Some(key) => yoru.forget_history(Forget::Episode(id, key)),
        None => yoru.forget_history(Forget::Show(id)),
    };
    let refresh = [Topic::History, Topic::Stats, Topic::Continue, Topic::UpNext, Topic::Episodes, Topic::Show];
    let change = Change::new(run)
        .show::<HistoryPage>(move |_, page: &mut Paged<Watched>| {
            page.items.retain(|it| it.anime_id != id || gone.as_ref().is_some_and(|key| *key != it.ep_key));
        })
        .makes_old(Stale::of(&refresh))
        .failing(format!("Couldn't remove {what} from history"));
    undo::later(change, format!("Removed {what} from history"), &key, cx);
}

pub fn write_pref(prefs: &mut Prefs, id: i64, key: &str, value: &str, general: Option<&str>) {
    if id == 0 {
        if !prefs.overrides.contains_key(key) {
            prefs.effective.insert(key.into(), value.into());
        }
        return;
    }
    if value.is_empty() {
        prefs.overrides.remove(key);
        let back = general.map(str::to_string).or_else(|| prefs.defaults.get(key).cloned()).unwrap_or_default();
        prefs.effective.insert(key.into(), back);
    } else {
        prefs.overrides.insert(key.into(), value.into());
        prefs.effective.insert(key.into(), value.into());
    }
}

pub fn pref_change(id: i64, key: &str, value: &str, cx: &App) -> Change<()> {
    let general = store::known(&PrefsOf(0), cx).and_then(|prefs| prefs.effective.get(key).cloned());
    let (sent_key, sent) = (key.to_string(), value.to_string());
    let (shown_key, shown) = (sent_key.clone(), sent.clone());
    Change::new(move |yoru: &Client| yoru.set_pref(id, &sent_key, &sent))
        .show::<PrefsOf>(move |ask, prefs| {
            if id == 0 || ask.0 == id {
                write_pref(prefs, id, &shown_key, &shown, general.as_deref());
            }
        })
        .in_line(PREFS)
        .makes_old(Stale::after_pref(key, id))
        .failing("Couldn't save that")
}

pub fn switch_downloads(id: i64, on: bool, cx: &mut App) {
    if on {
        keep_listed(id, cx);
    }
    pref_change(id, "autodownload.enabled", if on { "true" } else { "false" }, cx).send(cx);
}

pub fn note_change(id: i64, note: String) -> Change<bool> {
    let shown = note.clone();
    Change::new(move |yoru: &Client| {
        yoru.set_marks(id, &Marks { note: Some(note.clone()), ..Marks::default() }).map(|told| told.ok)
    })
    .show::<ShowPage>(move |ask, page| {
        if ask.0 == id {
            page.bookmark.note.clone_from(&shown);
        }
    })
    .in_line(LIST)
    .makes_old(Stale::show(id, &[Topic::Show]))
    .failing("Couldn't save your note")
}

pub fn not_wanted_change(id: i64) -> Change<Follow> {
    Change::new(move |yoru: &Client| yoru.want_episode(id, 0))
        .show::<ShowPage>(move |ask, page| {
            if ask.0 == id {
                page.notify.wanted = 0;
            }
        })
        .then(move |follow, cx| remember_alert(id, Some(follow), cx))
        .makes_old(Stale::show(id, &[Topic::Show, Topic::Alert]))
        .failing("Couldn't cancel it")
}

pub fn alerts_known(id: i64, cx: &App) -> Option<bool> {
    let shows = store::known(&AlertShows, cx)?;
    Some(shows.shows.iter().any(|show| show.anime_id == id))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_own_choice_goes_back_to_the_general_one() {
        let mut prefs = Prefs::default();
        prefs.defaults.insert("audio".into(), "sub".into());
        write_pref(&mut prefs, 7, "audio", "dub", Some("either"));
        assert_eq!((prefs.effective["audio"].as_str(), prefs.overrides["audio"].as_str()), ("dub", "dub"));
        write_pref(&mut prefs, 7, "audio", "", Some("either"));
        assert_eq!((prefs.effective["audio"].as_str(), prefs.overrides.contains_key("audio")), ("either", false));
        write_pref(&mut prefs, 7, "audio", "", None);
        assert_eq!(prefs.effective["audio"], "sub");
    }

    #[test]
    fn undo_takes_back_only_what_was_added() {
        let next = |anime_id: i64, episode: i64| Next { anime_id, episode, ..Next::default() };
        let waiting = [next(7, 2), next(8, 3)];
        assert_eq!(not_waiting(&waiting, 7, &[1, 2, 3]), [1, 3]);
        assert!(not_waiting(&waiting, 7, &[2]).is_empty());
    }

    #[test]
    fn a_film_is_queued_by_its_name() {
        assert_eq!(queued_one("Your Name", true, 1, false), "Queued Your Name");
        assert_eq!(queued_one("Frieren", false, 3, true), "Queued episode 3 of Frieren. Downloads are paused.");
    }

    #[test]
    fn a_general_choice_leaves_a_shows_own_one() {
        let mut prefs = Prefs::default();
        write_pref(&mut prefs, 7, "audio", "dub", None);
        write_pref(&mut prefs, 0, "audio", "sub", None);
        assert_eq!(prefs.effective["audio"], "dub");
    }

    #[test]
    fn a_change_reaches_every_kind_of_card() {
        let edit = |mine: Mine| *mine.status = Some(ListStatus::Dropped);
        let mut all = [Card { id: 3, ..Card::default() }, Card { id: 4, ..Card::default() }];
        cards(&mut all, 4, &edit);
        assert_eq!((all[0].on_list, all[1].on_list), (false, true));
        assert_eq!(all[1].list_status, Some(ListStatus::Dropped));
        let like = |mine: Mine| mine.favourite.into_iter().for_each(|own| *own = true);
        let mut liked = Card { id: 5, favourite: Some(false), ..Card::default() };
        cards(std::slice::from_mut(&mut liked), 5, &like);
        assert_eq!(Show::from(&liked).favourite, Some(true));
        let mut page = Page { score: 70, ..Page::default() };
        of_page(&mut page).score.into_iter().for_each(|score| *score = 90);
        assert_eq!(page.score, 90);
    }
}
