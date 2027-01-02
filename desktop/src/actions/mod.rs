#![allow(dead_code)]

mod info;
mod later;
mod list_panel;
mod many;
mod on_device;
pub mod pc;
mod picked;
mod releases;
mod searched;
mod send;
mod table;
mod things;
mod this_show;

use gpui::{App, ClipboardItem, Keystroke, SharedString, Window};

#[cfg(target_os = "android")]
pub use info::closed_info;
pub use info::{about, info_card, watch_pointer};
pub use later::{Plan, Set, drop_plan, plan_panel, start_plan};
pub use list_panel::{Focus, list_panel};
pub use on_device::open_list as open_device_list;
pub use pc::remove as remove_downloads;
pub use picked::{Picked, bar};
pub use releases::{Choose, choose_release};
pub use send::{keep_listed, offer_unmarked, pref_change, remember_alert, switch_downloads};
pub use table::{Action, Offer, heard, line_of, offer, opens_menu, order};
pub use things::{Download, Episode, Episodes, In, Loaded, Show, Thing, clock};
pub use this_show::{this_show, when_filler_changes};

use crate::nav;
use crate::parts::layers::{self, At, Question};
use crate::parts::menu::Item;
use crate::rules::downloads::{Act as Pc, Choice as PcChoice};
use crate::rules::episodes::{Act as Listed, Mark};
use crate::rules::home::Act as Out;
use crate::rules::library::{STATUSES, grouped, status_label};
use crate::rules::show::{REWATCH_NOTE, asks_to_rewatch};
use crate::server::downloads::Shift;
use crate::server::shows::ListStatus;
use crate::state::fetching::EpisodeList;
use crate::state::places::{Place, Watch};
use crate::state::store;
use crate::state::tabs::How;
use crate::state::undo;

const MANY: usize = 24;

pub fn menu_for(thing: &Thing, window: &mut Window, cx: &mut App) -> Vec<Item> {
    info::close_info(window, cx);
    items(thing, None, cx)
}

pub fn open_menu(thing: &Thing, at: At, window: &mut Window, cx: &mut App) {
    info::close_info(window, cx);
    layers::menu(thing.title(), items(thing, Some(at), cx), at, window, cx);
}

pub fn menu_with(
    thing: &Thing,
    at: At,
    keys: bool,
    own: impl Fn(Action) -> Option<Item>,
    window: &mut Window,
    cx: &mut App,
) {
    info::close_info(window, cx);
    let mut items = Vec::new();
    for group in order(thing) {
        for &action in *group {
            let shared = || {
                let item = item(action, thing, offer(action, thing, cx)?, Some(at), cx);
                Some(if keys { item } else { item.keys("") })
            };
            items.extend(own(action).or_else(shared));
        }
        items.push(Item::line());
    }
    items.extend(on_device::items(thing, cx));
    layers::menu(thing.title(), items, at, window, cx);
}

fn items(thing: &Thing, at: Option<At>, cx: &App) -> Vec<Item> {
    let mut items = Vec::new();
    for group in order(thing) {
        for &action in *group {
            if let Some(offer) = offer(action, thing, cx) {
                items.push(item(action, thing, offer, at, cx));
            }
        }
        items.push(Item::line());
    }
    if let Thing::Download(it) = thing {
        items.extend(saving(it));
    }
    items.extend(on_device::items(thing, cx));
    items
}

fn saving(it: &Download) -> Vec<Item> {
    let Some(other) = &it.other else { return Vec::new() };
    let choices = it.card.menu.iter().filter(|choice| matches!(choice.act, Pc::SaveHere | Pc::OpenSaved));
    let item = |choice: &PcChoice| {
        let (act, other) = (choice.act, other.clone());
        let off = choice.disabled.then(|| SharedString::from(choice.hint.clone()));
        let run = move |window: &mut Window, cx: &mut App| other(act, window, cx);
        Item::run(choice.label.clone(), run).icon("save").note(choice.note.clone()).off(off)
    };
    choices.map(item).collect()
}

