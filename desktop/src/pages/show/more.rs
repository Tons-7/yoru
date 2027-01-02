use gpui::{App, Entity, SharedString, Window};

use super::acts;
use super::download::{Download, Step};
use super::lead::Main;
use super::whole::{Whole, clock};
use crate::actions::{self, Action, Focus, Thing};
use crate::look::Class;
use crate::parts::layers::{self, At};
use crate::parts::menu::Item;
use crate::rules::episodes::{Listed, passed_over};
use crate::rules::show::{Watching, score_button};
use crate::server::episodes::Episode;
use crate::server::shows::Page;

pub fn first(whole: &Entity<Whole>, cx: &App) -> i64 {
    let whole = whole.read(cx);
    let (Some(page), list) = (whole.page(cx), whole.episodes(cx)) else { return 1 };
    let episodes: &[Episode] = list.as_ref().map_or(&[], |list| &list.items);
    let skips_filler = whole.prefs(cx).map(|prefs| prefs.on("playback.skip_filler"));
    Watching { page: &page, episodes, skips_filler }.first()
}

pub fn ahead(episodes: &[Episode], progress: i64, now: i64, unreleased: bool, no_filler: bool) -> Vec<i64> {
    let listed = Listed::of(episodes, now, unreleased);
    listed
        .out()
        .filter(|episode| !episode.watched && episode.number > progress)
        .filter(|episode| !no_filler || !passed_over(episode))
        .map(|episode| episode.number)
        .collect()
}

pub fn runs(numbers: &[i64]) -> Vec<(String, Vec<i64>)> {
    let mut runs = Vec::new();
    if let Some(next) = numbers.first() {
        runs.push((format!("Episode {next}"), vec![*next]));
    }
    for count in [3, 5, 12] {
        if numbers.len() > count {
            runs.push((format!("Next {count}"), numbers[..count].to_vec()));
        }
    }
    if numbers.len() > 1 && numbers.len() <= 24 {
        runs.push((format!("All {} left", numbers.len()), numbers.to_vec()));
    }
    runs
}

fn line_up(whole: &Entity<Whole>, page: &Page, cx: &App) -> Option<Item> {
    let own = whole.read(cx);
    let list = own.episodes(cx)?;
    let unreleased = page.facts.status == "NOT_YET_RELEASED";
    let no_filler = own.prefs(cx).is_some_and(|prefs| prefs.on("playback.skip_filler"));
    let numbers = ahead(&list.items, page.progress, clock().now_millis, unreleased, no_filler);
    let items = runs(&numbers).into_iter().map(|(words, numbers)| {
        let own = whole.clone();
        Item::run(words, move |window, cx| acts::line_up(&own, numbers.clone(), window, cx))
    });
    let items: Vec<_> = items.collect();
    (!items.is_empty()).then(|| Item::more("Add next episodes to Up next", items).icon("list-plus"))
}

fn of(action: Action, whole: &Entity<Whole>, thing: &Thing, words: &'static str, cx: &App) -> Option<Item> {
    let offer = actions::offer(action, thing, cx)?;
    let own = whole.clone();
    let line = actions::line_of(action);
    let words = if words.is_empty() { offer.words } else { words.into() };
    let item = Item::run(words, move |window, cx| acts::run(action, &own, window, cx)).icon(line.icon).keys(line.key);
    Some(match offer.ticked {
        Some(ticked) => item.ticked(ticked),
        None => item,
    })
}

fn small(whole: &Entity<Whole>, download: &Entity<Download>, page: &Page, at: At, cx: &App) -> Vec<Item> {
    let (score, get) = (whole.clone(), download.clone());
    let there = whole.read(cx).episodes(cx).map(|_| download.read(cx).summary(cx));
    let still = there.filter(|words| words != "Download").unwrap_or_default().replace("Download ", "");
    vec![
        Item::run(if page.score > 0 { "Your score" } else { "Rate" }, move |window, cx| {
            acts::list(&score, Focus::Score, at, window, cx);
        })
        .icon("star")
        .note(if page.score > 0 { score_button(page.score) } else { String::new() })
        .keys("R"),
        Item::run("Download", move |window, cx| {
            get.update(cx, |get, cx| {
                if let At::Under(place) | At::UnderRight(place) = at {
                    get.stand_at(place);
                }
                get.open(Step::Choose, window, cx);
            });
        })
        .icon("download")
        .note(still),
    ]
}

pub fn beside_the_alert(summary: &str, alert: bool) -> String {
    let own = summary.split(" · ").filter(|part| !alert || !matches!(*part, "Alerts on" | "Alerts off"));
    own.collect::<Vec<_>>().join(" · ")
}

fn playing(whole: &Entity<Whole>, page: &Page, cx: &App) -> Vec<Item> {
    let mut items = Vec::new();
    let main = whole.read(cx).main(cx);
    let episode = first(whole, cx);
    if let Main::Next(_, again) = &main {
        let (own, again) = (whole.clone(), *again);
        items.push(
            Item::run(again.label, move |window, cx| acts::start_again(&own, again, window, cx)).icon("rotate-ccw"),
        );
    }
    if page.resume.is_some() {
        let own = whole.clone();
        items.push(
            Item::run("Play from the start", move |window, cx| acts::from_start(&own, episode, window, cx))
                .icon("rotate-ccw"),
        );
    }
    if !matches!(main, Main::Wait { .. } | Main::Unsure) {
        let own = whole.clone();
        items.push(
            Item::run("Choose release", move |window, cx| acts::release(&own, episode, window, cx)).icon("package"),
        );
    }
    items
}

