use gpui::prelude::*;
use gpui::{
    AnyElement, App, ClickEvent, Context, Entity, FocusHandle, Focusable, FontWeight, MouseButton, Role, SharedString,
    Window, div, relative,
};
use gpui_kit::TestSupportExt as _;

use super::card::{go, ink, shared};
use super::lines::{ROW, What, worth_opening};
use super::{Schedule, View};
use crate::actions::{self, Action, Episode, Show, Thing, about};
use crate::images::picture;
use crate::look::{self, Look, Words, u};
use crate::nav;
use crate::parts::button::{Button, button, icon_button};
use crate::parts::layers::{self, At};
use crate::parts::shelf::heading;
use crate::parts::{NARROW, Space, icon, ring_inside};
use crate::rules::schedule::{
    Clock, Control, coming, control, day_date, day_eps, day_name, day_short, day_tab, row_facts, same,
};
use crate::server::schedule::{Aired, Day};
use crate::state::places::{Place, Watch};

pub const STRIP: f32 = 56.;
pub const ASIDE: f32 = 300.;
pub const REACH: f32 = 12.;
pub const INSET: f32 = 8.;
const ALERT_WIDE: f32 = 116.;
const DAY_WIDE: f32 = 92.;
pub const ALERTS_OFF: &str = "Alerts are off for every show.";
const NEAR: i64 = 86_400;
const SLIM: f32 = 1100.;

pub fn next_of<'a>(days: &'a [Day], clock: &Clock) -> Option<&'a Aired> {
    coming(days, None, clock).next
}

pub fn aside(show: i64) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
    let open = go(show);
    move |event, window, cx| {
        if event.is_middle_click() {
            open(event, window, cx);
        }
    }
}

fn alert_button(item: &Aired, alerts_off: bool, slim: bool, cx: &App) -> Button {
    let show = Show::from(item);
    let on = show.now(cx).alert == Some(true);
    let words = if on { "Alert on" } else { "Alert" };
    let thing = Thing::from(show);
    let (sign, name) = (if on { "bell-ring" } else { "bell" }, format!("{words} for {}", item.title));
    let bell = if slim { icon_button("alert", sign, name) } else { button("alert", words).icon(sign).name(name) };
    bell.plain()
        .on(on)
        .off(alerts_off.then(|| ALERTS_OFF.into()))
        .on_click(move |_, window, cx| actions::run(Action::Alert, &thing, window, cx))
}

fn control_of(item: &Aired, view: &View, slim: bool, look: &Look, cx: &App) -> AnyElement {
    match control(item, &view.clock) {
        Control::Watched => div()
            .id("watched")
            .role(Role::Image)
            .aria_label("Watched")
            .size(u(44.))
            .flex()
            .items_center()
            .justify_center()
            .child(icon("check").size(u(20.)).text_color(look.good))
            .into_any_element(),
        Control::Play { ready } => {
            let watch = Watch::new(item.anime_id, item.episode);
            let play = icon_button("play", "play", format!("Play episode {} of {}", item.episode, item.title))
                .on_click(move |_, window, cx| nav::play(watch.clone(), window, cx));
            if ready { play.main() } else { play.usual() }.into_any_element()
        }
        Control::Alert if slim => alert_button(item, view.alerts_off, true, cx).into_any_element(),
        Control::Alert => {
            div().min_w(u(ALERT_WIDE)).flex().child(alert_button(item, view.alerts_off, false, cx)).into_any_element()
        }
    }
}