fn item(action: Action, thing: &Thing, offer: Offer, at: Option<At>, cx: &App) -> Item {
    let plain = || {
        let thing = thing.clone();
        Item::run(offer.words.clone(), move |window, cx| run_at(action, &thing, at, window, cx))
    };
    let item = match (action, thing) {
        (Action::Status, Thing::Show(show)) => Item::more(offer.words.clone(), statuses(show, at, cx)),
        (Action::Status, Thing::Shows(shows)) => Item::more(offer.words.clone(), many::statuses(shows)),
        (Action::Download, Thing::Show(show)) if !show.film() => match downloads(show, cx) {
            some if some.len() > 1 => Item::more(offer.words.clone(), some),
            _ => plain(),
        },
        _ => plain(),
    };
    let item = item.icon(table::sign(action, &offer)).note(offer.note.clone()).off(offer.off.map(SharedString::from));
    let item = item.keys(table::key_words(action, thing));
    let item = match offer.ticked {
        Some(ticked) => item.ticked(ticked),
        None => item,
    };
    if table::red(action) { item.red() } else { item }
}

fn statuses(show: &Show, at: Option<At>, cx: &App) -> Vec<Item> {
    let show = show.now(cx);
    let one = |status: ListStatus| {
        let own = show.clone();
        Item::run(status_label(Some(status)), move |window, cx| pick_status(&own, status, window, cx))
            .ticked(show.status == Some(status))
    };
    let mut items: Vec<Item> = STATUSES.into_iter().map(one).collect();
    items.push(Item::line());
    items.push(Item::run("Episodes watched", move |window, cx| {
        let at = at.unwrap_or_else(|| info::place_of(&Thing::Show(show.clone()), window, cx));
        list_panel(&show, at, Focus::Episodes, window, cx);
    }));
    items
}

pub fn pick_status(show: &Show, to: ListStatus, window: &mut Window, cx: &mut App) {
    if !asks_to_rewatch(show.now(cx).status, to) {
        return send::set_status(show, to, cx);
    }
    let own = show.clone();
    let question = Question {
        title: format!("Rewatch {}?", show.title).into(),
        words: format!("{REWATCH_NOTE}.").into(),
        yes: "Rewatch".into(),
        no: "Cancel".into(),
        red: false,
    };
    layers::ask(question, move |_, cx| send::set_status(&own, to, cx), window, cx);
}

pub fn waiting_episodes(show: &Show, cx: &App) -> (Vec<i64>, Vec<i64>) {
    let show = show.now(cx);
    let aired = show.aired(&clock()).unwrap_or(0);
    let out: Vec<i64> = match store::known(&EpisodeList(show.id), cx) {
        Some(list) if !list.items.is_empty() => {
            let there = list.items.iter().filter(|own| aired == 0 || own.number <= aired);
            there.filter(|own| !own.on_disk && !own.local).map(|own| own.number).collect()
        }
        _ => (1..=aired).collect(),
    };
    let left = out.iter().copied().filter(|number| *number > show.progress).collect();
    (left, out)
}

fn runs(left: &[i64], out: &[i64]) -> Vec<(String, Vec<i64>)> {
    let mut runs: Vec<(String, Vec<i64>)> = Vec::new();
    let mut add = |words: String, numbers: &[i64]| {
        if !numbers.is_empty() && runs.iter().all(|(_, own)| own != numbers) {
            runs.push((words, numbers.to_vec()));
        }
    };
    add("Next episode".into(), &left[..left.len().min(1)]);
    for size in [3, 12] {
        if left.len() >= size {
            add(format!("Next {size}"), &left[..size]);
        }
    }
    add(format!("All unwatched ({})", grouped(left.len() as i64)), left);
    add(format!("Everything out ({})", grouped(out.len() as i64)), out);
    runs
}

fn downloads(show: &Show, cx: &App) -> Vec<Item> {
    let (left, out) = waiting_episodes(show, cx);
    let item = |(words, numbers): (String, Vec<i64>)| {
        let show = show.clone();
        Item::run(words, move |window, cx| get(&show, 0, numbers.clone(), window, cx))
    };
    let all = runs(&left, &out);
    if all.is_empty() {
        return Vec::new();
    }
    let set = |(words, numbers): &(String, Vec<i64>)| Set {
        words: words.clone().into(),
        numbers: numbers.clone(),
        ..Set::default()
    };
    let plan = Plan { sets: all.iter().map(set).collect(), ..Plan::of(show, 0, Vec::new()) };
    let own = show.clone();
    let later = Item::run("Later…", move |window, cx| {
        let at = info::place_of(&Thing::Show(own.clone()), window, cx);
        plan_panel(plan.clone(), at, None, window, cx);
    });
    all.into_iter().map(item).chain([Item::line(), later.icon("calendar-clock")]).collect()
}

