use std::cell::Cell;
use std::rc::Rc;

use gpui::prelude::*;
use gpui::{
    AnyElement, App, Bounds, Context, FocusHandle, Focusable, KeyDownEvent, Pixels, Role, SharedString, WeakEntity,
    Window, canvas, deferred, div,
};
use gpui_kit::TestSupportExt as _;
use gpui_kit::base::input::{Escape, MoveDown};

use super::feed::View;
use super::ground::{FEW, LINE, MOST, Said, many, picked, title};
use super::{Browse, HIDE, recent};
use crate::actions::clock;
use crate::look::{self, Words, u};
use crate::pages::settings::own;
use crate::parts::button::{button, icon_button};
use crate::parts::card::Tone;
use crate::parts::controls::{Choice, Pill, field, notice, pill, select};
use crate::parts::layers::{self, At};
use crate::parts::menu::Item;
use crate::parts::{Space, TARGET, icon, ring, ring_inside};
use crate::rules::search::{Filter, JAPANESE_ORDER, Query, SORTS, TOO_SHORT, link_in, sort_choices, too_short};
use crate::state::{store, undo};

const TOP: f32 = 48.;
const FIELD: f32 = 640.;
const UNDER_FIELD: f32 = TOP + 4.;
const MORE_WIDTH: f32 = 360.;
const COUNT_FROM: f32 = 700.;
const QUICK: [&str; 5] = ["This season", "Next season", "Trending", "Highest rated", "Films"];
const COVERS: [(&str, &str); 3] = [("small", "Small"), ("medium", "Medium"), ("large", "Large")];

pub type Place = Rc<Cell<Bounds<Pixels>>>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Room {
    Small,
    Slim,
    Middle,
    Wide,
}

fn stops_of(filter: Filter, query: &Query) -> usize {
    1 + usize::from(!picked(filter, query).is_empty())
}

impl Room {
    pub fn of(space: Space) -> Self {
        match space.content {
            wide if wide >= 1480. => Self::Wide,
            wide if wide >= 1120. => Self::Middle,
            wide if wide >= 920. => Self::Slim,
            _ => Self::Small,
        }
    }

    fn line(self) -> &'static [Filter] {
        match self {
            Self::Wide => &LINE,
            Self::Middle => &MOST,
            Self::Slim => &FEW,
            Self::Small => &[],
        }
    }

    fn rest(self) -> Vec<Filter> {
        LINE.into_iter().filter(|filter| !self.line().contains(filter)).collect()
    }

    fn shown(self, queries: &[&Query]) -> Vec<Filter> {
        let set = |filter: &Filter| queries.iter().any(|query| !picked(*filter, query).is_empty());
        LINE.into_iter().filter(|filter| self.line().contains(filter) || set(filter)).collect()
    }

    pub fn stops_before(self, filter: Filter, query: &Query) -> usize {
        let line = self.shown(&[query]);
        let pills: usize = line.iter().take_while(|own| **own != filter).map(|own| stops_of(*own, query)).sum();
        usize::from(self != Self::Wide) + usize::from(self == Self::Small) + pills
    }

    pub fn stops_before_sort(self, query: &Query) -> usize {
        let pills: usize = self.shown(&[query]).iter().map(|own| stops_of(*own, query)).sum();
        2 * usize::from(self != Self::Wide) + pills + usize::from(query.filtered())
    }
}

pub fn count_fits(space: Space) -> bool {
    space.content >= COUNT_FROM
}

fn is_quick(words: &str, query: &Query) -> bool {
    quick_query(words) == query.with_text("").on_page(0)
}

fn offers_quick(typed: &str, query: &Query) -> bool {
    let plain = || *query == Query::default() || QUICK.iter().any(|words| is_quick(words, query));
    typed.trim().is_empty() && plain()
}

fn offers_recent(typed: &str, shut: bool, seen: f32) -> bool {
    typed.trim().is_empty() && !shut && seen < TOP
}

