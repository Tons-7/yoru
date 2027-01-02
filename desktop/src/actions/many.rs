use std::cell::RefCell;
use std::collections::BTreeSet;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::{App, SharedString, Window};

use super::things::{Episodes, Show, Thing, clock};
use super::{Action, Offer, info, pc, send, set_mark, table};
use crate::here::{files_go, the_pc};
use crate::nav;
use crate::parts::layers::{self, At, Question};
use crate::parts::menu::Item;
use crate::rules::downloads::{ASK_OVER, Growth, Picked, Row, episode_rows, episodes_in, pick_bar};
use crate::rules::library::{STATUSES, count_of, status_label};
use crate::rules::show::REWATCH_NOTE;
use crate::server::Fault;
use crate::server::shows::ListStatus;
use crate::state::fetching::DownloadsNow;
use crate::state::places::Watch;
use crate::state::store::{self, Change};
use crate::state::undo;

const SPEAK_AFTER: Duration = Duration::from_secs(1);

fn say(words: impl Into<String>) -> Option<Offer> {
    Some(Offer { words: words.into(), ..Offer::default() })
}

pub fn of_shows(action: Action, shows: &[Show]) -> Option<Offer> {
    let listed = || shows.iter().any(|show| show.status.is_some());
    match action {
        _ if shows.is_empty() => None,
        Action::Status => say("Move to"),
        Action::UpNext if shows.iter().any(|show| table::next_out(show).is_some()) => {
            say(if shows.len() == 1 { "Add next episode to Up next" } else { "Add next episodes to Up next" })
        }
        Action::Favourite if shows.iter().all(|show| show.favourite == Some(true)) => say("Remove from favourites"),
        Action::Favourite => say("Favourite"),
        Action::Remove if listed() => say("Remove from list"),
        _ => None,
    }
}

pub fn of_episodes(action: Action, some: &Episodes) -> Option<Offer> {
    match action {
        _ if some.numbers.is_empty() => None,
        Action::Download => say("Download"),
        Action::Later => say(table::LATER),
        Action::UpNext => say("Add to Up next"),
        Action::Watched => say(some.mark.as_ref()?.label.clone()),
        Action::Play if some.numbers.len() == 1 => say("Play"),
        _ => None,
    }
}

pub fn of_downloads(action: Action, rows: &[Row]) -> Option<Offer> {
    match action {
        _ if rows.is_empty() => None,
        Action::Keep if rows.iter().all(|row| row.kept) => say("Stop keeping"),
        Action::Keep => say("Keep"),
        Action::Pause if rows.iter().any(|row| !row.finished() && !row.paused) => say("Pause"),
        Action::Pause if rows.iter().any(|row| !row.finished()) => say("Resume"),
        Action::Remove => say("Remove"),
        _ => None,
    }
}

pub fn statuses(shows: &[Show]) -> Vec<Item> {
    let shows: Rc<[Show]> = shows.into();
    let one = |status: ListStatus| {
        let own = shows.clone();
        let all = shows.iter().all(|show| show.status == Some(status));
        Item::run(status_label(Some(status)), move |window, cx| pick_status(&own, status, window, cx)).ticked(all)
    };
    STATUSES.into_iter().map(one).collect()
}

type Finish = Box<dyn FnOnce(Vec<(Show, i64)>, Vec<Show>, Option<String>, &mut App)>;

struct Job {
    verb: &'static str,
    of: usize,
    ok: Vec<(Show, i64)>,
    failed: Vec<Show>,
    why: Option<String>,
    since: Instant,
    notice: Option<u64>,
    finish: Option<Finish>,
}

impl Job {
    fn words(&self) -> String {
        format!("{} {} of {}", self.verb, (self.ok.len() + self.failed.len() + 1).min(self.of), self.of)
    }
}

fn step(job: &Rc<RefCell<Job>>, cx: &mut App) {
    let mut now = job.borrow_mut();
    let over = now.ok.len() + now.failed.len() == now.of;
    if over {
        let (ok, failed) = (std::mem::take(&mut now.ok), std::mem::take(&mut now.failed));
        let (why, notice, finish) = (now.why.take(), now.notice.take(), now.finish.take());
        drop(now);
        if let Some(id) = notice {
            undo::dismiss(id, cx);
        }
        if let Some(finish) = finish {
            finish(ok, failed, why, cx);
        }
    } else if now.since.elapsed() >= SPEAK_AFTER {
        now.since = Instant::now();
        let (words, old) = (now.words(), now.notice.take());
        drop(now);
        if let Some(id) = old {
            undo::dismiss(id, cx);
        }
        let id = undo::say(words, cx);
        job.borrow_mut().notice = Some(id);
    }
}

