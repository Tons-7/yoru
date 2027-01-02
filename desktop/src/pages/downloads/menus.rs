use gpui::{App, Bounds, ClipboardItem, Context, Pixels, Point, SharedString, Window};

use super::board::Body;
use super::face::Press;
use super::keys::with_plan;
use super::row::show_of;
use super::{Downloads, SORT, acts, clock, unit};
use crate::actions::{self, Action, Thing};
use crate::here::{files_go, the_pc};
use crate::nav;
use crate::pages::settings::own;
use crate::parts::Space;
use crate::parts::layers::{self, At, Question};
use crate::parts::menu::Item;
use crate::rules::downloads::{PACES, Row, Sections, Sort, all_stopped, episodes_in, pick_bar, report, size_in};
use crate::server::downloads::{Later, Queue};
use crate::server::settings::Prefs;
use crate::state::places::{Place, Settings, Tab};
use crate::state::undo;

pub const PARALLEL: &str = "downloads.parallel";
const NETWORK: &str = "downloads.adapter";

pub fn network(window: &mut Window, cx: &mut App) {
    let settings = Settings { tab: Some(Tab::Downloads), row: NETWORK.into(), ..Settings::default() };
    nav::open(Place::Settings(settings), window, cx);
}

pub fn copy(sections: &Sections, queue: &Queue, prefs: Option<&Prefs>, cx: &mut App) {
    let words = report(sections, unit(prefs), all_stopped(queue), clock());
    cx.write_to_clipboard(ClipboardItem::new_string(words));
    undo::copied("Copied the details", cx);
}

pub fn paces(now: i64) -> Vec<(i64, SharedString)> {
    let mut all: Vec<(i64, SharedString)> = PACES.iter().map(|(count, words)| (*count, (*words).into())).collect();
    if all.iter().all(|(count, _)| *count != now) {
        all.push((now, now.to_string().into()));
        all.sort_by_key(|(count, _)| *count);
    }
    all
}

fn ask_to_remove(rows: Vec<Row>, hidden: usize, window: &mut Window, cx: &mut App) {
    let (title, yes) = pick_bar(episodes_in(&rows), hidden, size_in(&rows), the_pc(), true);
    let question = Question {
        title: title.into(),
        words: format!("{}.", files_go()).into(),
        yes: yes.into(),
        no: "Cancel".into(),
        red: true,
    };
    layers::ask(question, move |_, cx| actions::remove_downloads(&rows, cx), window, cx);
}

fn plan_items(later: &Later, at: At, cx: &mut Context<Downloads>) -> Vec<Item> {
    let page = cx.weak_entity();
    let show = later.anime_id;
    let act = |words: &'static str, press: Press| {
        let (later, page) = (later.clone(), page.clone());
        Item::run(words, move |window, cx| {
            with_plan(press, &later, at, window, cx);
            page.update(cx, |page, cx| page.rebuild(cx)).ok();
        })
    };
    vec![
        act("Start now", Press::StartPlan).icon("download"),
        act("Change day and time", Press::ChangePlan).icon("calendar-clock").keys("Enter"),
        Item::run("Go to show", move |window, cx| {
            nav::open(Place::Show(show), window, cx);
        })
        .icon("arrow-right"),
        Item::line(),
        act("Don't download", Press::DropPlan).icon("x").keys("Delete"),
    ]
}

fn page_items(
    copied: impl Fn(&mut Window, &mut App) + 'static,
    find: impl Fn(&mut Window, &mut App) + 'static,
) -> Vec<Item> {
    vec![
        Item::run("Copy details", copied).icon("copy"),
        Item::run("Search downloads", find).icon("search").keys("Ctrl+F"),
        Item::line(),
        Item::run("Network setting", network).icon("settings"),
    ]
}