impl Schedule {
    pub(super) fn strip(&self, days: &[Day], shown: usize, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let look = look::of(cx).clone();
        let focused = self.strip_focus.is_focused(window) && window.last_input_was_keyboard();
        let today = days.iter().find(|day| day.today).map(|day| day.date.clone());
        let count = days.len();
        let space = Space::of(window);
        let (slim, narrow) = (space.content < SLIM, space.narrow());
        if self.strip_shown.replace(Some(shown)) != Some(shown) {
            self.strip_scroll.scroll_to_item(shown);
        }
        let detail = |day: &Day, whole: String| match (slim, day.missing) {
            (true, false) => day_eps(day),
            (true, true) => day_date(&day.date),
            _ => whole,
        };
        let tabs: Vec<_> = days
            .iter()
            .enumerate()
            .map(|(at, day)| {
                let told = day_tab(day, today.as_deref());
                let chosen = at == shown;
                let quiet = self.quiet(day);
                let ring = ring_inside(&look);
                let (over, solid) = (look.control, look.plain && chosen);
                let ink = match (solid, chosen) {
                    (true, _) => look.on_accent,
                    (_, true) => look.accent_text,
                    _ => look.text,
                };
                div()
                    .id(("day", at))
                    .role(Role::Tab)
                    .aria_label(SharedString::from(told.spoken))
                    .aria_selected(chosen)
                    .aria_position_in_set(at + 1)
                    .aria_size_of_set(count)
                    .map(|tab| if narrow { tab.flex_none().w(u(DAY_WIDE)) } else { tab.flex_1().min_w_0() })
                    .h(u(STRIP))
                    .px(u(10.))
                    .flex()
                    .flex_col()
                    .justify_center()
                    .rounded(u(12.))
                    .when(quiet, |tab| tab.opacity(0.45).aria_disabled(true))
                    .when(!quiet, |tab| tab.cursor_pointer())
                    .bg(match (solid, chosen) {
                        (true, _) => look.accent,
                        (_, true) => look.tint_strong,
                        _ => look.card,
                    })
                    .when(day.today && !chosen, |tab| tab.border_1().border_color(look.accent_text))
                    .when(look.outline > 0., |tab| tab.border_1().border_color(look.line))
                    .when(!chosen && !quiet, |tab| tab.hover(move |tab| tab.bg(over)))
                    .when(chosen && focused, |tab| tab.aria_active_descendant().shadow(ring))
                    .on_click(cx.listener(move |page, _, window, cx| page.pick_day(at, window, cx)))
                    .child(div().label_words().font_weight(FontWeight::SEMIBOLD).truncate().text_color(ink).child(
                        SharedString::from(match slim && !narrow {
                            true => day_short(day, today.as_deref()),
                            false => told.name,
                        }),
                    ))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(u(6.))
                            .tiny_words()
                            .text_color(if solid { look.on_accent } else { look.muted })
                            .child(div().min_w_0().truncate().child(SharedString::from(detail(day, told.detail))))
                            .when(told.mine, |line| {
                                let dot = if solid { look.on_accent } else { look.accent_text };
                                line.child(div().flex_none().size(u(6.)).rounded_full().bg(dot))
                            }),
                    )
                    .test_support()
            })
            .collect();
        div()
            .id("days")
            .role(Role::TabList)
            .aria_label("Days")
            .test_support()
            .track_focus(&self.strip_focus)
            .on_key_down(cx.listener(Self::strip_key))
            .w_full()
            .flex()
            .gap(u(8.))
            .when(narrow, |strip| {
                strip
                    .pr(u(space.class.side()))
                    .overflow_x_scroll()
                    .restrict_scroll_to_axis()
                    .track_scroll(&self.strip_scroll)
            })
            .children(tabs)
            .into_any_element()
    }

    pub(super) fn line(
        &self,
        at: usize,
        days: &[Day],
        width: f32,
        current: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let look = look::of(cx).clone();
        let line = self.lines.all[at];
        let day = &days[line.day];
        let today = days.iter().find(|day| day.today).map(|day| day.date.as_str());
        let name = day_name(day, today, false);
        let said = |words: SharedString, more: Option<Button>| {
            div()
                .h(u(line.what.tall()))
                .px(u(12.))
                .flex()
                .items_center()
                .gap(u(8.))
                .body_words()
                .text_color(look.muted)
                .child(words)
                .children(more)
                .into_any_element()
        };
        match line.what {
            What::Head => heading(name, day_date(&day.date), cx).px(u(REACH)).into_any_element(),
            What::Now => {
                let words = SharedString::from(format!("Now · {}", self.view.clock.time(self.view.clock.now())));
                let rule = || div().flex_1().h(u(1.)).bg(look.accent);
                div()
                    .h(u(line.what.tall()))
                    .px(u(12.))
                    .flex()
                    .items_center()
                    .gap(u(8.))
                    .child(rule())
                    .child(div().flex_none().tiny_words().text_color(look.accent_text).child(words))
                    .child(rule())
                    .into_any_element()
            }
            What::Done => said("Nothing more airs today.".into(), None),
            What::Failed => {
                let again = cx.listener(|page, _, _, cx| page.try_again(cx));
                let more = button(("again", line.day), "Try again").plain().on_click(again);
                said("Couldn't load this day.".into(), Some(more))
            }
            What::Nothing if self.view.mine => {
                let all = cx.listener(|page, _, _, cx| page.only_mine(false, cx));
                let more = button(("every", line.day), "Show every show").plain().on_click(all);
                let none = days.iter().all(|day| day.today || !worth_opening(day));
                let words = match (none, day.today) {
                    (true, _) => "Nothing from your list this week.",
                    (_, true) => "Nothing from your list today.",
                    _ => "Nothing from your list this day.",
                };
                said(words.into(), none.then_some(more))
            }
            What::Nothing => said("Nothing airing this day.".into(), None),
            What::Fold { count, open } => {
                let words = match (day.today, open) {
                    (true, true) => "Hide earlier".to_string(),
                    (true, false) => format!("{count} earlier"),
                    _ => "Hide".to_string(),
                };
                let spoken = if day.today { "What aired earlier today" } else { "This day" };
                let date = day.date.clone();
                let turn = button(("fold", line.day), words)
                    .plain()
                    .name(spoken)
                    .opens(open)
                    .after(if open { "chevron-up" } else { "chevron-down" })
                    .on_click(cx.listener(move |page, _, window, cx| page.unfold(&date, window, cx)));
                let turn = div().rounded(u(10.)).when(current, |it| it.shadow(ring_inside(&look))).child(turn);
                heading(name, day_date(&day.date), cx).px(u(REACH)).child(div().flex_1()).child(turn).into_any_element()
            }
            What::Row { item, first } => match day.items.get(item) {
                Some(aired) => {
                    let next = same(aired, next_of(days, &self.view.clock));
                    self.row(at, day, aired, first, next, width, current, cx)
                }
                None => div().into_any_element(),
            },
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn row(
        &self,
        at: usize,
        day: &Day,
        item: &Aired,
        first: bool,
        next: bool,
        width: f32,
        current: bool,
        cx: &App,
    ) -> AnyElement {
        let look = look::of(cx).clone();
        let view = &self.view;
        let clock = &view.clock;
        let aired = item.airing_at <= clock.now();
        let mut facts = row_facts(item, next, &day.weekday, clock);
        if !facts.all.is_empty()
            && let Some(last) = facts.parts.last_mut()
        {
            last.text = facts.all;
        }
        let time = clock.time(item.airing_at);
        let near = (item.airing_at - clock.now()).abs() < NEAR;
        let when = near.then(|| clock.when(item.airing_at));
        let mut said = vec![item.title.clone(), time.clone()];
        said.extend(when.clone());
        said.extend(facts.parts.iter().map(|part| part.text.clone()));
        let thing = Thing::from(Episode::airing(item));
        let (menu, title) = (thing.clone(), SharedString::from(item.title.clone()));
        let over = look.hover_row;
        let mut words = Vec::new();
        for (at, part) in facts.parts.iter().enumerate() {
            if at > 0 {
                words.push(div().flex_none().text_color(look.muted).child("·").into_any_element());
            }
            let part = div().text_color(ink(part.tone, &look)).child(SharedString::from(part.text.clone()));
            let last = at + 1 == facts.parts.len();
            let part = if last { part.min_w_0().truncate() } else { part.flex_none() };
            words.push(part.into_any_element());
        }
        let cover = picture(shared(item.thumb.as_ref()).or_else(|| shared(item.cover.as_ref())))
            .colour(shared(item.colour.as_ref()))
            .flex_none()
            .w(u(40.))
            .h(u(56.))
            .rounded(u(6.))
            .when(aired, |art| art.opacity(0.75));
        div()
            .id(("row", at))
            .role(Role::Link)
            .aria_label(SharedString::from(said.join(", ")))
            .relative()
            .w(u(width))
            .h(u(ROW))
            .px(u(REACH))
            .flex()
            .items_center()
            .gap(u(12.))
            .rounded(u(10.))
            .cursor_pointer()
            .when(next, |row| row.bg(look.tint))
            .hover(move |row| row.bg(over))
            .when(first && !next, |row| {
                let rule = div().absolute().top_0().left(u(REACH)).right(u(REACH)).h(u(1.)).bg(look.line);
                row.child(rule)
            })
            .when(next, |row| {
                let edge = div().absolute().left_0().top(u(12.)).bottom(u(12.)).w(u(3.)).rounded_full();
                row.child(edge.bg(look.accent))
            })
            .when(current, |row| row.aria_active_descendant().shadow(ring_inside(&look)))
            .on_click(go(item.anime_id))
            .on_aux_click(aside(item.anime_id))
            .on_mouse_down(MouseButton::Right, move |event, window, cx| {
                cx.stop_propagation();
                let items = actions::menu_for(&menu, window, cx);
                layers::menu(title.clone(), items, At::Point(event.position), window, cx);
            })
            .child(div().flex_none().w(u(72.)).when(first, |side| {
                let soon = if next { look.accent_text } else { look.muted };
                side.child(div().label_words().text_color(look.text).child(SharedString::from(time)))
                    .children(when.map(|when| div().tiny_words().text_color(soon).child(SharedString::from(when))))
            }))
            .child(about(thing, cover))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .label_words()
                            .map(|name| match width < NARROW {
                                true => name.line_clamp(2).text_ellipsis(),
                                false => name.truncate(),
                            })
                            .text_color(if aired && !next { look.body } else { look.text })
                            .child(SharedString::from(item.title.clone())),
                    )
                    .child(div().pt(u(2.)).flex().gap(u(5.)).overflow_hidden().small_words().children(words)),
            )
            .child(div().flex_none().min_w(u(44.)).flex().justify_end().child(control_of(
                item,
                view,
                width < NARROW,
                &look,
                cx,
            )))
            .test_support()
            .into_any_element()
    }
}