pub fn measured(place: &Place) -> impl IntoElement + use<> {
    let place = place.clone();
    canvas(move |bounds, _, _| place.set(bounds), |_, _, _, _| {}).absolute().inset_0()
}

fn quick_query(words: &str) -> Query {
    let clock = clock();
    let season = |name: crate::server::browse::SeasonName| {
        let mut query = Query::default();
        (query.wanted.season, query.wanted.year) = (name.season, name.year);
        query
    };
    match words {
        "This season" => season(clock.season()),
        "Next season" => season(clock.next_season()),
        "Trending" => Query::sorted("trending"),
        "Highest rated" => Query::sorted("score"),
        _ => Query::default().toggled(Filter::Formats, "MOVIE"),
    }
}

impl Browse {
    fn pill_of(&self, filter: Filter, page: &WeakEntity<Self>, cx: &App) -> Pill {
        let query = self.query_now();
        let shown = pill(title(filter).to_lowercase(), title(filter)).picked(picked(filter, query));
        let shown = if many(filter) { shown.many() } else { shown };
        let typed = page.clone();
        let (retry, change) = (page.clone(), page.clone());
        let (shown, said) = if filter == Filter::Studio {
            let (studios, said) = self.ground.studios(cx);
            let items: Vec<Choice> = studios.iter().map(|studio| Choice::same(studio.name.clone())).collect();
            let shown = shown.choices(items).search_words("Search studios…").nothing("No studio by that name");
            let ask = move |words: SharedString, _: &mut Window, cx: &mut App| {
                typed.update(cx, |page, cx| page.ground.ask_studios(&words, cx)).ok();
            };
            (shown.on_typed(ask), said)
        } else {
            (shown.choices(self.ground.list(filter)), self.ground.said(filter, cx))
        };
        let shown = match filter {
            Filter::Tags => shown.popular(self.ground.popular()).search_words(self.ground.tags_hint()),
            _ => shown,
        };
        let shown = match said {
            Said::Ready => shown,
            Said::Words(words) => shown.say(words),
            Said::Failed(words) => shown.failed(words, move |_, cx| {
                retry
                    .update(cx, |page, cx| match filter {
                        Filter::Studio => page.ground.studios_again(cx),
                        _ => page.ground.again(cx),
                    })
                    .ok();
            }),
        };
        shown.on_change(move |values, window, cx| {
            change.update(cx, |page, cx| page.filter(filter, &values, window, cx)).ok();
        })
    }

    pub(super) fn top_line(&self, room: Room, window: &Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let ink = look::of(cx).text;
        let picking = self.luck.busy().cloned();
        let title = div()
            .id("page-title")
            .role(Role::Heading)
            .aria_level(1)
            .aria_label("Browse")
            .flex_none()
            .h(u(TOP))
            .pr(u(8.))
            .flex()
            .items_center()
            .title_words()
            .text_color(ink)
            .child("Browse");
        let surprise = button("surprise", picking.clone().unwrap_or("Surprise me".into()))
            .icon("shuffle")
            .busy(picking.is_some())
            .tip("A random anime that matches your filters")
            .on_click(cx.listener(|page, _, window, cx| page.surprise(window, cx)));
        let quick = (room == Room::Wide && offers_quick(&self.typed, self.query_now())).then(|| self.quick(cx));
        let search = self.search(window, cx);
        let under = self.under_field(cx);
        let aside = || div().tab_group().tab_index(1).flex_none().h(u(TOP)).flex().items_center();
        div()
            .w_full()
            .flex()
            .items_start()
            .gap(u(16.))
            .child(title)
            .child(
                div()
                    .tab_group()
                    .tab_index(0)
                    .flex_1()
                    .min_w_0()
                    .max_w(u(FIELD))
                    .flex()
                    .flex_col()
                    .gap(u(8.))
                    .child(search)
                    .children(under),
            )
            .children(quick.map(|quick| aside().child(quick)))
            .child(aside().ml_auto().child(surprise))
    }