fn each<T: Send + 'static>(
    verb: &'static str,
    shows: Vec<Show>,
    make: impl Fn(&Show) -> Change<T>,
    count: fn(&T, i64, &mut App) -> i64,
    finish: impl FnOnce(Vec<(Show, i64)>, Vec<Show>, Option<String>, &mut App) + 'static,
    cx: &mut App,
) {
    if shows.is_empty() {
        return;
    }
    let job = Rc::new(RefCell::new(Job {
        verb,
        of: shows.len(),
        ok: Vec::new(),
        failed: Vec::new(),
        why: None,
        since: Instant::now(),
        notice: None,
        finish: Some(Box::new(finish)),
    }));
    for show in shows {
        let (yes, no) = (job.clone(), job.clone());
        let (good, bad) = (show.clone(), show.clone());
        make(&show)
            .then(move |got, cx| {
                let count = count(got, good.id, cx);
                yes.borrow_mut().ok.push((good.clone(), count));
                step(&yes, cx);
            })
            .otherwise(move |fault: &Fault, cx| {
                {
                    let mut job = no.borrow_mut();
                    job.failed.push(bad.clone());
                    job.why.get_or_insert_with(|| fault.words.clone());
                }
                step(&no, cx);
            })
            .send(cx);
    }
}

pub fn half_words(ok: usize, done: &str, failed: usize, why: Option<&str>) -> String {
    let why = why.map(|why| format!(" {why}")).unwrap_or_default();
    if ok == 0 {
        return format!("Couldn't change {}.{why}", count_of(failed as i64, "show"));
    }
    format!("{ok} {done}, {failed} couldn't be changed.{why}")
}

fn tell_failed(
    failed: Vec<Show>,
    why: Option<String>,
    again: impl FnOnce(Vec<Show>, &mut App) + 'static,
    cx: &mut App,
) {
    if !failed.is_empty() {
        let words = half_words(0, "", failed.len(), why.as_deref());
        undo::warn(words, Some(Box::new(move |cx| again(failed, cx))), cx);
    }
}

fn pick_status(shows: &[Show], to: ListStatus, window: &mut Window, cx: &mut App) {
    let shows: Vec<Show> = shows.iter().map(|show| show.now(cx)).filter(|show| show.status != Some(to)).collect();
    if to != ListStatus::Repeating || shows.is_empty() {
        return set_status(shows, to, cx);
    }
    let count = count_of(shows.len() as i64, "show");
    let question = Question {
        title: format!("Rewatch {count}?").into(),
        words: format!("{REWATCH_NOTE}.").into(),
        yes: "Rewatch".into(),
        no: "Cancel".into(),
        red: false,
    };
    layers::ask(question, move |_, cx| set_status(shows.clone(), to, cx), window, cx);
}

fn set_status(shows: Vec<Show>, to: ListStatus, cx: &mut App) {
    let finish = move |ok: Vec<(Show, i64)>, failed: Vec<Show>, why: Option<String>, cx: &mut App| {
        tell_failed(failed, why, move |left, cx| set_status(left, to, cx), cx);
        if ok.is_empty() {
            return;
        }
        let words = format!("Moved {} to {}", count_of(ok.len() as i64, "show"), status_label(Some(to)));
        let safe = |show: &Show| show.status != Some(ListStatus::Repeating);
        if to == ListStatus::Repeating || !ok.iter().all(|(show, _)| safe(show)) {
            undo::say(words, cx);
            return;
        }
        let back = move |cx: &mut App| {
            let shows = ok.into_iter().map(|(show, _)| show).collect();
            each("Undoing", shows, send::status_back, send::told_list, quiet, cx);
        };
        undo::offer(words, "many", back, cx);
    };
    shows.iter().for_each(|show| send::keep_listed(show.id, cx));
    each("Moving", shows, move |show| send::status_change(show.id, to), send::told_list, finish, cx);
}

fn quiet(ok: Vec<(Show, i64)>, failed: Vec<Show>, why: Option<String>, cx: &mut App) {
    if !failed.is_empty() {
        undo::warn(half_words(ok.len(), "put back", failed.len(), why.as_deref()), None, cx);
    }
}

fn set_favourite(shows: Vec<Show>, on: bool, cx: &mut App) {
    let shows: Vec<Show> = shows.into_iter().filter(|show| show.favourite != Some(on)).collect();
    let finish = move |ok: Vec<(Show, i64)>, failed: Vec<Show>, why: Option<String>, cx: &mut App| {
        tell_failed(failed, why, move |left, cx| set_favourite(left, on, cx), cx);
        if ok.is_empty() {
            return;
        }
        let count = count_of(ok.len() as i64, "show");
        let words = match on {
            true => format!("Added {count} to favourites"),
            false => format!("Removed {count} from favourites"),
        };
        let back = move |cx: &mut App| {
            let shows = ok.into_iter().map(|(show, _)| show).collect();
            each("Undoing", shows, move |show| send::favourite_change(show.id, !on), |_, _, _| 1, quiet, cx);
        };
        undo::offer(words, "many", back, cx);
    };
    each("Changing", shows, move |show| send::favourite_change(show.id, on), |_, _, _| 1, finish, cx);
}