pub fn get(show: &Show, season: i64, numbers: Vec<i64>, window: &mut Window, cx: &mut App) {
    if numbers.len() <= MANY {
        return send::download(show, season, numbers, cx);
    }
    let count = grouped(numbers.len() as i64);
    let own = show.clone();
    let question = Question {
        title: format!("Download {count} episodes?").into(),
        words: show.title.clone().into(),
        yes: format!("Download {count}").into(),
        no: "Cancel".into(),
        red: false,
    };
    layers::ask(question, move |_, cx| send::download(&own, season, numbers.clone(), cx), window, cx);
}

pub fn key(thing: &Thing, press: &Keystroke, window: &mut Window, cx: &mut App) -> bool {
    if opens_menu(press) {
        let at = info::place_of(thing, window, cx);
        open_menu(thing, at, window, cx);
        return true;
    }
    let Some(action) = heard(thing, press) else { return false };
    let works = offer(action, thing, cx).is_some_and(|offer| offer.works());
    if works {
        run(action, thing, window, cx);
    }
    works
}

pub fn run(action: Action, thing: &Thing, window: &mut Window, cx: &mut App) {
    run_at(action, thing, None, window, cx);
}

pub fn run_at(action: Action, thing: &Thing, at: Option<At>, window: &mut Window, cx: &mut App) {
    if !offer(action, thing, cx).is_some_and(|offer| offer.works()) {
        return;
    }
    match (action, thing) {
        (Action::Info, _) => return info::info_card(thing, at, window, cx),
        (Action::Status | Action::Score, Thing::Show(show)) => {
            let at = at.unwrap_or_else(|| info::place_of(thing, window, cx));
            let focus = if action == Action::Score { Focus::Score } else { Focus::Status };
            info::close_info(window, cx);
            list_panel(show, at, focus, window, cx);
            return;
        }
        (Action::Later, _) => {
            let at = at.unwrap_or_else(|| info::place_of(thing, window, cx));
            info::close_info(window, cx);
            if let Some(plan) = planned(thing, cx) {
                plan_panel(plan, at, None, window, cx);
            }
            return;
        }
        _ => info::close_info(window, cx),
    }
    match thing {
        Thing::Show(show) => run_show(action, &show.now(cx), window, cx),
        Thing::Episode(it) => run_episode(action, it, window, cx),
        Thing::Download(it) => run_download(action, it, window, cx),
        _ => many::run(action, thing, at, window, cx),
    }
}

fn planned(thing: &Thing, cx: &App) -> Option<Plan> {
    match thing {
        Thing::Show(show) => {
            let show = show.now(cx);
            table::next_out(&show).map(|episode| Plan::of(&show, 0, vec![episode]))
        }
        Thing::Episode(it) => Some(Plan::of(&it.show, it.season, vec![it.number])),
        Thing::Episodes(some) => Some(Plan::of(&some.show, some.season, some.numbers.clone())),
        _ => None,
    }
}

fn go(place: Place, action: Action, window: &mut Window, cx: &mut App) {
    let how = if action == Action::OpenAside { How::Behind } else { How::Here };
    nav::open_as(place, how, window, cx);
}

fn start(id: i64, episode: i64, action: Action, window: &mut Window, cx: &mut App) {
    if action == Action::FromStart {
        send::from_start(id, episode, window, cx);
    } else {
        nav::play(Watch::new(id, episode), window, cx);
    }
}

fn copy(place: &Place, cx: &mut App) {
    cx.write_to_clipboard(ClipboardItem::new_string(place.link()));
    undo::copied("Link copied", cx);
}

fn run_show(action: Action, show: &Show, window: &mut Window, cx: &mut App) {
    match (action, table::next_out(show)) {
        (Action::Play | Action::FromStart, Some(episode)) => start(show.id, episode, action, window, cx),
        (Action::Watched, Some(episode)) => send::mark(show, episode, cx),
        (Action::Watched, None) if table::seen_film(show) => send::unmark(show, 1, cx),
        (Action::UpNext, Some(episode)) if table::lined_up(show.id, episode, cx) => {
            send::unline(show, Some(vec![episode]), cx);
        }
        (Action::UpNext, Some(episode)) => send::line_up(show, vec![episode], cx),
        (Action::Download, Some(episode)) => send::download(show, 0, vec![episode], cx),
        (Action::Open | Action::OpenAside, _) => go(Place::Show(show.id), action, window, cx),
        (Action::Favourite, _) => send::set_favourite(show, show.favourite != Some(true), cx),
        (Action::Alert, _) => send::switch_alert(show, show.alert != Some(true), cx),
        (Action::CopyLink, _) => copy(&Place::Show(show.id), cx),
        (Action::NotInterested, _) => send::not_interested(show, cx),
        (Action::Remove, _) => send::remove_show(show, cx),
        _ => {}
    }
}