pub fn alerted(days: &[Day], clock: &Clock) -> usize {
    coming(days, None, clock).alerted.len()
}

pub fn your_alerts(days: &[Day], view: &View, cx: &App) -> AnyElement {
    let look = look::of(cx).clone();
    let all = coming(days, None, &view.clock).alerted;
    let nothing = match (view.alerts_off, all.is_empty()) {
        (true, _) => Some(ALERTS_OFF),
        (_, true) => Some("None this week. Press Alert on a show to hear when new episodes are out."),
        _ => None,
    };
    let row = |(at, item): (usize, &Aired)| {
        let line = format!("Ep {} · {}", item.episode, view.clock.day_and_time(item.airing_at));
        let (over, ring) = (look.hover_row, ring_inside(&look));
        div()
            .id(("your-alert", at))
            .role(Role::Link)
            .aria_label(SharedString::from(format!("{}, {line}", item.title)))
            .tab_index(0)
            .h(u(56.))
            .px(u(8.))
            .flex()
            .items_center()
            .gap(u(12.))
            .rounded(u(10.))
            .cursor_pointer()
            .hover(move |row| row.bg(over))
            .focus_visible(move |row| row.shadow(ring))
            .on_click(go(item.anime_id))
            .on_aux_click(aside(item.anime_id))
            .child(
                picture(shared(item.thumb.as_ref()).or_else(|| shared(item.cover.as_ref())))
                    .colour(shared(item.colour.as_ref()))
                    .flex_none()
                    .w(u(28.))
                    .h(u(40.))
                    .rounded(u(4.)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .label_words()
                            .truncate()
                            .text_color(look.text)
                            .child(SharedString::from(item.title.clone())),
                    )
                    .child(div().tiny_words().truncate().text_color(look.muted).child(SharedString::from(line))),
            )
            .test_support()
            .into_any_element()
    };
    let all = if nothing.is_some() { Vec::new() } else { all };
    let rows: Vec<AnyElement> = all.into_iter().enumerate().map(row).collect();
    div()
        .w(relative(1.))
        .flex()
        .flex_col()
        .child(
            div()
                .h(u(44.))
                .pl(u(8.))
                .flex()
                .items_center()
                .justify_between()
                .child(div().strong_words().text_color(look.text).child("Your alerts this week"))
                .child(div().flex_none().mr(u(-INSET)).child(
                    button("manage-alerts", "Manage").plain().name("Manage alerts").on_click(|_, window, cx| {
                        layers::close_all(window, cx);
                        nav::open(Place::Notifications, window, cx);
                    }),
                )),
        )
        .children(nothing.map(|words| div().px(u(8.)).body_words().text_color(look.muted).child(words)))
        .children(rows)
        .into_any_element()
}

pub struct AlertsPanel {
    page: Entity<Schedule>,
    focus: FocusHandle,
}

impl AlertsPanel {
    pub fn new(page: Entity<Schedule>, cx: &mut Context<Self>) -> Self {
        cx.observe(&page, |_, _, cx| cx.notify()).detach();
        Self { page, focus: cx.focus_handle() }
    }
}

impl Focusable for AlertsPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for AlertsPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let view = self.page.read(cx).view.clone();
        let week = view.coming.whole.clone();
        let days = week.as_ref().map_or(&[][..], |week| &week.days);
        div().id("alerts-panel").track_focus(&self.focus).p(u(8.)).child(your_alerts(days, &view, cx))
    }
}
