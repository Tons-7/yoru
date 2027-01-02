use std::rc::Rc;

use gpui::App;

use crate::actions::offer_unmarked;
use crate::rules::choosing::{lined_up_words, queued_words};
use crate::server::library::Next;
use crate::server::live::Stale;
use crate::state::fetching::{DownloadsNow, EpisodeList, PrefsOf, ShowPage, UpNext};
use crate::state::store::{self, Change};
use crate::state::undo;

pub type Failed = Rc<dyn Fn(String, &mut App)>;
pub type Done = Rc<dyn Fn(&mut App)>;

pub fn mark(show: i64, episode: i64, watched: bool, failed: Failed, cx: &mut App) {
    let shown = move |change: Change<crate::server::episodes::Marked>| {
        change
            .show::<EpisodeList>(move |ask, list| {
                let changes = |number: i64| if watched { number <= episode } else { number >= episode };
                for own in list.items.iter_mut().filter(|own| ask.0 == show && changes(own.number)) {
                    own.watched = watched;
                    own.resumable &= !watched;
                }
            })
            .show::<ShowPage>(move |ask, page| {
                if ask.0 == show {
                    page.progress = if watched { page.progress.max(episode) } else { page.progress.min(episode - 1) };
                }
            })
            .in_line("list")
            .makes_old(Stale::after_list_change())
    };
    let run = Change::new(move |yoru| match watched {
        true => yoru.mark_watched(show, episode, true),
        false => yoru.unmark(show, episode),
    });
    let later = store::known(&EpisodeList(show), cx)
        .is_some_and(|list| list.items.iter().any(|own| own.watched && own.number > episode));
    shown(run)
        .then(move |told, cx| {
            if !watched {
                let words = match later {
                    true => format!("Marked episode {episode} and later not watched"),
                    false => format!("Marked episode {episode} not watched"),
                };
                return offer_unmarked(show, episode, &told.kept, words, cx);
            }
            let Some(before) = told.undo.clone() else { return };
            let words = match before.progress + 1 {
                first if first < episode => format!("Marked episodes {first} to {episode} watched"),
                _ => format!("Marked episode {episode} watched"),
            };
            let back = move |cx: &mut App| {
                Change::new(move |yoru| yoru.undo_watched(show, episode, &before))
                    .in_line("list")
                    .makes_old(Stale::after_list_change())
                    .failing("Couldn't undo it")
                    .send(cx);
            };
            undo::offer(words, &format!("watched:{show}-{episode}"), back, cx);
        })
        .otherwise(move |fault, cx| failed(fault.words.clone(), cx))
        .send(cx);
}

pub fn download(show: i64, episodes: Vec<i64>, done: Done, failed: Failed, cx: &mut App) {
    let asked = episodes.len();
    let run = move |yoru: &crate::server::Client| match episodes[..] {
        [only] => yoru.download(show, only, 0).map(|()| 1),
        _ => yoru.download_episodes(show, 0, &episodes),
    };
    Change::new(run)
        .in_line("downloads")
        .makes_old(Stale::after_download_change())
        .then(move |queued, cx| {
            let paused = store::known(&DownloadsNow, cx).is_some_and(|now| now.queue.paused);
            if asked > 1 || paused {
                undo::say(queued_words(*queued, asked, paused), cx);
            }
            done(cx);
        })
        .otherwise(move |fault, cx| failed(fault.words.clone(), cx))
        .send(cx);
}

fn queue_entry(show: i64, episode: i64, cx: &App) -> Next {
    let page = store::known(&ShowPage(show), cx);
    let (title, cover) = page.map(|page| (page.title.clone(), page.cover.clone())).unwrap_or_default();
    Next { anime_id: show, episode, title, cover, ..Next::default() }
}

pub fn line_up(show: i64, episodes: Vec<i64>, done: Done, failed: Failed, cx: &mut App) {
    let entries: Vec<Next> = episodes.iter().map(|episode| queue_entry(show, *episode, cx)).collect();
    let alone = episodes.len() == 1;
    let run = move |yoru: &crate::server::Client| match episodes[..] {
        [only] => yoru.add_up_next(show, only).map(i64::from),
        _ => yoru.add_many_up_next(show, &episodes),
    };
    Change::new(run)
        .show::<UpNext>(move |_, items| {
            for entry in &entries {
                if !items.iter().any(|own| own.anime_id == show && own.episode == entry.episode) {
                    items.push(entry.clone());
                }
            }
        })
        .in_line("up next")
        .makes_old(Stale::after_up_next())
        .then(move |added, cx| {
            if !alone || *added == 0 {
                undo::say(lined_up_words(*added), cx);
            }
            done(cx);
        })
        .otherwise(move |fault, cx| failed(fault.words.clone(), cx))
        .send(cx);
}

pub fn take_out(show: i64, episode: i64, cx: &mut App) {
    Change::new(move |yoru| yoru.remove_up_next(show, episode))
        .show::<UpNext>(move |_, items| items.retain(|own| own.anime_id != show || own.episode != episode))
        .in_line("up next")
        .makes_old(Stale::after_up_next())
        .failing("Couldn't change Up next")
        .send(cx);
}

pub fn show_titles(show: i64, value: &'static str, cx: &mut App) {
    const KEY: &str = "display.spoilers";
    Change::new(move |yoru| yoru.set_pref(show, KEY, value))
        .show::<PrefsOf>(move |ask, prefs| {
            if ask.0 != show {
                return;
            }
            if value.is_empty() {
                prefs.overrides.remove(KEY);
            } else {
                prefs.overrides.insert(KEY.into(), value.into());
                prefs.effective.insert(KEY.into(), value.into());
            }
        })
        .in_line("prefs")
        .makes_old(Stale::after_pref(KEY, show))
        .failing("Couldn't save it")
        .send(cx);
}