pub fn set_mark(show: &Show, mark: &Mark, window: &mut Window, cx: &mut App) {
    let (show, episode, watched) = (show.clone(), mark.episode, mark.watched);
    let send = move |cx: &mut App| {
        if watched { send::mark(&show, episode, cx) } else { send::unmark(&show, episode, cx) }
    };
    let Some(ask) = &mark.ask else { return send(cx) };
    let words = if ask.note.is_empty() { String::new() } else { format!("{}.", ask.note) };
    let question = Question {
        title: ask.question.clone().into(),
        words: words.into(),
        yes: ask.yes.clone().into(),
        no: "Cancel".into(),
        red: false,
    };
    layers::ask(question, move |_, cx| send(cx), window, cx);
}

fn run_episode(action: Action, it: &Episode, window: &mut Window, cx: &mut App) {
    let show = &it.show;
    let released = |fits: &dyn Fn(&Out) -> bool| it.released.iter().map(|own| &own.act).find(|act| fits(act)).cloned();
    let adds = |act: &Out| matches!(act, Out::AddToUpNext(_));
    match action {
        Action::Play | Action::FromStart => start(show.id, it.number, action, window, cx),
        Action::Open | Action::OpenAside => go(Place::Show(show.id), action, window, cx),
        Action::Watched => {
            match (released(&|act| matches!(act, Out::MarkWatched(_) | Out::MarkNotWatched(_))), &it.mark) {
                (Some(Out::MarkWatched(to)), _) => send::mark(show, to, cx),
                (Some(Out::MarkNotWatched(from)), _) => send::unmark(show, from, cx),
                (_, Some(mark)) => set_mark(show, mark, window, cx),
                _ if it.watched => send::unmark(show, it.number, cx),
                _ => send::mark(show, it.number, cx),
            }
        }
        Action::UpNext => {
            let drop = released(&|act| matches!(act, Out::RemoveFromUpNext(_)));
            match drop.or_else(|| released(&adds)) {
                Some(Out::RemoveFromUpNext(numbers)) => send::unline(show, Some(numbers), cx),
                Some(Out::AddToUpNext(numbers)) => send::line_up(show, numbers, cx),
                _ if table::lined_up(show.id, it.number, cx) => send::unline(show, Some(vec![it.number]), cx),
                _ => send::line_up(show, vec![it.number], cx),
            }
        }
        Action::Rest => {
            if let Some(Out::AddToUpNext(numbers)) = released(&adds) {
                send::line_up(show, numbers, cx);
            }
        }
        Action::ToTop => send::move_in_line(show, 0, cx),
        Action::Download => send::download(show, it.season, vec![it.number], cx),
        Action::Release => {
            choose_release(Choose::play(show, it.number, it.season), window, cx);
        }
        Action::Keep => {
            let rows = table::rows_of(it, cx);
            let keep = !rows.iter().find(|row| row.finished()).is_some_and(|row| row.kept);
            pc::keep(&rows, keep, cx);
        }
        Action::ShowInFolder => {
            if let Some(row) = table::rows_of(it, cx).iter().find(|row| row.finished()) {
                pc::show_in_folder(format!("episode {}", it.shown), row.info_hash.clone(), cx);
            }
        }
        Action::Secret => {
            if let Some(reveal) = &it.reveal {
                reveal(it.spoiler, window, cx);
            }
        }
        Action::Discuss => {
            let link = it.choices.iter().find_map(|own| match &own.act {
                Listed::Discuss(link) => Some(link.as_str()),
                _ => None,
            });
            if let Some(link) = link.filter(|link| link.starts_with("https://")) {
                cx.open_url(link);
            }
        }
        Action::CopyLink => copy(&Place::Watch(Watch::new(show.id, it.number)), cx),
        Action::Select => {
            if let Some(select) = &it.select {
                select(window, cx);
            }
        }
        Action::Remove => match it.place {
            In::Queue => send::unline(show, None, cx),
            In::Continue => send::hide_from_up_next(show, it.number, cx),
            In::History => send::forget_seen(show, Some((it.number, it.key.clone())), cx),
            _ => pc::remove(&table::rows_of(it, cx), cx),
        },
        Action::RemoveShow => send::forget_seen(show, None, cx),
        _ => {}
    }
}

