use std::cell::Cell;
use std::rc::Rc;

use gpui::prelude::*;
use gpui::{
    AnyElement, App, Bounds, ClickEvent, Context, KeyDownEvent, Pixels, Role, SharedString, WeakEntity, Window, canvas,
    deferred, div,
};
use gpui_kit::TestSupportExt as _;
use gpui_kit::base::input::{Escape, MoveDown};

use super::feed::View;
use super::ground::{LINE, Said, many, picked, title};
use super::{Browse, HIDE, recent};
use crate::actions::clock;
use crate::look::{self, Words, u};
use crate::pages::settings::own;
use crate::parts::button::{button, icon_button};
use crate::parts::card::Tone;
use crate::parts::controls::{Choice, Pill, chip, field, filters, notice, page_tabs, pill, select};
use crate::parts::layers::{self, At};
use crate::parts::menu::Item;
use crate::parts::{Space, TARGET, icon, ring_inside};
use crate::rules::search::{Chip, Filter, JAPANESE_ORDER, Query, SORTS, TOO_SHORT, link_in, sort_choices, too_short};
use crate::state::{store, undo};

const TOP: f32 = 48.;
const FIELD: f32 = 640.;
const UNDER_FIELD: f32 = TOP + 4.;
const COUNT_FROM: f32 = 700.;
const ONE_LINE: f32 = 1080.;
const QUICK: [&str; 6] = ["All", "This season", "Next season", "Trending", "Highest rated", "Films"];
const COVERS: [(&str, &str); 3] = [("small", "Small"), ("medium", "Medium"), ("large", "Large")];

pub type Place = Rc<Cell<Bounds<Pixels>>>;

pub fn stop_of_sort(narrow: bool) -> usize {
    if narrow { 2 } else { 3 }
}

pub fn stop_of_filters(narrow: bool) -> Option<usize> {
    (!narrow).then_some(2)
}

pub fn count_fits(space: Space) -> bool {
    space.content >= COUNT_FROM
}

fn is_quick(words: &str, query: &Query) -> bool {
    quick_query(words) == query.with_text("").on_page(0)
}

fn own_filters(query: &Query) -> Vec<Chip> {
    if QUICK.iter().any(|words| is_quick(words, query)) { Vec::new() } else { query.chips() }
}

