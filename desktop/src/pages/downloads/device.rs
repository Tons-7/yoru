mod free;
mod pick;
mod ready;
mod rows;

use std::collections::BTreeSet;

use gpui::prelude::*;
use gpui::{
    AnyElement, App, Axis, ClickEvent, Context, Div, Entity, Global, Role, ScrollHandle, SharedString, Subscription,
    Window, div,
};
use gpui_kit::TestSupportExt as _;

pub use self::rows::{named, saving_row};
use super::Downloads;
use crate::actions::Picked;
use crate::frame::CloseTop;
use crate::here::{alone, on_the_pc};
use crate::look::{self, Words, u};
use crate::nav;
use crate::pages::settings::own;
use crate::parts::button::{button, icon_button};
use crate::parts::controls::{SettingRow, segments, setting_group, setting_row};
use crate::parts::empty::empty;
use crate::parts::glide::Glide;
use crate::parts::layers::{self, At};
use crate::parts::menu::Item;
use crate::parts::{BAR, NARROW, Space, below, on_phone};
use crate::rules::activity::size;
use crate::rules::downloads::{Row, Sort, Weight, sort_shelf, to_save};
use crate::state::fetching::ContinueWatching;
use crate::state::places::Place;
use crate::state::saved::{self, Group, Key, Saved};
use crate::state::store::{Watch, watch};
use crate::state::undo;
use crate::system::shell;

const WIDE: f32 = 860.;
const SORT: &str = "yoru.saved.sort";
const KEEP_OPEN: &str = if cfg!(target_os = "android") {
    "You can leave Yoru while it saves. It carries on where it stopped."
} else {
    "Keep Yoru open while it saves. It carries on where it stopped."
};
const NO_NETWORK_KIND: &str = "This device doesn't say which network it's on";

#[derive(Default)]
struct Unfolded(BTreeSet<i64>);

impl Global for Unfolded {}

