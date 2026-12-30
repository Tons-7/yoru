use std::rc::Rc;

use gpui::{App, Global, SharedString};

use super::row::Shown;
use crate::rules::alerts::{not_switched_words, switched_words};
use crate::server::live::{Stale, Topic};
use crate::server::schedule::{Notes, Which};
use crate::state::fetching::{NewestNotes, OlderNotes, ShowPage};
use crate::state::store::{self, Change};
use crate::state::undo;

type Test = Rc<dyn Fn(&mut App) -> Result<(), SharedString>>;
pub type Told = Rc<dyn Fn(bool, bool, &mut App)>;

struct Testing(Test);

impl Global for Testing {}

pub fn test_with(run: impl Fn(&mut App) -> Result<(), SharedString> + 'static, cx: &mut App) {
    cx.set_global(Testing(Rc::new(run)));
}

pub fn can_test(cx: &App) -> bool {
    cx.has_global::<Testing>()
}

pub fn test(cx: &mut App) -> Result<(), SharedString> {
    let run = cx.try_global::<Testing>().map(|testing| testing.0.clone());
    run.map_or_else(|| Err("Alerts can't show from this app yet".into()), |run| run(cx))
}

fn meant(which: &Which, id: i64) -> bool {
    match which {
        Which::All => true,
        Which::Through(last) => id <= *last,
        Which::These(ids) => ids.contains(&id),
    }
}

fn mark_read(which: &Which, notes: &mut Notes) {
    let mut done = 0;
    for note in notes.items.iter_mut().filter(|note| !note.read && meant(which, note.id)) {
        note.read = true;
        done += 1;
    }
    notes.unread = left(which, notes, done);
}

fn take_out(which: &Which, notes: &mut Notes) {
    let done = notes.items.iter().filter(|note| !note.read && meant(which, note.id)).count() as i64;
    notes.items.retain(|note| !meant(which, note.id));
    notes.unread = left(which, notes, done);
}

fn left(which: &Which, notes: &Notes, done: i64) -> i64 {
    match which {
        Which::These(_) => (notes.unread - done).max(0),
        _ => notes.items.iter().filter(|note| !note.read).count() as i64,
    }
}

fn everywhere<T: Send + 'static>(change: Change<T>, which: Which, apply: fn(&Which, &mut Notes)) -> Change<T> {
    let same = which.clone();
    change
        .show::<NewestNotes>(move |_, notes| apply(&which, notes))
        .show::<OlderNotes>(move |_, notes| apply(&same, notes))
        .makes_old(Stale::after_notes())
}

pub fn read(which: Which, cx: &mut App) {
    if matches!(&which, Which::These(ids) if ids.is_empty()) {
        return;
    }
    let sent = which.clone();
    everywhere(Change::new(move |yoru| yoru.read_notes(&sent)), which, mark_read)
        .failing("Couldn't mark that read")
        .send(cx);
}

pub fn remove(row: &Shown, cx: &mut App) {
    let (which, sent) = (Which::These(row.ids.clone()), row.ids.clone());
    let run = move |yoru: &crate::server::Client| yoru.remove_notes(&Which::These(sent.clone()));
    let change = everywhere(Change::new(run), which, take_out).failing(row.not_removed.clone());
    undo::later(change, row.removed.clone(), &format!("note:{}", row.id), cx);
}

pub fn clear(last: i64, cx: &mut App) {
    let which = Which::Through(last);
    let sent = which.clone();
    let change = everywhere(Change::new(move |yoru| yoru.remove_notes(&sent)), which, take_out)
        .failing("Couldn't clear the notifications");
    undo::later(change, "Notifications cleared", "notes", cx);
}

pub fn alert(id: i64, title: String, on: bool, undoable: bool, told: Told, cx: &mut App) {
    let (good, bad) = (told.clone(), told.clone());
    let (key, name) = (format!("alert:{id}"), title.clone());
    told(on, true, cx);
    Change::new(move |yoru| yoru.set_alerts(id, on))
        .show::<ShowPage>(move |ask, page| {
            if ask.0 == id {
                page.notify.on = on;
            }
        })
        .makes_old(Stale::after_alert_switch().and(Stale::show(id, &[Topic::Show])))
        .then(move |follow, cx| {
            store::alert_switched(cx);
            good(follow.on, false, cx);
            let words = switched_words(&title, on, follow);
            if follow.on != on {
                undo::say(words, cx);
            } else if undoable {
                let (title, told) = (title.clone(), good.clone());
                undo::offer(words, &key, move |cx| alert(id, title, !on, false, told, cx), cx);
            }
        })
        .otherwise(move |fault, cx| {
            bad(!on, false, cx);
            let words = not_switched_words(&name, on, &fault.words);
            let (title, told) = (name.clone(), bad.clone());
            undo::warn(words, Some(Box::new(move |cx| alert(id, title, on, undoable, told, cx))), cx);
        })
        .send(cx);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::server::schedule::Note;

    fn notes(items: &[(i64, bool)], unread: i64) -> Notes {
        let items = items.iter().map(|&(id, read)| Note { id, read, ..Note::default() }).collect();
        Notes { items, unread, ..Notes::default() }
    }

    #[test]
    fn reading_some_keeps_the_older_count() {
        let mut all = notes(&[(9, false), (8, false), (7, true)], 40);
        mark_read(&Which::These(vec![9, 7]), &mut all);
        assert_eq!((all.unread, all.items[0].read, all.items[1].read), (39, true, false));
    }

    #[test]
    fn reading_all_leaves_what_came_since() {
        let mut all = notes(&[(9, false), (8, false), (7, true)], 40);
        mark_read(&Which::Through(8), &mut all);
        assert_eq!(all.unread, 1);
    }

    #[test]
    fn removed_rows_go_and_the_count_follows() {
        let mut all = notes(&[(9, false), (8, false), (7, true)], 2);
        take_out(&Which::These(vec![8]), &mut all);
        assert_eq!((all.items.len(), all.unread), (2, 1));
        take_out(&Which::Through(9), &mut all);
        assert_eq!((all.items.len(), all.unread), (0, 0));
    }
}