impl Downloads {
    pub(super) fn row_menu(
        &mut self,
        key: &str,
        point: Option<Point<Pixels>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(line) = self.line_at(key) else { return };
        if point.is_some() {
            (self.at, self.stop) = (Some(key.to_string()), None);
            self.focus.focus(window, cx);
        }
        let at = match point {
            Some(point) => At::Point(point),
            None => {
                let own = self.places.borrow().get(key).copied();
                At::UnderRight(own.unwrap_or_else(Bounds::default))
            }
        };
        let rows = self.picked_rows();
        if self.picked.on && !rows.is_empty() {
            let hidden = self.picked.hidden(&self.pickable());
            let asked = rows.clone();
            let own = move |action: Action| {
                let rows = asked.clone();
                (action == Action::Remove && hidden > 0).then(|| {
                    Item::run("Remove", move |window, cx| ask_to_remove(rows.clone(), hidden, window, cx))
                        .icon("trash")
                        .keys("Delete")
                        .red()
                })
            };
            actions::menu_with(&Thing::Downloads(rows), at, true, own, window, cx);
            return;
        }
        if let Body::Later(later) = &line.body {
            layers::menu(later.title.clone(), plan_items(later, at, cx), at, window, cx);
            return cx.notify();
        }
        let Some(thing) = self.thing_at(key, cx) else { return };
        if let Body::Pack(pack) = &line.body {
            let mut items = Vec::new();
            let show = show_of(&line);
            if show != 0 {
                items.push(
                    Item::run("Go to show", move |window, cx| {
                        nav::open(Place::Show(show), window, cx);
                    })
                    .icon("arrow-right"),
                );
                items.push(Item::line());
            }
            items.extend(actions::menu_for(&thing, window, cx));
            layers::menu(pack.title.clone(), items, at, window, cx);
        } else {
            actions::open_menu(&thing, at, window, cx);
        }
        cx.notify();
    }

    pub(super) fn set_sort(&mut self, sort: Sort, cx: &mut Context<Self>) {
        self.sort = sort;
        self.spot.keep("sort", sort.word(), cx);
        if let Err(words) = own::set(SORT, sort.word(), cx) {
            undo::warn(words, None, cx);
        }
        self.rebuild(cx);
    }

    pub(super) fn page_menu(&mut self, at: At, window: &mut Window, cx: &mut Context<Self>) {
        let page = cx.weak_entity();
        let sections = self.sections.clone();
        let (queue, prefs) = (self.told.queue().cloned().unwrap_or_default(), self.told.prefs.clone());
        let mut items = page_items(
            move |_, cx| copy(&sections, &queue, prefs.as_deref(), cx),
            move |window, cx| {
                page.update(cx, |page, cx| page.find_words(window, cx)).ok();
            },
        );
        if Space::of(window).narrow() && self.told.prefs.is_some() {
            let now = self.told.at_once();
            let one = |(count, words): (i64, SharedString)| {
                Item::run(words, move |_, cx| acts::set_pref(PARALLEL, count.to_string(), cx)).ticked(count == now)
            };
            let all = paces(now).into_iter().map(one).collect();
            items.insert(0, Item::more("Downloads at once", all).icon("download"));
        }
        layers::menu("Downloads", items, at, window, cx);
    }

    pub(super) fn sort_menu(&self, at: At, window: &mut Window, cx: &mut Context<Self>) {
        let page = cx.weak_entity();
        let one = |sort: Sort| {
            let page = page.clone();
            Item::run(sort.label(), move |_, cx| {
                page.update(cx, |page, cx| page.set_sort(sort, cx)).ok();
            })
            .ticked(sort == self.sort)
        };
        layers::menu("Sort by", Sort::ALL.into_iter().map(one).collect(), at, window, cx);
    }

    pub(super) fn picked_rows(&self) -> Vec<Row> {
        self.sections.finished.iter().filter(|row| self.picked.has(&row.key)).cloned().collect()
    }

    pub(super) fn do_with_picked(
        &mut self,
        action: Action,
        rows: Vec<Row>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if rows.is_empty() {
            return;
        }
        let hidden = self.picked.hidden(&self.pickable());
        if action == Action::Remove && hidden > 0 {
            return ask_to_remove(rows, hidden, window, cx);
        }
        actions::run(action, &Thing::Downloads(rows), window, cx);
        self.rebuild(cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pace_set_elsewhere_is_offered_too() {
        assert_eq!(paces(1).len(), PACES.len());
        let odd = paces(7);
        assert_eq!(odd.len(), PACES.len() + 1);
        assert!(odd.iter().any(|(count, words)| *count == 7 && words == "7"));
    }

    #[test]
    fn the_menu_does_not_repeat_what_the_page_shows() {
        let items = page_items(|_, _| {}, |_, _| {});
        let words: Vec<String> = items.iter().map(|item| item.words().to_string()).collect();
        assert_eq!(words, ["Copy details", "Search downloads", "", "Network setting"]);
    }
}