fn line_up(shows: Vec<Show>, cx: &mut App) {
    let next = |show: &Show| table::next_out(show).unwrap_or(1);
    let shows: Vec<Show> = shows.into_iter().filter(|show| table::next_out(show).is_some()).collect();
    let finish = move |ok: Vec<(Show, i64)>, failed: Vec<Show>, why: Option<String>, cx: &mut App| {
        tell_failed(failed, why, line_up, cx);
        if ok.is_empty() {
            return;
        }
        let new: Vec<Show> = ok.into_iter().filter(|(_, added)| *added > 0).map(|(show, _)| show).collect();
        let words = crate::rules::choosing::lined_up_words(new.len() as i64);
        if new.is_empty() {
            undo::say(words, cx);
            return;
        }
        let back = move |cx: &mut App| {
            each("Undoing", new, move |show| send::drop_change(show.id, vec![next(show)]), |_, _, _| 1, quiet, cx);
        };
        undo::offer(words, "many", back, cx);
    };
    each("Adding", shows, move |show| send::add_change(show, vec![next(show)]), |added, _, _| *added, finish, cx);
}

fn all_rows(cx: &App) -> Vec<Row> {
    let Some(now) = store::known(&DownloadsNow, cx) else { return Vec::new() };
    let rows = episode_rows(&now.downloads.items, &mut Growth::default(), clock().now_millis);
    rows.into_iter().filter(Row::finished).collect()
}

pub fn remove(rows: &[Row], hidden: usize, window: &mut Window, cx: &mut App) {
    let finished = all_rows(cx);
    let keys: BTreeSet<String> = rows.iter().map(|row| row.key.clone()).collect();
    let picked = Picked { not_shown: hidden, ..Picked::new(&finished, &keys, "", &[]) };
    let count = episodes_in(rows);
    if !picked.must_ask() && count <= ASK_OVER {
        return pc::remove(rows, cx);
    }
    let bytes = rows.iter().map(|row| row.bytes_on_disk).sum();
    let (title, yes) = pick_bar(count, hidden, bytes, the_pc(), true);
    let question = Question {
        title: title.into(),
        words: format!("{}.", files_go()).into(),
        yes: yes.into(),
        no: "Cancel".into(),
        red: true,
    };
    let rows = rows.to_vec();
    layers::ask(question, move |_, cx| pc::remove(&rows, cx), window, cx);
}

pub fn run(action: Action, thing: &Thing, at: Option<At>, window: &mut Window, cx: &mut App) {
    match thing {
        Thing::Shows(shows) => match action {
            Action::Status => {
                let at = at.unwrap_or_else(|| info::place_of(thing, window, cx));
                layers::menu(SharedString::from("Move to"), statuses(shows), at, window, cx);
            }
            Action::UpNext => line_up(shows.clone(), cx),
            Action::Favourite => {
                let on = !shows.iter().all(|show| show.favourite == Some(true));
                set_favourite(shows.clone(), on, cx);
            }
            Action::Remove => send::remove_shows(shows, cx),
            _ => {}
        },
        Thing::Episodes(some) => match action {
            Action::Download => super::get(&some.show, some.season, some.numbers.clone(), window, cx),
            Action::UpNext => send::line_up(&some.show, some.numbers.clone(), cx),
            Action::Watched => {
                if let Some(mark) = &some.mark {
                    set_mark(&some.show, mark, window, cx);
                }
            }
            Action::Play => {
                if let Some(first) = some.numbers.first() {
                    nav::play(Watch::new(some.show.id, *first), window, cx);
                }
            }
            _ => {}
        },
        Thing::Downloads(rows) => match action {
            Action::Keep => pc::keep(rows, !rows.iter().all(|row| row.kept), cx),
            Action::Pause => {
                let stop = rows.iter().any(|row| !row.finished() && !row.paused);
                pc::pause(pc::to_hold(rows, stop), stop, cx);
            }
            Action::Remove => remove(rows, 0, window, cx),
            _ => {}
        },
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn many_shows_say_what_did_not_work() {
        assert_eq!(half_words(10, "moved", 2, None), "10 moved, 2 couldn't be changed.");
        assert_eq!(half_words(0, "moved", 1, Some("Yoru is away.")), "Couldn't change 1 show. Yoru is away.");
    }

    #[test]
    fn a_selection_offers_only_what_fits() {
        assert_eq!(of_shows(Action::Remove, &[]), None);
        let plain = Show { id: 1, favourite: Some(true), ..Show::default() };
        assert_eq!(of_shows(Action::Remove, std::slice::from_ref(&plain)), None);
        assert_eq!(of_shows(Action::Favourite, std::slice::from_ref(&plain)).unwrap().words, "Remove from favourites");
        let both = [plain, Show { id: 2, status: Some(ListStatus::Current), ..Show::default() }];
        assert_eq!(of_shows(Action::Favourite, &both).unwrap().words, "Favourite");
        assert!(of_shows(Action::Remove, &both).is_some());
    }

    #[test]
    fn loaded_episodes_pause_before_they_go_on() {
        let mut row = Row::default();
        row.download.percent = 20.;
        assert_eq!(of_downloads(Action::Pause, std::slice::from_ref(&row)).unwrap().words, "Pause");
        row.download.paused = true;
        assert_eq!(of_downloads(Action::Pause, std::slice::from_ref(&row)).unwrap().words, "Resume");
        row.download.percent = 100.;
        assert_eq!(of_downloads(Action::Pause, &[row]), None);
    }
}