    fn search(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let page = cx.weak_entity();
        let words = field("browse-search", &self.words, "Search anime").search().tall().on_clear(move |window, cx| {
            page.update(cx, |page, cx| page.search_now(window, cx)).ok();
        });
        let recent = self.recents_open(window, cx).then(|| self.recent(recent::list(cx), cx));
        div()
            .id("search")
            .role(Role::Search)
            .aria_label("Search anime")
            .relative()
            .capture_any_mouse_down(cx.listener(|page, _, _, cx| {
                page.shut = false;
                cx.notify();
            }))
            .capture_action(cx.listener(|page, _: &MoveDown, window, cx| page.down_from_field(window, cx)))
            .capture_action(cx.listener(|page, _: &Escape, window, cx| page.escape_from_field(window, cx)))
            .child(words)
            .children(recent)
    }

    fn field_focused(&self, window: &Window, cx: &App) -> bool {
        self.words.read(cx).presentation().focus_handle().is_focused(window)
    }

    fn recents_open(&self, window: &Window, cx: &App) -> bool {
        let inside = self.field_focused(window, cx) || self.recent_panel.contains_focused(window, cx);
        inside && offers_recent(&self.typed, self.shut, self.seen(window)) && !recent::list(cx).is_empty()
    }

    pub(super) fn left_field(&mut self, window: &Window, cx: &mut Context<Self>) {
        if !self.field_focused(window, cx) && !layers::any(window, cx) {
            self.shut = false;
        }
        cx.notify();
    }

    fn escape_from_field(&mut self, window: &Window, cx: &mut Context<Self>) {
        if self.field_focused(window, cx) && self.recents_open(window, cx) {
            self.shut = true;
            cx.stop_propagation();
            cx.notify();
        }
    }

    fn down_from_field(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.field_focused(window, cx) {
            return;
        }
        let waiting = offers_recent(&self.typed, false, self.seen(window)) && !recent::list(cx).is_empty();
        if self.recents_open(window, cx) {
            self.recent_focus[0].clone().focus(window, cx);
        } else if waiting {
            self.shut = false;
        } else if !self.view.faces.is_empty() {
            self.at = 0;
            self.grid_focus.clone().focus(window, cx);
            self.bring(window, cx);
        } else {
            return;
        }
        cx.stop_propagation();
        cx.notify();
    }

    fn under_field(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let look = look::of(cx).clone();
        let mut under = Vec::new();
        if let Some(link) = link_in(&self.typed) {
            let ring = ring_inside(&look);
            let busy = self.link.busy().cloned();
            let words = busy.unwrap_or(link.words().into());
            let row = div()
                .id("open-link")
                .role(Role::Button)
                .aria_label(words.clone())
                .tab_index(0)
                .h(u(TARGET))
                .px(u(12.))
                .flex()
                .items_center()
                .gap(u(8.))
                .rounded(u(10.))
                .cursor_pointer()
                .hover(move |row| row.bg(look.hover_row))
                .focus_visible(move |row| row.shadow(ring))
                .label_words()
                .text_color(look.accent_text)
                .on_click(cx.listener(|page, _, window, cx| {
                    let typed = page.typed.clone();
                    page.follow(&typed, window, cx);
                }))
                .child(icon("link").size(u(18.)).text_color(look.accent_text))
                .child(div().flex_1().min_w_0().truncate().child(words))
                .child(icon("chevron-right").size(u(18.)).text_color(look.muted))
                .test_support();
            under.push(row.into_any_element());
        } else if too_short(&self.typed) {
            let words = div()
                .id("too-short")
                .role(Role::Status)
                .aria_label(TOO_SHORT)
                .h(u(28.))
                .px(u(4.))
                .small_words()
                .text_color(look.muted)
                .child(TOO_SHORT);
            under.push(words.into_any_element());
        } else if let Some(words) = self.link.busy() {
            under.push(notice("link-busy", Tone::Plain, words.clone()).into_any_element());
        }
        under
    }

