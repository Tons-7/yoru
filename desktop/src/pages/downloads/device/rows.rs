use std::cell::Cell;
use std::rc::Rc;

use gpui::prelude::*;
use gpui::{
    AnyElement, App, Bounds, ClickEvent, Context, Div, ElementId, MouseButton, Pixels, Role, SharedString, Stateful,
    Toggled, Window, canvas, div, relative,
};
use gpui_kit::TestSupportExt as _;

use super::pick::ask_to_remove;
use super::{Device, How, card};
use crate::images::picture;
use crate::look::{self, Look, Words, u};
use crate::nav;
use crate::pages::episodes::{is_revealed, reveal};
use crate::parts::button::{Button, button, icon_button};
use crate::parts::icon;
use crate::parts::layers::{self, At, Question};
use crate::parts::menu::Item;
use crate::parts::rows::episode::tick_box;
use crate::parts::settle::folds;
use crate::rules::activity::size;
use crate::rules::library::count_of;
use crate::rules::storage::{SavePhase, Saving};
use crate::state::places::{Place, Watch};
use crate::state::saved::{self, Group, Key, Saved, Stored};

const COVER: (f32, f32) = (44., 62.);
const ORIGINAL_FOR: &str = "Original, to keep its subtitles";

pub fn named(title: &str, episode: i64, film: bool) -> String {
    if film { title.into() } else { format!("{title} · Episode {episode}") }
}

pub fn details(bytes: i64, watched: bool, share: f64) -> String {
    let percent = (share * 100.).floor();
    match (watched, percent > 0.) {
        (true, _) => format!("{} · Watched", size(bytes)),
        (false, true) => format!("{} · {percent}% watched", size(bytes)),
        (false, false) => size(bytes),
    }
}

fn with_kind(words: String, one: &Stored) -> String {
    match (one.smaller(), one.for_subtitles) {
        (true, _) => format!("{words} · {}p", one.quality),
        (false, true) => format!("{words} · {ORIGINAL_FOR}"),
        (false, false) if one.for_size => format!("{words} · Original, 720p isn't smaller"),
        (false, false) => words,
    }
}

pub fn episode_words(shown: i64, name: &str, hidden: bool) -> String {
    if name.is_empty() || hidden { format!("Episode {shown}") } else { format!("Episode {shown} · {name}") }
}

pub fn show_words(count: usize, bytes: i64, watched: usize, picked: Option<usize>) -> String {
    if let Some(picked) = picked.filter(|picked| *picked > 0) {
        return format!("{picked} of {count} selected");
    }
    let seen = if watched > 0 { format!(" · {watched} watched") } else { String::new() };
    format!("{} · {}{seen}", count_of(count as i64, "episode"), size(bytes))
}

#[derive(IntoElement)]
struct More {
    id: ElementId,
    name: SharedString,
    title: SharedString,
    items: Vec<Item>,
}

impl RenderOnce for More {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let spot: Rc<Cell<Bounds<Pixels>>> = window
            .use_keyed_state((self.id.clone(), "spot"), cx, |_, _| Rc::new(Cell::new(Bounds::default())))
            .read(cx)
            .clone();
        let (seen, title, items) = (spot.clone(), self.title, self.items);
        div()
            .relative()
            .flex_none()
            .child(canvas(move |bounds, _, _| seen.set(bounds), |_, (), _, _| {}).absolute().inset_0())
            .child(icon_button(self.id, "ellipsis", self.name).opens(false).on_click(move |_, window, cx| {
                layers::menu(title.clone(), items.clone(), At::UnderRight(spot.get()), window, cx);
            }))
    }
}

fn with_menu(row: Stateful<Div>, title: String, items: Vec<Item>) -> Stateful<Div> {
    let title = SharedString::from(title);
    row.on_mouse_down(MouseButton::Right, move |event, window, cx| {
        cx.stop_propagation();
        layers::menu(title.clone(), items.clone(), At::Point(event.position), window, cx);
    })
}

fn to_show(show: i64) -> Item {
    let go = move |window: &mut Window, cx: &mut App| {
        nav::open(Place::Show(show), window, cx);
    };
    Item::run("Go to show", go).icon("arrow-right")
}

fn play(id: &str, name: &str, key: Key, narrow: bool) -> Button {
    let (id, said) = (SharedString::from(format!("play-{id}")), format!("Play {name}"));
    let made = if narrow { icon_button(id, "play", said).usual() } else { button(id, "Play").icon("play").name(said) };
    made.on_click(move |_, window, cx| nav::play(Watch::new(key.0, key.1), window, cx))
}