fn run_download(action: Action, it: &Download, window: &mut Window, cx: &mut App) {
    match action {
        Action::Open | Action::OpenAside => return go(Place::Show(it.show().id), action, window, cx),
        Action::Select => {
            if let Some(select) = &it.select {
                select(window, cx);
            }
            return;
        }
        _ => {}
    }
    let Some(choice) = table::choice_of(action, it).cloned() else { return };
    if choice.asks.is_empty() {
        return load(action, choice.act, it, window, cx);
    }
    let own = it.clone();
    let many = matches!(it.what, Loaded::Run(_) | Loaded::Show(_));
    let words = match (choice.note.is_empty(), many || it.card.menu_details.is_empty()) {
        (false, _) if choice.act == Pc::Replace => {
            format!("{}: {}. {}", it.card.title, it.card.details, choice.note)
        }
        (false, _) => choice.note.clone(),
        (true, true) => it.card.menu_title.clone(),
        (true, false) => format!("{} · {}", it.card.menu_title, it.card.menu_details),
    };
    let words = match choice.act {
        Pc::LeaveQueue => format!("{words}. You can download it again any time."),
        _ => words,
    };
    let title = if choice.act == Pc::Replace { &choice.asks } else { &choice.label };
    let question = Question {
        title: format!("{title}?").into(),
        words: words.into(),
        yes: choice.asks.clone().into(),
        no: "Cancel".into(),
        red: action == Action::Remove,
    };
    layers::ask(question, move |window, cx| load(action, choice.act, &own, window, cx), window, cx);
}

fn load(action: Action, act: Pc, it: &Download, window: &mut Window, cx: &mut App) {
    let show = it.show();
    match (action, &it.what) {
        (Action::Play, _) => {
            let place = it.card.play.as_ref().and_then(|own| Some((own.anime_id, own.ep_key.parse().ok()?)));
            if let Some((id, episode)) = place.or_else(|| Some((show.id, it.episode()?))) {
                nav::play(Watch::new(id, episode), window, cx);
            }
        }
        (Action::Release, _) => {
            if let Some(episode) = it.episode() {
                let (hash, season) = it.release();
                choose_release(Choose::download(&show, episode, season).current(hash, false), window, cx);
            }
        }
        (Action::Pause, _) => pc::hold(it, act == Pc::Pause, cx),
        (Action::Keep, _) => pc::keep(&it.rows(), act == Pc::Keep, cx),
        (Action::ShowInFolder, _) => {
            if let Some(row) = it.rows().first() {
                pc::show_in_folder(it.card.name.clone(), row.info_hash.clone(), cx);
            }
        }
        (Action::Secret, _) => {
            if let Some(reveal) = &it.reveal {
                reveal(act == Pc::ShowTitle, window, cx);
            }
        }
        (Action::TryAgain, Loaded::Run(run)) => pc::try_many(run.anime_id, run.numbers(), cx),
        (Action::TakeBest, Loaded::Hold(hold)) => pc::take_best(hold, cx),
        (Action::Replace, Loaded::Offer(offer)) => pc::replace(offer, cx),
        (Action::DontOffer, Loaded::Offer(offer)) => pc::dont_offer(offer, cx),
        (Action::Remove, _) => pc::drop_it(it, act, cx),
        _ => {
            let Some(wish) = pc::wish_of(it) else { return };
            match action {
                Action::Now => pc::now(&wish, cx),
                Action::TryAgain => pc::try_again(&wish, cx),
                Action::ToTop => pc::shift(&wish, Shift::Top, cx),
                Action::Up => pc::shift(&wish, Shift::Up, cx),
                Action::Down => pc::shift(&wish, Shift::Down, cx),
                Action::ToBottom => pc::shift(&wish, Shift::Bottom, cx),
                _ => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn download_runs_never_say_the_same_thing_twice() {
        let words = |left: &[i64], out: &[i64]| runs(left, out).into_iter().map(|(words, _)| words).collect::<Vec<_>>();
        let all: Vec<i64> = (1..=24).collect();
        assert_eq!(
            words(&all[4..], &all),
            ["Next episode", "Next 3", "Next 12", "All unwatched (20)", "Everything out (24)"]
        );
        assert_eq!(words(&[12], &[12]), ["Next episode"]);
        assert_eq!(words(&[], &[1, 2]), ["Everything out (2)"]);
        assert_eq!(words(&[1, 2, 3], &[1, 2, 3]), ["Next episode", "Next 3"]);
        assert!(words(&[], &[]).is_empty());
    }
}
