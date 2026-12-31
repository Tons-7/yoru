use gpui::prelude::*;
use gpui::{
    AnyElement, App, Axis, Context, Div, Entity, Role, ScrollHandle, SharedString, Subscription, Window, div, relative,
};
use gpui_kit::TestSupportExt as _;

use super::Downloads;
use crate::here::on_the_pc;
use crate::images::picture;
use crate::look::{self, Words, u};
use crate::nav;
use crate::pages::settings::own;
use crate::parts::button::{button, icon_button};
use crate::parts::controls::{SettingRow, segments, setting_group, setting_row};
use crate::parts::empty::empty;
use crate::parts::glide::Glide;
use crate::parts::layers::{self, Question};
use crate::parts::{BAR, Space, below, icon};
use crate::rules::activity::size;
use crate::rules::downloads::{Row, SavedHere, to_save};
use crate::rules::library::count_of;
use crate::rules::storage::{SavePhase, Saving};
use crate::state::places::Watch;
use crate::state::saved::{self, Group, Key, Saved, Stored};

const WIDE: f32 = 860.;
const KEEP_OPEN: &str = "Keep Yoru open while it saves. Closing it starts the unfinished one again.";

pub struct Side {
    view: Entity<Device>,
    scroll: ScrollHandle,
    pub glide: Glide,
}

impl Side {
    pub fn new(cx: &mut App) -> Option<Self> {
        let saved = saved::own(cx)?;
        let scroll = ScrollHandle::new();
        let glide = Glide::new(scroll.clone(), Axis::Vertical);
        let (own, wheel) = (scroll.clone(), glide.clone());
        let view = cx.new(|cx: &mut Context<Device>| {
            let heard = cx.observe(&saved, |_, _, cx| cx.notify());
            Device { saved, scroll: own, glide: wheel, _heard: heard }
        });
        Some(Self { view, scroll, glide })
    }

    pub fn scrolled(&self) -> bool {
        f32::from(self.scroll.offset().y) < -1.
    }
}

pub struct Device {
    saved: Entity<Saved>,
    scroll: ScrollHandle,
    glide: Glide,
    _heard: Subscription,
}

fn named(title: &str, episode: i64, film: bool) -> String {
    if film { title.into() } else { format!("{title} · Episode {episode}") }
}

fn details(bytes: i64, watched: bool, share: f64) -> String {
    let percent = (share * 100.).floor();
    match (watched, percent > 0.) {
        (true, _) => format!("{} · Watched", size(bytes)),
        (false, true) => format!("{} · {percent}% watched", size(bytes)),
        (false, false) => size(bytes),
    }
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

fn saving_row(name: String, saving: Saving, place: usize, cx: &App) -> AnyElement {
    let look = look::of(cx);
    let key = (saving.anime_id, saving.episode);
    let id = format!("{}-{}", key.0, key.1);
    let failed = saving.phase == SavePhase::Failed;
    let words = saving.words(place);
    let bar = saving.bar().map(|percent| {
        let share = (percent / 100.).clamp(0., 1.) as f32;
        let full = div().h_full().w(relative(share)).rounded_full().bg(look.accent);
        div().mt(u(6.)).h(u(4.)).w_full().rounded_full().bg(look.control).child(full)
    });
    let again = failed.then(|| {
        button(SharedString::from(format!("again-{id}")), "Try again")
            .name(format!("Try again to save {name}"))
            .on_click(move |_, _, cx| saved::again(key, cx))
    });
    let stop = if failed { format!("Remove {name} from this list") } else { format!("Cancel saving {name}") };
    let spoken = format!("{name}, {words}");
    let about = name.clone();
    let cancel = icon_button(SharedString::from(format!("cancel-{id}")), "x", stop)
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
                .child(div().truncate().label_words().text_color(look.text).child(name))
                .child(div().small_words().text_color(if failed { look.bad } else { look.muted }).child(words))
                .children(bar),
        )
        .children(again)
        .child(cancel)
        .test_support()
        .into_any_element()
}