fn episode_items(saved: &Saved, one: &Stored, linked: bool, cx: &App) -> Vec<Item> {
    let key = one.key();
    let mut items =
        vec![Item::run("Play", move |window, cx| nav::play(Watch::new(key.0, key.1), window, cx)).icon("play")];
    if !one.name.is_empty() && saved.hides(one) {
        let shown = is_revealed(key.0, key.1, cx);
        let (words, sign) = if shown { ("Hide title", "eye-off") } else { ("Show title", "eye") };
        items.push(Item::run(words, move |_, cx| reveal(key.0, key.1, !shown, cx)).icon(sign));
    }
    if linked {
        items.push(to_show(key.0));
    }
    items.push(Item::line());
    items.push(Item::run("Remove from this device", move |_, cx| saved::remove(&[key], cx)).icon("trash").red());
    items
}

fn show_items(show: i64, keys: Vec<Key>, linked: bool) -> Vec<Item> {
    let mut items = Vec::new();
    if linked {
        items.extend([to_show(show), Item::line()]);
    }
    let remove = move |window: &mut Window, cx: &mut App| {
        let gone = keys.clone();
        ask_to_remove(keys.len(), move |cx| saved::remove(&gone, cx), window, cx);
    };
    items.push(Item::run("Remove all from this device", remove).icon("trash").red());
    items
}

pub fn cover(url: &str, (wide, tall): (f32, f32), look: &Look) -> impl IntoElement + use<> {
    let muted = look.muted;
    picture(SharedString::from(url.to_string()))
        .flex_none()
        .w(u(wide))
        .h(u(tall))
        .rounded(u(6.))
        .bg(look.control)
        .missing(move |_, _| {
            let sign = icon("film").size(u(20.)).text_color(muted);
            div().size_full().flex().items_center().justify_center().child(sign)
        })
}

fn ticked(row: Stateful<Div>, name: &str, all: bool, some: bool, look: &Look) -> Stateful<Div> {
    let state = match (all, some) {
        (true, _) => Toggled::True,
        (_, true) => Toggled::Mixed,
        _ => Toggled::False,
    };
    row.role(Role::CheckBox)
        .aria_label(SharedString::from(format!("Select {name}")))
        .aria_toggled(state)
        .tab_index(0)
        .cursor_pointer()
        .child(div().flex_none().child(tick_box(all, look)))
}

fn two_lines(title: impl IntoElement, line: impl IntoElement, look: &Look) -> Div {
    let line = div().truncate().small_words().text_color(look.muted).child(line);
    div().flex_1().min_w_0().child(title).child(line)
}

fn ask_to_cancel(key: Key, name: &str, saving: &Saving, window: &mut Window, cx: &mut App) {
    if saving.bytes == 0 || saving.phase == SavePhase::Failed {
        return saved::cancel(key, cx);
    }
    let question = Question {
        title: saving.cancel_words().into(),
        words: name.to_string().into(),
        yes: "Cancel save".into(),
        no: "Keep saving".into(),
        red: true,
    };
    layers::ask(question, move |_, cx| saved::cancel(key, cx), window, cx);
}

fn turn(id: &str, name: &str, key: Key, phase: SavePhase) -> Button {
    match phase {
        SavePhase::Failed => button(SharedString::from(format!("again-{id}")), "Try again")
            .name(format!("Try again to save {name}"))
            .on_click(move |_, _, cx| saved::again(key, cx)),
        SavePhase::Paused => {
            icon_button(SharedString::from(format!("turn-{id}")), "play", format!("Carry on saving {name}"))
                .tip("Carry on")
                .on_click(move |_, _, cx| saved::again(key, cx))
        }
        _ => icon_button(SharedString::from(format!("turn-{id}")), "pause", format!("Pause saving {name}"))
            .tip("Pause")
            .on_click(move |_, _, cx| saved::pause(key, cx)),
    }
}