fn quick_of(query: &Query) -> &'static str {
    QUICK.into_iter().find(|words| is_quick(words, query)).unwrap_or(QUICK[0])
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
        "All" => Query::default(),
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
            let kept = Some(query.studio_name.clone()).filter(|name| studios.is_empty() && !name.is_empty());
            let said = if kept.is_some() { Said::Ready } else { said };
            let names = studios.iter().map(|studio| studio.name.clone()).chain(kept);
            let items: Vec<Choice> = names.map(Choice::same).collect();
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

    pub(super) fn top_line(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let ink = look::of(cx).text;
        let picking = self.luck.busy().cloned();
        let narrow = Space::of(window).narrow();
        let title = div()
            .id("page-title")
            .role(Role::Heading)
            .aria_level(1)
            .aria_label("Browse")
            .flex_none()
            .when(narrow, |title| title.absolute().size_0())
            .when(!narrow, |title| {
                title.h(u(TOP)).pr(u(8.)).flex().items_center().title_words().text_color(ink).child("Browse")
            });
        let surprise = button("surprise", picking.clone().unwrap_or("Surprise me".into()))
            .icon("shuffle")
            .busy(picking.is_some())
            .tip("A random anime that matches your filters")
            .on_click(cx.listener(|page, _, window, cx| page.surprise(window, cx)));
        let search = self.search(window, cx);
        let under = self.under_field(cx);
        let aside = || div().tab_group().tab_index(1).flex_none().h(u(TOP)).flex().items_center();
        let end = if narrow { self.filters_button(true, cx).into_any_element() } else { surprise.into_any_element() };
        div()
            .w_full()
            .flex()
            .items_start()
            .gap(u(if narrow { 8. } else { 16. }))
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
            .child(aside().ml_auto().child(end))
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
        let page = cx.weak_entity();
        QUICK
            .into_iter()
            .fold(page_tabs("quick-picks", "Quick picks", quick_of(self.query_now())), |all, words| {
                all.tab(words, words)
            })
            .on_change(move |words, window, cx| {
                page.update(cx, |page, cx| page.pick_quick(words, window, cx)).ok();
            })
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

    fn filters_button(&self, narrow: bool, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let page = cx.weak_entity();
        let clear = page.clone();
        let given = own_filters(self.query_now()).is_empty();
        let all = filters("open-filters").small(narrow).given(given).on_clear(move |window, cx| {
            clear.update(cx, |page, cx| page.clear_filters(window, cx)).ok();
        });
        LINE.into_iter().fold(all, |all, filter| all.part(self.pill_of(filter, &page, cx)))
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
        let query = self.query_now();
        let narrow = space.narrow();
        let under = if own_filters(query).is_empty() { Vec::new() } else { self.chips(cx) };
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
            .on_change(cx.processor(move |page, value: SharedString, window, cx| page.sort(&value, window, cx)));
        let count = if count_fits(space) { self.count(view, cx) } else { None };
        let view_at = self.view_at.clone();
        let one_line = space.content >= ONE_LINE;
        let tools = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(u(8.))
            .children(count.map(|count| {
                let count = div().min_w(u(80.)).pr(u(8.)).flex().child(count);
                if one_line { count.justify_end() } else { count.flex_1() }
            }))
            .children((!narrow).then(|| self.filters_button(false, cx)))
            .child(sort)
            .when(narrow, |tools| tools.child(div().flex_1()))
            .child(div().relative().flex_none().mr(u(-12.)).child(measured(&view_at)).child(
                icon_button("view", "ellipsis", "View").opens(false).on_click(cx.listener(
                    move |page, _, window, cx| {
                        let mut items = page.view_items(cx);
                        if narrow {
                            let own = cx.weak_entity();
                            let pick = move |window: &mut Window, cx: &mut App| {
                                own.update(cx, |page, cx| page.surprise(window, cx)).ok();
                            };
                            let note = "A random anime that matches your filters";
                            items.insert(0, Item::run("Surprise me", pick).icon("shuffle").note(note));
                        }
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
            .flex_col()
            .gap(u(8.))
            .map(|all| {
                let quick = div().min_w_0().child(self.quick(cx));
                if one_line {
                    let line = div().w_full().flex().items_center().gap(u(16.));
                    return all.child(line.child(quick.flex_1()).child(tools));
                }
                all.child(quick.w_full()).child(tools.w_full())
            })
            .when(!under.is_empty(), |all| {
                let line = div().w_full().flex().flex_wrap().items_center().gap_x(u(8.));
                all.child(line.children(under).children(clear))
            })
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
        let one = |(at, own): (usize, Chip)| {
            let remove = cx.listener(move |page, _: &ClickEvent, window, cx| {
                let query = page.query_now().toggled(own.filter, &own.value);
                page.go(query, Some(1), window, cx);
            });
            chip(("chip", at), own.label, remove, cx)
        };
        self.query_now().chips().into_iter().enumerate().map(one).collect()
    }
}

pub fn keep_own(key: &str, value: &str, cx: &mut App) {
    if let Err(words) = own::set(key, value, cx) {
        undo::warn(words, None, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tabs_only_set_filters_or_the_order() {
        assert_eq!(quick_query("All"), Query::default());
        for words in &QUICK[1..] {
            let query = quick_query(words);
            assert_ne!(query, Query::default(), "{words}");
            assert!(query.wanted.text.is_empty());
        }
        assert_eq!(quick_query("Films").wanted.formats, ["MOVIE"]);
        assert_eq!(quick_query("Trending").wanted.sort, "trending");
        assert_ne!(quick_query("This season"), quick_query("Next season"));
    }

    #[test]
    fn the_filters_come_before_the_order() {
        assert_eq!((stop_of_filters(false), stop_of_sort(false)), (Some(2), 3));
        assert_eq!((stop_of_filters(true), stop_of_sort(true)), (None, 2));
    }

    #[test]
    fn filters_the_tab_already_names_are_not_told_twice() {
        assert!(own_filters(&quick_query("This season")).is_empty());
        assert!(own_filters(&quick_query("Films").with_text("magic")).is_empty());
        assert_eq!(own_filters(&quick_query("Films").toggled(Filter::Genres, "Action")).len(), 2);
    }

    #[test]
    fn the_chosen_tab_is_all_once_other_filters_are_set() {
        let films = quick_query("Films");
        assert!(is_quick("Films", &films) && is_quick("Films", &films.with_text("magic").on_page(3)));
        assert!(!is_quick("Trending", &films) && !is_quick("Films", &Query::default()));
        assert_eq!(quick_of(&Query::default()), "All");
        assert_eq!(quick_of(&films), "Films");
        assert_eq!(quick_of(&films.toggled(Filter::Genres, "Action")), "All");
    }

    #[test]
    fn recent_searches_wait_for_an_empty_field_at_the_top() {
        assert!(offers_recent(" ", false, 0.));
        assert!(!offers_recent("m", false, 0.));
        assert!(!offers_recent("", true, 0.));
        assert!(!offers_recent("", false, TOP));
    }
}