    pub(super) fn troubles(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut told_all = Vec::new();
        if let Some(words) = self.link.failed().cloned() {
            let again = cx.listener(|page, _, window, cx| {
                let link = page.linked.clone();
                page.follow(&link, window, cx);
            });
            let retry = button("link-again", "Try again").on_click(again);
            let told = notice("link-failed", Tone::Bad, words).button(retry);
            told_all.push(told.into_any_element());
        }
        if let Some(words) = self.luck.failed().cloned() {
            let again = cx.listener(|page, _, window, cx| page.surprise(window, cx));
            let told = notice("no-luck", Tone::Bad, words).button(button("luck-again", "Try again").on_click(again));
            told_all.push(told.into_any_element());
        }
        told_all
    }

    fn pick_quick(&mut self, words: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.search_now(window, cx);
        self.go(quick_query(words), Some(1), window, cx);
    }

    fn quick(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let query = self.query_now();
        let one = |words: &'static str| {
            let on = is_quick(words, query);
            let name = if on { format!("{words}, chosen") } else { words.to_string() };
            button(SharedString::from(words.to_lowercase().replace(' ', "-")), words)
                .plain()
                .on(on)
                .name(name)
                .on_click(cx.listener(move |page, _, window, cx| page.pick_quick(words, window, cx)))
        };
        let buttons: Vec<_> = QUICK.into_iter().map(one).collect();
        div().id("quick-picks").role(Role::Group).aria_label("Quick picks").flex().items_center().children(buttons)
    }

    fn quick_items(&self, cx: &mut Context<Self>) -> Vec<Item> {
        let (own, query) = (cx.weak_entity(), self.query_now());
        let one = |words: &'static str| {
            let own = own.clone();
            let pick = move |window: &mut Window, cx: &mut App| {
                own.update(cx, |page, cx| page.pick_quick(words, window, cx)).ok();
            };
            Item::run(words, pick).ticked(is_quick(words, query))
        };
        QUICK.into_iter().map(one).collect()
    }

    fn quick_menu(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let at = self.quick_at.clone();
        let place = measured(&at);
        let open = cx.listener(move |page, _, window, cx| {
            let filtered = page.query_now().filtered();
            let title = if filtered { "Quick picks, instead of your filters" } else { "Quick picks" };
            let items = page.quick_items(cx);
            layers::menu(title, items, At::Under(at.get()), window, cx);
        });
        let quick = button("quick-picks", "Quick picks").icon("zap").after("chevron-down").plain().pill();
        div().relative().flex_none().child(place).child(quick.opens(false).on_click(open))
    }

    fn recent(&self, recent: Vec<String>, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let look = look::of(cx).clone();
        let several = recent.len() > 1;
        let over = if look.plain || look.hover_row != look.float { look.hover_row } else { look.control };
        let one = |(at, text): (usize, String)| {
            let (picked, gone) = (text.clone(), text.clone());
            let (again, forget) = (format!("Search {text} again"), format!("Forget {text}"));
            let ring = ring_inside(&look);
            let focus = &self.recent_focus[at.min(self.recent_focus.len() - 1)];
            div()
                .id(("recent", at))
                .flex()
                .items_center()
                .h(u(TARGET))
                .rounded(u(8.))
                .hover(move |row| row.bg(over))
                .child(
                    div()
                        .id("again")
                        .role(Role::Button)
                        .aria_label(SharedString::from(again))
                        .track_focus(focus)
                        .flex_1()
                        .min_w_0()
                        .h_full()
                        .px(u(12.))
                        .flex()
                        .items_center()
                        .gap(u(12.))
                        .rounded(u(8.))
                        .cursor_pointer()
                        .focus_visible(move |it| it.shadow(ring))
                        .label_words()
                        .text_color(look.text)
                        .on_click(cx.listener(move |page, _, window, cx| page.search_for(&picked, window, cx)))
                        .child(icon("clock").size(u(16.)).text_color(look.quiet))
                        .child(div().flex_1().min_w_0().truncate().child(SharedString::from(text)))
                        .test_support(),
                )
                .child(icon_button("forget", "x", forget).on_click(cx.listener(move |page, _, window, cx| {
                    recent::drop_one(&gone, cx);
                    page.after_forgetting(window, cx);
                })))
        };
        let rows: Vec<_> = recent.into_iter().enumerate().map(one).collect();
        let clear = several.then(|| {
            button("clear-recent", "Clear").plain().name("Clear all recent searches").on_click(cx.listener(
                |page, _, window, cx| {
                    recent::drop_all(cx);
                    page.after_forgetting(window, cx);
                },
            ))
        });
        let head = div()
            .h(u(TARGET))
            .pl(u(12.))
            .flex()
            .items_center()
            .justify_between()
            .child(div().small_words().text_color(look.muted).child("Recent searches"))
            .children(clear);
        let panel = div()
            .id("recent-searches")
            .role(Role::Group)
            .aria_label("Recent searches")
            .track_focus(&self.recent_panel)
            .on_key_down(cx.listener(Self::recent_key))
            .block_mouse_except_scroll()
            .p(u(6.))
            .flex()
            .flex_col()
            .rounded(u(12.))
            .bg(look.float)
            .border_1()
            .border_color(look.line)
            .shadow(look.floating())
            .child(head)
            .children(rows);
        let grouped = div().tab_group().child(div().tab_group().child(panel));
        deferred(div().absolute().left_0().top(u(UNDER_FIELD)).w_full().tab_group().child(grouped))
    }

    fn after_forgetting(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.words.update(cx, |words, cx| words.focus(window, cx));
        cx.notify();
    }

    fn recent_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if event.keystroke.modifiers.modified() {
            return;
        }
        let count = recent::list(cx).len().min(self.recent_focus.len());
        let at = self.recent_focus.iter().position(|focus| focus.is_focused(window));
        let to = match (event.keystroke.key.as_str(), at) {
            ("down" | "right", Some(at)) if at + 1 < count => &self.recent_focus[at + 1],
            ("up" | "left", Some(at)) if at > 0 => &self.recent_focus[at - 1],
            ("escape", _) => {
                self.shut = true;
                return self.focus_field(window, cx);
            }
            ("up", _) | ("left", Some(_)) => return self.focus_field(window, cx),
            ("down", _) if !self.view.faces.is_empty() => &self.grid_focus,
            _ => return,
        };
        to.clone().focus(window, cx);
        cx.stop_propagation();
        cx.notify();
    }

    pub(super) fn focus_field(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        cx.stop_propagation();
        self.words.update(cx, |words, cx| words.focus(window, cx));
        cx.notify();
    }

    fn more(&self, room: Room, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let at = self.more_at.clone();
        let place = measured(&at);
        let name = if room == Room::Small { "Filters" } else { "More filters" };
        let open = cx.listener(move |_, _, window, cx| {
            let own = cx.entity();
            let panel = cx.new(|cx| MoreFilters::new(own, room.rest(), cx));
            layers::panel(name, panel, At::Under(at.get()), MORE_WIDTH, window, cx);
        });
        let more = if room == Room::Small {
            button("more-filters", "Filters").icon("list-filter")
        } else {
            button("more-filters", "More").plain()
        };
        let more = more.after("chevron-down").pill().name(name).opens(false).on_click(open);
        div().relative().flex_none().child(place).child(more)
    }

    pub(super) fn count(&self, view: &View, cx: &App) -> Option<AnyElement> {
        if super::feed::searching(self.query_now()) {
            return None;
        }
        let count = view.count.clone().unwrap_or_default();
        let line = div()
            .id("count")
            .role(Role::Status)
            .aria_label(count.clone())
            .min_h(u(18.))
            .whitespace_nowrap()
            .small_words()
            .text_color(look::of(cx).muted)
            .child(count)
            .test_support();
        Some(line.into_any_element())
    }

    pub(super) fn filter_line(&self, view: &View, space: Space, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let page = cx.weak_entity();
        let room = Room::of(space);
        let query = self.query_now();
        let shown = room.shown(&[&self.query, query]);
        let pills: Vec<Pill> = shown.iter().map(|filter| self.pill_of(*filter, &page, cx)).collect();
        let quick = (room != Room::Wide).then(|| self.quick_menu(cx));
        let more = (room != Room::Wide).then(|| self.more(room, cx));
        let (lead, more) = if room == Room::Small { (more, None) } else { (None, more) };
        let clear = query.filtered().then(|| {
            button("clear-filters", "Clear filters").plain().on_click(cx.listener(|page, _, window, cx| {
                page.clear_filters(window, cx);
            }))
        });
        let searching = super::feed::searching(query);
        let value = match query.wanted.sort.as_str() {
            "" if !searching => SORTS[0].0,
            sort => sort,
        };
        let sorts: Vec<Choice> = sort_choices(self.ground.sorts(), searching)
            .into_iter()
            .map(|(value, label)| Choice::new(value, label))
            .collect();
        let sort = select("sort", "Sort", value.to_string(), sorts)
            .icon("arrow-up-down")
            .round()
            .on_change(cx.processor(move |page, value: SharedString, window, cx| page.sort(&value, window, cx)));
        let count = if count_fits(space) { self.count(view, cx) } else { None };
        let view_at = self.view_at.clone();
        let tools = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(u(4.))
            .children(count.map(|count| div().min_w(u(80.)).pr(u(8.)).flex().justify_end().child(count)))
            .child(sort)
            .child(div().relative().flex_none().mr(u(-12.)).child(measured(&view_at)).child(
                icon_button("view", "ellipsis", "View").opens(false).on_click(cx.listener(
                    move |page, _, window, cx| {
                        let items = page.view_items(cx);
                        layers::menu("View", items, At::UnderRight(view_at.get()), window, cx);
                    },
                )),
            ));
        div()
            .id("filters")
            .role(Role::Group)
            .aria_label("Filters")
            .track_focus(&self.tools_focus)
            .py(u(4.))
            .flex()
            .items_start()
            .gap(u(4.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_x(u(8.))
                    .children(quick)
                    .children(lead)
                    .children(pills)
                    .children(more)
                    .children(clear),
            )
            .child(tools)
    }

    fn view_items(&self, cx: &App) -> Vec<Item> {
        let size = own::get(own::COVERS, cx);
        let size = COVERS.iter().map(|(value, _)| *value).find(|value| *value == size).unwrap_or("medium");
        let sizes = COVERS.map(|(value, label)| {
            Item::run(label, move |_, cx| keep_own(own::COVERS, value, cx)).ticked(value == size)
        });
        let hides = own::get(HIDE, cx) == "true";
        vec![
            Item::more("Cover size", sizes.into()).icon("grid-2x2"),
            Item::run("Hide shows on my list", move |_, cx| {
                keep_own(HIDE, if hides { "" } else { "true" }, cx);
            })
            .icon("eye-off")
            .note("Not while you search")
            .ticked(hides),
        ]
    }

    pub(super) fn notes(&self, view: &View, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut notes = Vec::new();
        if let Some(words) = view.old {
            let told = notice("not-refreshed", Tone::Wait, words)
                .button(button("refresh", "Try again").on_click(cx.listener(|page, _, _, cx| page.try_again(cx))));
            notes.push(told.into_any_element());
        }
        if view.saved_only {
            let told = notice("saved-only", Tone::Wait, "Couldn't search AniList. Showing what Yoru has saved.")
                .button(button("ask-again", "Try again").on_click(cx.listener(|page, _, _, cx| page.try_again(cx))));
            notes.push(told.into_any_element());
        }
        if view.first_page > 1 {
            let from = format!("This list starts at page {}.", view.first_page);
            let start = cx.listener(|page, _, window, cx| {
                let query = page.query_now().on_page(0);
                page.go(query, Some(1), window, cx);
            });
            let first = button("first-page", "Show from the start").on_click(start);
            let told = notice("later-page", Tone::Plain, from).button(first);
            notes.push(told.into_any_element());
        }
        if view.japanese {
            notes.push(notice("japanese-order", Tone::Plain, JAPANESE_ORDER).into_any_element());
        }
        if view.hidden > 0 {
            let words = match view.hidden {
                1 => "1 show on your list is hidden.".to_string(),
                hidden => format!("{hidden} shows on your list are hidden."),
            };
            let told = notice("hidden-shows", Tone::Plain, words)
                .icon("eye-off")
                .button(button("show-hidden", "Show them").on_click(|_, _, cx| keep_own(HIDE, "", cx)));
            notes.push(told.into_any_element());
        }
        let grouped = view.blocks.iter().any(|it| !it.title.is_empty());
        if view.alerts_off && grouped && view.faces.iter().any(super::faces::Face::waits) {
            let on = cx.listener(|page, _, _, cx| page.feed.update(cx, |feed, cx| feed.turn_alerts_on(cx)));
            let told = notice("alerts-off", Tone::Plain, "Alerts are off for every show, so you can't set one here.")
                .icon("bell-off")
                .button(button("alerts-on", "Turn alerts on").on_click(on));
            notes.push(told.into_any_element());
        }
        notes
    }

    pub(super) fn try_again(&mut self, cx: &mut Context<Self>) {
        if matches!(store::here(cx).read(cx).reach(), crate::server::live::Reach::Away) {
            store::try_again(cx);
        }
        self.feed.update(cx, |feed, cx| feed.again(cx));
    }

    pub(super) fn chips(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let look = look::of(cx).clone();
        let one = |(at, chip): (usize, crate::rules::search::Chip)| {
            let ring = ring(&look);
            let over = look.accent.opacity(0.28);
            let ink = if look.plain { look.on_accent } else { look.accent_text };
            div()
                .id(("chip", at))
                .group("chip")
                .role(Role::Button)
                .aria_label(SharedString::from(format!("Remove {}", chip.label)))
                .tab_index(0)
                .h(u(TARGET))
                .flex()
                .items_center()
                .rounded_full()
                .cursor_pointer()
                .focus_visible(move |it| it.shadow(ring))
                .on_click(cx.listener(move |page, _, window, cx| {
                    let query = page.query_now().toggled(chip.filter, &chip.value);
                    page.go(query, Some(1), window, cx);
                }))
                .child(
                    div()
                        .h(u(36.))
                        .pl(u(14.))
                        .pr(u(10.))
                        .flex()
                        .items_center()
                        .gap(u(8.))
                        .rounded_full()
                        .bg(if look.plain { look.accent } else { look.tint_strong })
                        .when(!look.plain, |it| it.group_hover("chip", move |it| it.bg(over)))
                        .label_words()
                        .text_color(ink)
                        .child(SharedString::from(chip.label.clone()))
                        .child(icon("x").size(u(16.)).text_color(ink)),
                )
                .test_support()
                .into_any_element()
        };
        self.query_now().chips().into_iter().enumerate().map(one).collect()
    }
}

