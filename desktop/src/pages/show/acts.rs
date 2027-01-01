use gpui::{App, Entity, Window};

use super::lead::Again;
use super::whole::Whole;
use crate::actions::{self, Action, Choose, Focus, Show, Thing};
use crate::nav;
use crate::parts::layers::{self, At, Question};
use crate::parts::menu::Item;
use crate::player::trailer::{Clip, on_youtube, plays_here};
use crate::rules::show::{REWATCH_HINT, REWATCH_NOTE, is_film, trailers};
use crate::server::live::Stale;
use crate::server::shows::{ListStatus, Page};
use crate::state::fetching::ShowPage;
use crate::state::places::{Place, Watch};
use crate::state::store::Change;

pub fn show_of(page: &Page) -> Show {
    Show::from(page).spot("page")
}

pub fn thing(whole: &Entity<Whole>, cx: &App) -> Option<Thing> {
    whole.read(cx).page(cx).map(|page| Thing::Show(show_of(&page)))
}

pub fn for_alerts(page: &Page) -> Thing {
    Thing::Show(Show { airing: Some("RELEASING".into()), ..show_of(page) })
}

pub fn can_alert(page: &Page, status: Option<ListStatus>) -> bool {
    let put_away = matches!(status, Some(ListStatus::Completed | ListStatus::Dropped));
    !put_away && !(is_film(&page.facts) && page.facts.status == "FINISHED")
}

pub fn run(action: Action, whole: &Entity<Whole>, window: &mut Window, cx: &mut App) {
    let thing = match action {
        Action::Alert => whole.read(cx).page(cx).map(|page| for_alerts(&page)),
        _ => thing(whole, cx),
    };
    if let Some(thing) = thing {
        actions::run(action, &thing, window, cx);
    }
}

pub fn list(whole: &Entity<Whole>, focus: Focus, at: At, window: &mut Window, cx: &mut App) {
    if let Some(page) = whole.read(cx).page(cx) {
        actions::list_panel(&show_of(&page), at, focus, window, cx);
    }
}

pub fn this_show(whole: &Entity<Whole>, window: &mut Window, cx: &mut App) {
    if let Some(page) = whole.read(cx).page(cx) {
        actions::this_show(&show_of(&page), window, cx);
    }
}

pub fn release(whole: &Entity<Whole>, episode: i64, window: &mut Window, cx: &mut App) {
    if let Some(page) = whole.read(cx).page(cx) {
        actions::choose_release(Choose::play(&show_of(&page), episode, 0), window, cx);
    }
}

pub fn from_start(whole: &Entity<Whole>, episode: i64, window: &mut Window, cx: &mut App) {
    if let Some(page) = whole.read(cx).page(cx) {
        let half = actions::Episode { started: true, ..actions::Episode::new(show_of(&page), episode) };
        actions::run(Action::FromStart, &half.into(), window, cx);
    }
}

pub fn line_up(whole: &Entity<Whole>, numbers: Vec<i64>, window: &mut Window, cx: &mut App) {
    if let Some(page) = whole.read(cx).page(cx) {
        let some = actions::Episodes { show: show_of(&page), season: 0, numbers, mark: None };
        actions::run(Action::UpNext, &Thing::Episodes(some), window, cx);
    }
}

pub fn start_again(whole: &Entity<Whole>, again: Again, window: &mut Window, cx: &mut App) {
    let own = whole.clone();
    let question = Question {
        title: format!("{}?", again.label).into(),
        words: format!("{REWATCH_NOTE}. {REWATCH_HINT}.").into(),
        yes: again.yes.into(),
        no: "Cancel".into(),
        red: false,
    };
    layers::ask(question, move |window, cx| restart(&own, window, cx), window, cx);
}

fn restart(whole: &Entity<Whole>, window: &mut Window, cx: &mut App) {
    let id = whole.read(cx).id;
    if !whole.update(cx, |whole, cx| whole.starts(true, cx)) {
        return;
    }
    let handle = window.window_handle();
    let (done, failed) = (whole.downgrade(), whole.downgrade());
    Change::new(move |yoru| yoru.set_status(id, ListStatus::Repeating, None, false))
        .in_line("list")
        .makes_old(Stale::after_list_change())
        .failing("Couldn't change your list")
        .then(move |_, cx| {
            done.update(cx, |whole, cx| whole.starts(false, cx)).ok();
            handle.update(cx, |_, window, cx| nav::play(Watch::new(id, 1), window, cx)).ok();
        })
        .otherwise(move |fault, cx| {
            failed.update(cx, |whole, cx| whole.starts(false, cx)).ok();
            crate::state::undo::warn(format!("Couldn't change your list: {}", fault.words), None, cx);
        })
        .show::<ShowPage>(move |ask, page| {
            if ask.0 == id {
                page.resume = None;
            }
        })
        .send(cx);
}

pub fn videos(whole: &Entity<Whole>, cx: &App) -> Vec<String> {
    let whole = whole.read(cx);
    let extra = whole.extra(cx);
    let Some(page) = whole.page(cx) else { return Vec::new() };
    trailers(&page.facts, extra.data().map(|extra| &**extra)).into_iter().map(String::from).collect()
}

pub fn trailer_items(whole: &Entity<Whole>, cx: &App) -> Vec<Item> {
    let ids = videos(whole, cx);
    let Some(first) = ids.first().map(|id| on_youtube(id)) else { return Vec::new() };
    let whole = whole.clone();
    vec![
        Item::run("Trailer", move |window, cx| trailer(&whole, window, cx)).icon("film"),
        Item::run("Trailer on YouTube", move |_, cx| cx.open_url(&first)).icon("external-link"),
    ]
}

pub fn trailer(whole: &Entity<Whole>, window: &mut Window, cx: &mut App) {
    let ids = videos(whole, cx);
    let Some(first) = ids.first() else { return };
    if !plays_here() {
        cx.open_url(&on_youtube(first));
        crate::state::undo::say("The trailer opened in your browser.", cx);
        return;
    }
    let title = whole.read(cx).known(cx).title;
    nav::trailer(Some(Clip { title: title.into(), ids }), window, cx);
}

pub fn copy_link(whole: &Entity<Whole>, cx: &mut App) {
    let link = Place::Show(whole.read(cx).id).link();
    cx.write_to_clipboard(gpui::ClipboardItem::new_string(link));
    crate::state::undo::copied("Link copied", cx);
}