pub fn saving_row(name: String, saving: Saving, place: usize, cx: &App) -> AnyElement {
    let look = look::of(cx);
    let key = (saving.anime_id, saving.episode);
    let id = format!("{}-{}", key.0, key.1);
    let failed = saving.phase == SavePhase::Failed;
    let words = saving.words(place);
    let fill = if saving.phase == SavePhase::Paused { look.muted } else { look.accent };
    let bar = saving.bar().map(|percent| {
        let share = (percent / 100.).clamp(0., 1.) as f32;
        let full = div().h_full().w(relative(share)).rounded_full().bg(fill);
        div().mt(u(6.)).h(u(4.)).w_full().rounded_full().bg(look.control).child(full)
    });
    let stop = if failed { format!("Remove {name} from this list") } else { format!("Cancel saving {name}") };
    let (spoken, about) = (format!("{name}, {words}"), name.clone());
    let turn = turn(&id, &name, key, saving.phase);
    let (beside, beneath) = if failed && saving.smaller {
        let whole = button(SharedString::from(format!("original-{id}")), "Save the original")
            .name(format!("Save the original of {name}"))
            .on_click(move |_, _, cx| saved::save_original(key, cx));
        (None, Some(div().mt(u(8.)).flex().flex_wrap().gap(u(8.)).child(whole).child(turn)))
    } else {
        (Some(turn), None)
    };
    let cancel = icon_button(SharedString::from(format!("cancel-{id}")), "x", stop)
        .tip(if failed { "Remove" } else { "Cancel" })
        .on_click(move |_, window, cx| ask_to_cancel(key, &about, &saving, window, cx));
    div()
        .id(SharedString::from(format!("saving-{id}")))
        .role(Role::ListItem)
        .aria_label(spoken)
        .min_h(u(64.))
        .py(u(8.))
        .flex()
        .items_center()
        .gap(u(8.))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(div().line_clamp(2).text_ellipsis().label_words().text_color(look.text).child(name))
                .child(div().small_words().text_color(if failed { look.bad } else { look.muted }).child(words))
                .children(bar)
                .children(beneath),
        )
        .children(beside)
        .child(cancel)
        .test_support()
        .into_any_element()
}

impl Device {
    fn saved_row(&self, group: &Group, one: &Stored, how: How, cx: &Context<Self>) -> AnyElement {
        let look = look::of(cx);
        let saved = self.saved.read(cx);
        let key = one.key();
        let id = format!("{}-{}", key.0, key.1);
        let name = named(&group.title, one.shown, saved.is_film(group.show));
        let title = episode_words(one.shown, &one.name, saved.hides(one) && !is_revealed(key.0, key.1, cx));
        let (watched, share) = saved.seen(one);
        let words = with_kind(details(one.bytes, watched, share), one);
        let spoken = SharedString::from(format!("{name}, {words}"));
        let title = div().truncate().label_words().text_color(look.text).child(title);
        let row = div()
            .id(SharedString::from(format!("saved-{id}")))
            .min_h(u(60.))
            .py(u(8.))
            .flex()
            .items_center()
            .gap(u(8.));
        if self.picked.on {
            let on = self.picked.has(&key);
            return ticked(row.gap(u(12.)), &name, on, false, look)
                .on_click(cx.listener(move |device, _, _, cx| device.pick(&[key], cx)))
                .child(two_lines(title, words, look))
                .test_support()
                .into_any_element();
        }
        let items = episode_items(saved, one, how.linked, cx);
        let more = More {
            id: SharedString::from(format!("more-{id}")).into(),
            name: format!("More for {name}").into(),
            title: name.clone().into(),
            items: items.clone(),
        };
        with_menu(row.role(Role::ListItem).aria_label(spoken), name.clone(), items)
            .child(two_lines(title, words, look))
            .child(play(&id, &name, key, how.narrow))
            .child(more)
            .test_support()
            .into_any_element()
    }