pub fn keep_own(key: &str, value: &str, cx: &mut App) {
    if let Err(words) = own::set(key, value, cx) {
        undo::warn(words, None, cx);
    }
}

struct MoreFilters {
    page: gpui::Entity<Browse>,
    rest: Vec<Filter>,
    focus: FocusHandle,
}

impl MoreFilters {
    fn new(page: gpui::Entity<Browse>, rest: Vec<Filter>, cx: &mut Context<Self>) -> Self {
        cx.observe(&page, |_, _, cx| cx.notify()).detach();
        Self { page, rest, focus: cx.focus_handle() }
    }
}

impl Focusable for MoreFilters {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for MoreFilters {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = look::of(cx).clone();
        let own = self.page.downgrade();
        let page = self.page.read(cx);
        let one = |filter: &Filter| {
            div()
                .min_h(u(52.))
                .flex()
                .items_center()
                .justify_between()
                .gap(u(12.))
                .child(div().flex_none().body_words().text_color(look.body).child(title(*filter)))
                .child(div().min_w_0().child(page.pill_of(*filter, &own, cx).unset("Any")))
        };
        let rows: Vec<_> = self.rest.iter().map(one).collect();
        div().id("more-panel").track_focus(&self.focus).p(u(16.)).flex().flex_col().children(rows)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_five_buttons_only_set_filters_or_the_order() {
        for words in QUICK {
            let query = quick_query(words);
            assert_ne!(query, Query::default(), "{words}");
            assert!(query.wanted.text.is_empty());
        }
        assert_eq!(quick_query("Films").wanted.formats, ["MOVIE"]);
        assert_eq!(quick_query("Trending").wanted.sort, "trending");
        assert_ne!(quick_query("This season"), quick_query("Next season"));
    }