fn saved_row(saved: &Saved, group: &Group, one: &Stored, cx: &App) -> AnyElement {
    let look = look::of(cx);
    let (key, film) = (one.key(), saved.is_film(group.show));
    let id = format!("{}-{}", key.0, key.1);
    let name = named(&group.title, one.shown, film);
    let hidden = one.name.is_empty() || saved.hides(one);
    let title = match (film, hidden) {
        (true, _) => "Film".to_string(),
        (false, true) => format!("Episode {}", one.shown),
        (false, false) => format!("Episode {} · {}", one.shown, one.name),
    };
    let (watched, share) = saved.seen(one);
    let words = details(one.bytes, watched, share);
    let play = button(SharedString::from(format!("play-{id}")), "Play")
        .icon("play")
        .name(format!("Play {name}"))
        .on_click(move |_, window, cx| nav::play(Watch::new(key.0, key.1), window, cx));
    let remove =
        icon_button(SharedString::from(format!("remove-{id}")), "trash", format!("Remove {name} from this device"))
            .on_click(move |_, _, cx| saved::remove(&[key], cx));
    div()
        .id(SharedString::from(format!("saved-{id}")))
        .role(Role::ListItem)
        .aria_label(format!("{name}, {words}"))
        .min_h(u(64.))
        .py(u(8.))
        .flex()
        .items_center()
        .gap(u(8.))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(div().truncate().label_words().text_color(look.text).child(title))
                .child(div().small_words().text_color(look.muted).child(words)),
        )
        .child(play)
        .child(remove)
        .test_support()
        .into_any_element()
}

fn card(cx: &App) -> Div {
    div().mt(u(12.)).px(u(12.)).py(u(8.)).rounded(u(12.)).bg(look::of(cx).card)
}

fn show_card(saved: &Saved, group: &Group, cx: &App) -> AnyElement {
    let look = look::of(cx);
    let muted = look.muted;
    let bytes: i64 = group.episodes.iter().map(|one| one.bytes).sum();
    let count = count_of(group.episodes.len() as i64, "episode");
    let line = if saved.is_film(group.show) { size(bytes) } else { format!("{count} · {}", size(bytes)) };
    let cover = picture(SharedString::from(group.cover.clone()))
        .flex_none()
        .w(u(44.))
        .h(u(62.))
        .rounded(u(6.))
        .bg(look.control)
        .missing(move |_, _| icon("film").size(u(20.)).text_color(muted));
    let rows: Vec<AnyElement> = group.episodes.iter().map(|one| saved_row(saved, group, one, cx)).collect();
    card(cx)
        .child(
            div().flex().items_center().gap(u(12.)).pb(u(4.)).child(cover).child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(div().truncate().strong_words().text_color(look.text).child(group.title.clone()))
                    .child(div().small_words().text_color(look.muted).child(line)),
            ),
        )
        .children(rows)
        .into_any_element()
}

fn rule_row(name: &'static str, title: &'static str, cx: &App) -> SettingRow {
    setting_row(name, title).switch(saved::rule(name, cx), move |on, _, cx| saved::set_rule(name, on, cx))
}

fn rules(cx: &App) -> AnyElement {
    let next = rule_row(own::SAVE_NEXT, "Save the next episode when I finish one", cx)
        .help("For shows saved here, while the PC can be reached.");
    let tidy = rule_row(own::SAVE_TIDY, "Remove episodes a day after I watch them", cx);
    div().pt(u(24.)).child(setting_group("Automatic").row(next).row(tidy)).into_any_element()
}

fn remove_watched(saved: &Saved) -> Option<AnyElement> {
    let (done, bytes) = saved.finished();
    if done.is_empty() {
        return None;
    }
    let count = count_of(done.len() as i64, "episode");
    let press = button("remove-watched", "Remove watched")
        .icon("trash")
        .name(format!("Remove {count} you watched from this device, {}", size(bytes)))
        .on_click(move |_, _, cx| saved::remove(&done, cx));
    Some(press.into_any_element())
}