    pub(super) fn show_card(&self, group: &Group, how: How, cx: &Context<Self>) -> AnyElement {
        let look = look::of(cx);
        let saved = self.saved.read(cx);
        let (show, film) = (group.show, saved.is_film(group.show));
        let keys: Vec<Key> = group.episodes.iter().map(Stored::key).collect();
        let only = if let [one] = group.episodes.as_slice() { Some(one) } else { None };
        let open = only.is_none() && self.open.contains(&show);
        let chosen = keys.iter().filter(|key| self.picked.has(key)).count();
        let (episode, line) = match only {
            Some(one) => {
                let (watched, share) = saved.seen(one);
                let hidden = saved.hides(one) && !is_revealed(show, one.episode, cx);
                let episode = (!film).then(|| episode_words(one.shown, &one.name, hidden));
                (episode, with_kind(details(one.bytes, watched, share), one))
            }
            None => {
                let bytes = group.episodes.iter().map(|one| one.bytes).sum();
                let watched = group.episodes.iter().filter(|one| saved.seen(one).0).count();
                (None, show_words(keys.len(), bytes, watched, self.picked.on.then_some(chosen)))
            }
        };
        let title = div().truncate().strong_words().text_color(look.text).child(group.title.clone());
        let title = div()
            .child(title)
            .children(episode.map(|episode| div().truncate().small_words().text_color(look.body).child(episode)));
        let over = look.hover_row;
        let body = div()
            .id(SharedString::from(format!("saved-show-{show}")))
            .flex_1()
            .min_w_0()
            .min_h(u(COVER.1))
            .flex()
            .items_center()
            .gap(u(12.))
            .rounded(u(8.));
        let inside = two_lines(title, line.clone(), look);
        let pictured = cover(&group.cover, COVER, look);
        let head = div().flex().items_center().gap(u(8.)).py(u(4.));
        let head = if self.picked.on {
            let picks = keys.clone();
            let all = chosen == keys.len();
            let body = ticked(body, &group.title, all, chosen > 0 && !all, look)
                .on_click(cx.listener(move |device, _, _, cx| device.pick(&picks, cx)));
            head.child(body.child(pictured).child(inside).test_support())
        } else {
            let items = match only {
                Some(one) => episode_items(saved, one, how.linked, cx),
                None => show_items(show, keys.clone(), how.linked),
            };
            let body = with_menu(body, group.title.clone(), items.clone());
            let body = match (how.linked, only) {
                (true, _) => body
                    .role(Role::Link)
                    .aria_label(SharedString::from(format!("Open {}, {line}", group.title)))
                    .tab_index(0)
                    .cursor_pointer()
                    .hover(move |body| body.bg(over))
                    .on_click(move |event: &ClickEvent, window, cx| {
                        nav::open_as(Place::Show(show), nav::how(event, cx), window, cx);
                    }),
                (false, None) => body
                    .role(Role::Button)
                    .aria_label(SharedString::from(format!("{}, {line}", group.title)))
                    .tab_index(0)
                    .cursor_pointer()
                    .hover(move |body| body.bg(over))
                    .on_click(cx.listener(move |device, _, _, cx| device.fold(show, cx))),
                _ => body.role(Role::Group).aria_label(SharedString::from(format!("{}, {line}", group.title))),
            };
            let more = More {
                id: SharedString::from(format!("more-show-{show}")).into(),
                name: format!("More for {}", group.title).into(),
                title: group.title.clone().into(),
                items,
            };
            head.child(body.child(pictured).child(inside).test_support())
                .children(only.map(|one| {
                    let name = named(&group.title, one.shown, film);
                    play(&format!("{show}-{}", one.episode), &name, one.key(), how.narrow)
                }))
                .child(more)
        };
        let fold = only.is_none().then(|| {
            let (sign, words) = if open { ("chevron-up", "Hide episodes") } else { ("chevron-down", "Show episodes") };
            icon_button(SharedString::from(format!("fold-{show}")), sign, format!("{words} of {}", group.title))
                .tip(words)
                .opens(open)
                .on_click(cx.listener(move |device, _, _, cx| device.fold(show, cx)))
        });
        let rows = open.then(|| div().children(group.episodes.iter().map(|one| self.saved_row(group, one, how, cx))));
        card(cx)
            .child(head.children(fold))
            .child(folds(SharedString::from(format!("episodes-{show}")), 4., rows))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_saved_episode_says_its_size_and_how_far_it_was_watched() {
        let bytes = 1_400_000_000;
        assert_eq!(details(bytes, false, 0.), size(bytes));
        assert_eq!(details(bytes, false, 0.004), size(bytes));
        assert_eq!(details(bytes, false, 0.426), format!("{} · 42% watched", size(bytes)));
        assert_eq!(details(bytes, true, 0.95), format!("{} · Watched", size(bytes)));
    }

    #[test]
    fn a_smaller_copy_and_a_kept_original_say_so() {
        let said = |one: Stored| with_kind("1 GB".into(), &one);
        assert_eq!(said(Stored::default()), "1 GB");
        assert_eq!(said(Stored { quality: "720".into(), ..Stored::default() }), "1 GB · 720p");
        let kept = Stored { for_subtitles: true, ..Stored::default() };
        assert_eq!(said(kept), "1 GB · Original, to keep its subtitles");
        let lighter = Stored { for_size: true, ..Stored::default() };
        assert_eq!(said(lighter), "1 GB · Original, 720p isn't smaller");
    }

    #[test]
    fn a_film_has_no_episode_number() {
        assert_eq!(named("Your Name", 1, true), "Your Name");
        assert_eq!(named("Show", 3, false), "Show · Episode 3");
    }

    #[test]
    fn a_hidden_title_is_not_told() {
        assert_eq!(episode_words(4, "The End", false), "Episode 4 · The End");
        assert_eq!(episode_words(4, "The End", true), "Episode 4");
        assert_eq!(episode_words(4, "", false), "Episode 4");
    }

    #[test]
    fn a_show_says_what_it_holds_or_what_is_selected() {
        let bytes = 2_000_000_000;
        assert_eq!(show_words(3, bytes, 0, None), format!("3 episodes · {}", size(bytes)));
        assert_eq!(show_words(3, bytes, 2, Some(0)), format!("3 episodes · {} · 2 watched", size(bytes)));
        assert_eq!(show_words(3, bytes, 2, Some(1)), "1 of 3 selected");
    }
}