    #[test]
    fn a_set_pill_has_one_more_stop() {
        let query = Query::default().toggled(Filter::Genres, "Action");
        assert_eq!(Room::Wide.stops_before(Filter::Genres, &query), 0);
        assert_eq!(Room::Wide.stops_before(Filter::Tags, &query), 2);
        assert_eq!(Room::Slim.stops_before(Filter::Year, &query), 4);
        assert_eq!(Room::Slim.stops_before(Filter::Year, &Query::default()), 3);
        assert_eq!(Room::Small.stops_before(Filter::Genres, &query), 2);
        assert_eq!(Room::Wide.stops_before_sort(&Query::default()), LINE.len());
        assert_eq!(Room::Slim.stops_before_sort(&query), FEW.len() + 4);
        assert_eq!(Room::Small.stops_before_sort(&query), 5);
    }

    #[test]
    fn the_width_decides_how_many_filters_stand_in_the_line() {
        let room = |content: f32| Room::of(Space { content, ..Space::new(1360., 860.) });
        assert_eq!([640., 772., 920.].map(room), [Room::Small, Room::Small, Room::Slim]);
        assert_eq!([1200., 1280., 1547., 2352.].map(room), [Room::Middle, Room::Middle, Room::Wide, Room::Wide]);
        for room in [Room::Small, Room::Slim, Room::Middle, Room::Wide] {
            assert_eq!(room.line().len() + room.rest().len(), LINE.len());
            assert!(room.rest().iter().all(|filter| !room.line().contains(filter)));
        }
    }