const SIDE: &str = "side";
const HERE: &str = "here";
const THERE: &str = "there";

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
        let view = cx.new(|cx: &mut Context<Device>| Device {
            _heard: cx.observe(&saved, Device::saved_changed),
            saved,
            scroll: own,
            glide: wheel,
            resuming: watch(ContinueWatching, cx),
            sort: Sort::from_word(&own::get(SORT, cx)),
            open: cx.default_global::<Unfolded>().0.clone(),
            picked: Picked::default(),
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
    resuming: Watch<ContinueWatching>,
    sort: Sort,
    open: BTreeSet<i64>,
    picked: Picked<Key>,
    _heard: Subscription,
}

#[derive(Clone, Copy)]
struct How {
    linked: bool,
    narrow: bool,
}

fn card(cx: &App) -> Div {
    div().mt(u(12.)).px(u(12.)).py(u(8.)).rounded(u(12.)).bg(look::of(cx).card)
}

fn weight(group: &Group) -> Weight {
    Weight {
        recent: group.episodes.iter().map(|one| one.saved_at).max().unwrap_or_default(),
        size: group.episodes.iter().map(|one| one.bytes).sum(),
        name: group.title.clone(),
    }
}

fn rule_row(name: &'static str, title: &'static str, cx: &App) -> SettingRow {
    setting_row(name, title).switch(saved::rule(name, cx), move |on, _, cx| saved::set_rule(name, on, cx))
}

fn rules(cx: &App) -> AnyElement {
    let next = rule_row(own::SAVE_NEXT, "Save the next episode when I finish one", cx)
        .help("For shows saved here, while the PC can be reached.");
    let wifi = on_phone().then(|| {
        let unknown = shell::on_mobile().is_none().then(|| SharedString::from(NO_NETWORK_KIND));
        rule_row(own::SAVE_ON_WIFI, "Save only on Wi-Fi", cx).off(unknown)
    });
    let tidy = rule_row(own::SAVE_TIDY, "Remove episodes a day after I watch them", cx);
    let group = setting_group("Automatic").row(next).rows(wifi).row(tidy);
    let qualities = segments("quality", "Quality", saved::quality(cx))
        .part("", "Original")
        .part(saved::SMALLER, "720p, smaller")
        .on_change(|quality, _, cx| saved::set_quality(quality, cx));
    let quality = setting_row(own::SAVE_QUALITY, "Quality")
        .help("For episodes you save from now on. The PC makes the smaller copy.")
        .below(div().flex().child(qualities));
    let saving = setting_group("New copies").row(quality);
    div().pt(u(24.)).flex().flex_col().gap(u(24.)).child(saving).child(group).into_any_element()
}

fn browse() -> impl IntoElement {
    button("browse-shows", "Browse shows").main().on_click(|_, window, cx| {
        nav::open(Place::Browse(Default::default()), window, cx);
    })
}

impl Device {
    fn saved_changed(&mut self, saved: Entity<Saved>, cx: &mut Context<Self>) {
        let here: BTreeSet<Key> =
            saved.read(cx).groups().iter().flat_map(|group| &group.episodes).map(|one| one.key()).collect();
        self.picked.keep_only(|key| here.contains(key));
        if here.is_empty() {
            self.picked.stop();
        }
        cx.notify();
    }

    fn fold(&mut self, show: i64, cx: &mut Context<Self>) {
        if !self.open.remove(&show) {
            self.open.insert(show);
        }
        cx.default_global::<Unfolded>().0 = self.open.clone();
        cx.notify();
    }

    fn set_sort(&mut self, sort: Sort, cx: &mut Context<Self>) {
        self.sort = sort;
        if let Err(words) = own::set(SORT, sort.word(), cx) {
            undo::warn(words, None, cx);
        }
        cx.notify();
    }

    fn sort_menu(&self, at: At, window: &mut Window, cx: &mut Context<Self>) {
        let device = cx.weak_entity();
        let one = |sort: Sort| {
            let device = device.clone();
            Item::run(sort.label(), move |_, cx| {
                device.update(cx, |device, cx| device.set_sort(sort, cx)).ok();
            })
            .ticked(sort == self.sort)
        };
        layers::menu("Sort by", Sort::ALL.into_iter().map(one).collect(), at, window, cx);
    }

    fn sorts(&self, narrow: bool, cx: &Context<Self>) -> AnyElement {
        if narrow {
            return icon_button("sort-saved", "arrow-up-down", format!("Sort by {}", self.sort.label()))
                .opens(false)
                .on_click(cx.listener(|device, event: &ClickEvent, window, cx| {
                    device.sort_menu(At::Point(event.position()), window, cx);
                }))
                .into_any_element();
        }
        let device = cx.weak_entity();
        Sort::ALL
            .into_iter()
            .fold(segments("sort-saved", "Sort by", self.sort), |all, sort| all.part(sort, sort.label()))
            .on_change(move |sort, _, cx| {
                device.update(cx, |device, cx| device.set_sort(sort, cx)).ok();
            })
            .into_any_element()
    }

    fn tools(&self, groups: &[Group], narrow: bool, cx: &Context<Self>) -> AnyElement {
        let look = look::of(cx);
        let bytes: i64 = groups.iter().flat_map(|group| &group.episodes).map(|one| one.bytes).sum();
        let sorts = (groups.len() > 1).then(|| self.sorts(narrow, cx));
        let on = self.picked.on;
        let tool = |id: &'static str, sign: &'static str, words: &'static str| {
            if narrow { icon_button(id, sign, words) } else { button(id, words).icon(sign) }
        };
        let free = tool("free-up-here", "hard-drive", "Free up space");
        let select = tool("select-saved", "square-check", "Select").on(on);
        let select = if narrow { select.usual() } else { select };
        div()
            .pt(u(16.))
            .flex()
            .items_center()
            .gap(u(8.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_baseline()
                    .gap(u(12.))
                    .child(div().flex_none().section_words().text_color(look.text).child("Saved"))
                    .child(div().min_w_0().truncate().small_words().text_color(look.muted).child(size(bytes))),
            )
            .children(sorts)
            .child(free.on_click(cx.listener(|device, _, window, cx| free::open(&device.saved, window, cx))))
            .child(select.on_click(cx.listener(move |device, _, _, cx| {
                if on {
                    return device.stop_picking(cx);
                }
                device.picked.start(None);
                cx.notify();
            })))
            .into_any_element()
    }

    fn inside(&self, window: &Window, cx: &Context<Self>) -> Vec<AnyElement> {
        let look = look::of(cx);
        let saved = self.saved.read(cx);
        let space = Space::of(window);
        let (narrow, linked) = (space.content < NARROW, !saved::cut_off(cx));
        if saved.is_empty() {
            let nothing = empty("save", "Nothing saved yet")
                .line("Save episodes to watch them with the PC off. Choose Save to this device in an episode's menu.");
            let nothing = if linked { nothing.button(browse()) } else { nothing };
            return std::iter::once(nothing.into_any_element()).chain(self.ready(cx)).chain([rules(cx)]).collect();
        }
        let more = saved::takes_more(cx);
        let mut all = Vec::new();
        let savings = saved.savings();
        if !savings.is_empty() {
            let rows = savings.into_iter().map(|(title, saving, place)| {
                let name = named(&title, saving.episode, saved.is_film(saving.anime_id));
                saving_row(name, saving, place, cx)
            });
            let rows: Vec<AnyElement> = rows.collect();
            all.push(div().pt(u(16.)).section_words().text_color(look.text).child("Saving").into_any_element());
            if more {
                all.push(div().small_words().text_color(look.muted).child(KEEP_OPEN).into_any_element());
            }
            all.push(card(cx).children(rows).into_any_element());
        }
        let groups = sort_shelf(saved.groups(), self.sort, weight);
        if !groups.is_empty() {
            all.push(self.tools(&groups, narrow, cx));
            all.extend(groups.iter().map(|group| self.show_card(group, How { linked, narrow }, cx)));
        }
        if !self.picked.on && more {
            all.extend(self.ready(cx));
            all.push(rules(cx));
        }
        all
    }

    fn list(&self, window: &Window, cx: &Context<Self>) -> AnyElement {
        if !self.saved.read(cx).loaded() {
            return div().into_any_element();
        }
        let under = if self.picked.on { pick::ROOM } else { 24. + below(cx) };
        let inside = div().flex().flex_col().w_full().max_w(u(WIDE)).pb(u(under)).children(self.inside(window, cx));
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
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let bar = self.picking_bar(window, cx);
        div().relative().size_full().child(self.list(window, cx)).child(self.glide.wheel()).children(bar)
    }
}

impl Downloads {
    pub(super) fn on_this_device(&self, cx: &App) -> bool {
        let some = self.saved.as_ref().is_some_and(|saved| !saved.saved.is_empty());
        self.side.is_some()
            && (!alone() || some)
            && self.wanted.unwrap_or_else(|| some && (!alone() || saved::cut_off(cx)))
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
        let here = self.on_this_device(cx);
        self.wanted.get_or_insert(here);
        for (show, numbers) in left.into_iter().filter(|(show, _)| *show != 0) {
            saved::save(show, title, &numbers, cx);
        }
        self.rebuild(cx);
    }

    fn stop_picking_here(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(view) = self.side.as_ref().map(|side| side.view.clone()) else { return false };
        let picking = view.read(cx).is_picking();
        if picking {
            view.update(cx, |device, cx| device.stop_picking(cx));
        }
        picking
    }

    pub(super) fn turn_to(&mut self, here: bool, cx: &mut Context<Self>) {
        self.wanted = Some(here);
        self.spot.keep(SIDE, if here { HERE } else { THERE }, cx);
        if self.picked.on {
            self.stop_picking(cx);
        }
        self.stop_picking_here(cx);
        cx.notify();
    }

    pub(super) fn forget_side(&self, cx: &mut Context<Self>) {
        self.spot.keep(SIDE, "", cx);
    }

    pub(super) fn side_kept(&self, cx: &mut Context<Self>) -> Option<bool> {
        match self.spot.note(SIDE, cx).as_str() {
            HERE => Some(true),
            THERE => Some(false),
            _ => None,
        }
    }

    pub(super) fn sides(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        self.side.as_ref()?;
        if alone() && !self.saved.as_ref().is_some_and(|saved| !saved.saved.is_empty()) {
            return None;
        }
        let page = cx.weak_entity();
        let sides = segments("device-side", "Where the episodes are", self.on_this_device(cx))
            .part(false, on_the_pc())
            .part(true, if alone() { "From the PC" } else { "This device" })
            .on_change(move |here, _, cx| {
                page.update(cx, |page, cx| page.turn_to(here, cx)).ok();
            });
        Some(div().flex_none().flex().pb(u(8.)).child(sides).into_any_element())
    }

    pub(super) fn device_page(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let space = Space::of(window);
        let text = look::of(cx).text;
        let title = div()
            .id("page-title")
            .role(Role::Heading)
            .aria_level(1)
            .aria_label("Downloads")
            .title_words()
            .text_color(text)
            .child("Downloads");
        let list = self.side.as_ref().map(|side| side.view.clone());
        let sides = self.sides(cx);
        let inside = div()
            .size_full()
            .pt(u(BAR + 8.))
            .pl(u(space.left()))
            .pr(u(space.class.side()))
            .flex()
            .flex_col()
            .child(
                div()
                    .relative()
                    .flex_none()
                    .children(list.as_ref().map(|list| list.read(cx).glide.wheel_of(Some(list.entity_id()))))
                    .child(div().h(u(56.)).flex().items_center().child(title))
                    .children(sides),
            )
            .child(div().flex_1().min_h_0().w_full().children(list));
        div()
            .id("downloads-page")
            .absolute()
            .inset_0()
            .track_focus(&self.focus)
            .on_action(cx.listener(|page, _: &CloseTop, _, cx| {
                if !page.stop_picking_here(cx) {
                    cx.propagate();
                }
            }))
            .child(inside)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::saved::Stored;

    #[test]
    fn saved_shows_are_sorted_like_the_rest_of_the_page() {
        let group = |show, title: &str, episodes: &[(i64, i64)]| Group {
            show,
            title: title.into(),
            cover: String::new(),
            episodes: episodes
                .iter()
                .map(|(saved_at, bytes)| Stored { show, saved_at: *saved_at, bytes: *bytes, ..Stored::default() })
                .collect(),
        };
        let order = |sort| {
            let groups =
                vec![group(1, "Bee", &[(10, 5), (40, 5)]), group(2, "Ant", &[(30, 90)]), group(3, "Cow", &[(50, 1)])];
            sort_shelf(groups, sort, weight).iter().map(|group| group.show).collect::<Vec<_>>()
        };
        assert_eq!(order(Sort::Recent), [3, 1, 2]);
        assert_eq!(order(Sort::Size), [2, 1, 3]);
        assert_eq!(order(Sort::Name), [2, 1, 3]);
    }
}