impl Device {
    fn list(&self, cx: &App) -> AnyElement {
        let look = look::of(cx);
        let saved = self.saved.read(cx);
        if !saved.loaded() {
            return div().into_any_element();
        }
        if saved.is_empty() {
            return empty("save", "Nothing saved yet")
                .line(
                    "Choose Save to this device in an episode's menu to watch it with the PC off. Subtitles come too.",
                )
                .into_any_element();
        }
        let head = |words: &'static str| {
            div().pt(u(16.)).section_words().text_color(look.text).child(words).into_any_element()
        };
        let mut all = Vec::new();
        let savings = saved.savings();
        if !savings.is_empty() {
            all.push(head("Saving"));
            all.push(div().small_words().text_color(look.muted).child(KEEP_OPEN).into_any_element());
        }
        let some = !savings.is_empty();
        let rows = savings.into_iter().map(|(title, saving, place)| {
            let name = named(&title, saving.episode, saved.is_film(saving.anime_id));
            saving_row(name, saving, place, cx)
        });
        let rows: Vec<AnyElement> = rows.collect();
        all.extend(some.then(|| card(cx).children(rows).into_any_element()));
        if saved.count() > 0 {
            let groups = saved.groups();
            let bytes = groups.iter().flat_map(|group| &group.episodes).map(|one| one.bytes).sum();
            let about = div().small_words().text_color(look.muted).child(size(bytes));
            let title = div().flex().items_baseline().gap(u(12.)).child(head("Saved")).child(about);
            all.push(
                div()
                    .flex()
                    .flex_wrap()
                    .items_end()
                    .justify_between()
                    .gap(u(8.))
                    .child(title)
                    .children(remove_watched(saved))
                    .into_any_element(),
            );
            all.extend(groups.iter().map(|group| show_card(saved, group, cx)));
        }
        all.push(rules(cx));
        let inside = div().flex().flex_col().w_full().max_w(u(WIDE)).pb(u(24. + below(cx))).children(all);
        div()
            .id("device-list")
            .role(Role::List)
            .aria_label("On this device")
            .size_full()
            .overflow_y_scroll()
            .restrict_scroll_to_axis()
            .track_scroll(&self.scroll)
            .child(inside)
            .test_support()
            .into_any_element()
    }
}

impl Render for Device {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div().relative().size_full().child(self.list(cx)).child(self.glide.wheel())
    }
}

impl Downloads {
    pub(super) fn on_this_device(&self, cx: &App) -> bool {
        let some = |saved: &SavedHere| !saved.saved.is_empty();
        self.side.is_some()
            && self.wanted.unwrap_or_else(|| saved::cut_off(cx) && self.saved.as_ref().is_some_and(some))
    }

    pub(super) fn saved_changed(&mut self, cx: &mut Context<Self>) {
        let saved = saved::on_device(cx);
        if self.saved != saved {
            (self.saved, self.stale) = (saved, true);
        }
        cx.notify();
    }

    pub(super) fn save_rows(&mut self, rows: &[Row], title: &str, cx: &mut Context<Self>) {
        let left: Vec<(i64, Vec<i64>)> = self.scene(cx, |scene| {
            let number = |key: &String| key.trim().parse::<i64>().ok();
            let rows = to_save(rows, scene).into_iter();
            rows.map(|row| (row.anime_id, row.episodes.iter().filter_map(number).collect())).collect()
        });
        for (show, numbers) in left.into_iter().filter(|(show, _)| *show != 0) {
            saved::save(show, title, &numbers, cx);
        }
        self.rebuild(cx);
    }

    pub(super) fn turn_to(&mut self, here: bool, cx: &mut Context<Self>) {
        self.wanted = Some(here);
        if self.picked.on {
            self.stop_picking(cx);
        }
        cx.notify();
    }

    pub(super) fn sides(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        self.side.as_ref()?;
        let page = cx.weak_entity();
        let sides = segments("device-side", "Where the episodes are", self.on_this_device(cx))
            .part(false, on_the_pc())
            .part(true, "This device")
            .on_change(move |here, _, cx| {
                page.update(cx, |page, cx| page.turn_to(here, cx)).ok();
            });
        Some(div().flex_none().flex().pb(u(8.)).child(sides).into_any_element())
    }

    pub(super) fn device_page(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let space = Space::of(window);
        let (page, text) = (look::of(cx).page, look::of(cx).text);
        let title = div()
            .id("page-title")
            .role(Role::Heading)
            .aria_level(1)
            .aria_label("Downloads")
            .title_words()
            .text_color(text)
            .child("Downloads");
        let list = self.side.as_ref().map(|side| side.view.clone());
        let inside = div()
            .size_full()
            .pt(u(BAR + 8.))
            .pl(u(space.left()))
            .pr(u(space.class.side()))
            .flex()
            .flex_col()
            .child(div().h(u(56.)).flex_none().flex().items_center().child(title))
            .children(self.sides(cx))
            .child(div().flex_1().min_h_0().w_full().children(list));
        div()
            .id("downloads-page")
            .absolute()
            .inset_0()
            .bg(page)
            .track_focus(&self.focus)
            .child(inside)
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
    fn a_film_has_no_episode_number() {
        assert_eq!(named("Your Name", 1, true), "Your Name");
        assert_eq!(named("Show", 3, false), "Show · Episode 3");
    }
}