fn listed(whole: &Entity<Whole>, download: &Entity<Download>, page: &Page, film: bool, cx: &App) -> Vec<Item> {
    let mut items = Vec::new();
    let show = acts::show_of(page);
    if film {
        let thing = Thing::Show(show.clone());
        items.extend(of(Action::UpNext, whole, &thing, "", cx));
        match download.read(cx).film(cx) {
            Some((mark, talk)) => {
                let (show, sign) = (show.clone(), if mark.watched { "check" } else { "rotate-ccw" });
                let words = mark.label.clone();
                let run = move |window: &mut Window, cx: &mut App| actions::set_mark(&show, &mark, window, cx);
                items.push(Item::run(words, run).icon(sign));
                items.extend(talk.map(|link| {
                    Item::run("Discuss on MyAnimeList", move |_, cx| cx.open_url(&link)).icon("message-circle")
                }));
            }
            None => items.extend(of(Action::Watched, whole, &thing, "", cx)),
        }
    } else {
        items.extend(line_up(whole, page, cx));
    }
    let thing = Thing::Show(show.suggested());
    if actions::offer(Action::NotInterested, &thing, cx).is_some() {
        let run = move |window: &mut Window, cx: &mut App| {
            actions::run(Action::NotInterested, &thing, window, cx);
        };
        items.push(Item::run("Not interested", run).icon("thumbs-down"));
    }
    items
}

fn outside(whole: &Entity<Whole>, class: Class, cx: &App) -> Vec<Item> {
    let has_button = usize::from(class > Class::S);
    let mut items: Vec<Item> = acts::trailer_items(whole, cx).into_iter().skip(has_button).collect();
    let own = whole.clone();
    items.push(Item::run("Copy link", move |_, cx| acts::copy_link(&own, cx)).icon("link").keys("Ctrl+C"));
    items
}

fn items(
    whole: &Entity<Whole>,
    download: &Entity<Download>,
    class: Class,
    summary: String,
    at: At,
    cx: &App,
) -> Vec<Item> {
    let Some(page) = whole.read(cx).page(cx) else { return Vec::new() };
    let film = whole.read(cx).film(cx);
    let mut own = if class == Class::S { small(whole, download, &page, at, cx) } else { Vec::new() };
    let has_button = matches!(whole.read(cx).main(cx), Main::Wait { unseen: true, .. });
    let alert = !has_button && (page.notify.on || acts::can_alert(&page, page.list_status));
    if alert {
        own.extend(of(Action::Alert, whole, &acts::for_alerts(&page), "Alert me", cx));
    }
    let settings = whole.clone();
    own.push(
        Item::run("This show", move |window, cx| acts::this_show(&settings, window, cx))
            .icon("sliders-horizontal")
            .note(beside_the_alert(&summary, alert)),
    );
    let groups = [own, playing(whole, &page, cx), listed(whole, download, &page, film, cx), outside(whole, class, cx)];
    let mut all = Vec::new();
    for group in groups.into_iter().filter(|group| !group.is_empty()) {
        if !all.is_empty() {
            all.push(Item::line());
        }
        all.extend(group);
    }
    all
}

pub fn open(
    whole: &Entity<Whole>,
    download: &Entity<Download>,
    class: Class,
    summary: String,
    at: At,
    window: &mut Window,
    cx: &mut App,
) {
    let title = SharedString::from(whole.read(cx).known(cx).title);
    let items = items(whole, download, class, summary, at, cx);
    layers::menu(title, items, at, window, cx);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn episodes(count: i64, watched: i64) -> Vec<Episode> {
        let one = |number| Episode {
            number,
            display: number,
            air_date: Some(1_600_000_000),
            watched: number <= watched,
            filler: if number == 5 { "filler".into() } else { String::new() },
            ..Episode::default()
        };
        (1..=count).map(one).collect()
    }

    #[test]
    fn only_what_is_left_is_lined_up() {
        let now = 1_798_000_000_000;
        assert_eq!(ahead(&episodes(6, 3), 3, now, false, false), [4, 5, 6]);
        assert_eq!(ahead(&episodes(6, 3), 3, now, false, true), [4, 6]);
        assert!(ahead(&episodes(6, 6), 6, now, false, false).is_empty());
    }

    #[test]
    fn alerts_are_told_once() {
        let words = "Alerts on · Auto-download off";
        assert_eq!(beside_the_alert(words, true), "Auto-download off");
        assert_eq!(beside_the_alert(words, false), words);
        assert_eq!(beside_the_alert("Alerts off", true), "");
        assert_eq!(beside_the_alert("Alerts off in Settings", true), "Alerts off in Settings");
    }

    #[test]
    fn the_runs_go_from_one_to_all() {
        let words = |count: i64| -> Vec<String> {
            let numbers: Vec<i64> = (1..=count).collect();
            runs(&numbers).into_iter().map(|run| run.0).collect()
        };
        assert_eq!(words(1), ["Episode 1"]);
        assert_eq!(words(6), ["Episode 1", "Next 3", "Next 5", "All 6 left"]);
        assert_eq!(words(40), ["Episode 1", "Next 3", "Next 5", "Next 12"]);
    }
}