    #[test]
    fn a_filter_in_use_is_never_hidden() {
        let (none, set) = (Query::default(), Query::default().toggled(Filter::Season, "FALL"));
        assert!(Room::Small.shown(&[&none]).is_empty());
        assert_eq!(Room::Small.shown(&[&set, &none]), [Filter::Season]);
        assert_eq!(Room::Slim.shown(&[&none, &set]), [Filter::Genres, Filter::Statuses, Filter::Year, Filter::Season]);
        assert_eq!(Room::Wide.shown(&[&set]), LINE);
    }

    #[test]
    fn quick_picks_know_the_one_in_use_and_step_aside_for_other_filters() {
        let films = quick_query("Films");
        assert!(is_quick("Films", &films) && is_quick("Films", &films.with_text("magic").on_page(3)));
        assert!(!is_quick("Trending", &films) && !is_quick("Films", &Query::default()));
        assert!(offers_quick(" ", &Query::default()) && offers_quick("", &films));
        assert!(!offers_quick("magic", &films));
        assert!(!offers_quick("", &films.toggled(Filter::Genres, "Action")));
    }

    #[test]
    fn recent_searches_wait_for_an_empty_field_at_the_top() {
        assert!(offers_recent(" ", false, 0.));
        assert!(!offers_recent("m", false, 0.));
        assert!(!offers_recent("", true, 0.));
        assert!(!offers_recent("", false, TOP));
    }
}
