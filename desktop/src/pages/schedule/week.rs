use gpui::prelude::*;
use gpui::{
    AnyElement, App, Context, Div, Font, FontWeight, MouseButton, Role, SharedString, TextRun, Window, div, font, px,
};
use gpui_kit::TestSupportExt as _;

use super::card::{go, ink, shared};
use super::{Schedule, coming};
use crate::actions::{self, Action, Episode, Show, Thing};
use crate::images::picture;
use crate::look::{self, Words, u};
use crate::parts::controls::skeleton;
use crate::parts::layers::{self, At};
use crate::parts::{TARGET, icon, ring, ring_inside, tip};
use crate::rules::schedule::{Clock, Control, control, day_date, day_name, release_state, same, week_day, week_of};
use crate::server::schedule::{Aired, Day};

pub const HEAD: f32 = 60.;
const TIME: f32 = 22.;
const TITLE: f32 = 18.;
const EPISODE: f32 = 16.;
const EDGES: f32 = 14.;
const ART: f32 = 40.;
const BEFORE: f32 = 9.;
const INSIDE: f32 = 6.;
const APART: f32 = 8.;
const MOST_LINES: usize = 3;
const LINE: f32 = 22.;
const GAP: f32 = 6.;
const BETWEEN: f32 = 8.;
const SAID: f32 = 48.;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Column {
    pub tops: Vec<(f32, f32)>,
    pub now: Option<f32>,
    height: f32,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Columns {
    pub days: Vec<Column>,
    pub height: f32,
}

impl Columns {
    pub fn of(days: &[Day], clock: &Clock, lines: impl Fn(&Aired) -> usize) -> Self {
        let mut all = Self::default();
        for day in week_of(days) {
            let now_at = week_day(day, None, false, clock).now_line;
            let mut column = Column { height: GAP, ..Column::default() };
            for (at, item) in day.items.iter().enumerate() {
                if now_at == Some(at) {
                    column.now = Some(column.height);
                    column.height += LINE + GAP;
                }
                let tall = card_tall(lines(item));
                column.tops.push((column.height, tall));
                column.height += tall + GAP;
            }
            if now_at == Some(day.items.len()) {
                column.now = Some(column.height);
                column.height += LINE + GAP;
            }
            if day.items.is_empty() {
                column.height = SAID;
            }
            all.height = all.height.max(column.height);
            all.days.push(column);
        }
        all
    }

    pub fn place(&self, (day, item): (usize, usize)) -> Option<(f32, f32)> {
        self.days.get(day)?.tops.get(item).copied()
    }

    pub fn step(&self, (day, item): (usize, usize), key: &str) -> Option<(usize, usize)> {
        let count = self.days.get(day)?.tops.len();
        let beside = |mut days: Box<dyn Iterator<Item = usize>>| {
            let to = days.find(|day| !self.days[*day].tops.is_empty())?;
            let top = self.place((day, item)).map_or(0., |(top, _)| top);
            let far = |own: &(f32, f32)| (own.0 - top).abs();
            let tops = self.days[to].tops.iter().enumerate();
            Some((to, tops.min_by(|a, b| far(a.1).total_cmp(&far(b.1)))?.0))
        };
        match key {
            "up" => Some((day, item.checked_sub(1)?)),
            "down" => Some((day, (item + 1).min(count.checked_sub(1)?))),
            "left" => beside(Box::new((0..day).rev())),
            "right" => beside(Box::new(day + 1..self.days.len())),
            "home" => Some((day, 0)),
            "end" => Some((day, count.checked_sub(1)?)),
            _ => None,
        }
    }

    pub fn first(&self) -> Option<(usize, usize)> {
        self.days.iter().position(|day| !day.tops.is_empty()).map(|day| (day, 0))
    }
}

pub fn column_width(width: f32) -> f32 {
    (width - 6. * BETWEEN) / 7.
}

fn card_tall(lines: usize) -> f32 {
    EDGES + TIME + TITLE * lines.clamp(1, MOST_LINES) as f32 + EPISODE
}

pub fn title_lines(title: &str, width: f32, window: &Window) -> usize {
    let one = f32::from(window.rem_size()) / 16.;
    let room = column_width(width) - 2. * GAP - BEFORE - ART - APART - INSIDE - 2.;
    let run = TextRun {
        len: title.len(),
        font: Font { weight: FontWeight::MEDIUM, ..font(look::TEXT) },
        color: gpui::black(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let title = SharedString::from(title.replace('\n', " "));
    let shaped = window.text_system().shape_text(title, px(13. * one), &[run], Some(px(room * one)), Some(MOST_LINES));
    shaped.map_or(MOST_LINES, |all| all.iter().map(|line| line.wrap_boundaries.len() + 1).sum())
}

fn now_line(top: f32, clock: &Clock, look: &look::Look) -> impl IntoElement + use<> {
    let words = SharedString::from(format!("Now {}", clock.time(clock.now())));
    div()
        .absolute()
        .left(u(8.))
        .right(u(8.))
        .top(u(top))
        .h(u(LINE))
        .flex()
        .items_center()
        .gap(u(6.))
        .child(div().flex_none().size(u(6.)).rounded_full().bg(look.accent))
        .child(div().flex_none().tiny_words().text_color(look.accent_text).child(words))
        .child(div().flex_1().h(u(1.)).bg(look.accent))
}

impl Schedule {
    pub(super) fn week_waiting(width: f32) -> Div {
        let days = (0..7_usize).map(|at| {
            let head = skeleton(("grey-head", at)).block(None, HEAD - 8.);
            let cards = skeleton(("grey-cards", at)).rows(card_tall(2) + GAP, (ART, ART * 1.4), 8 - at % 3);
            let column = div().w(u(column_width(width))).flex_none().overflow_hidden().child(head);
            column.child(div().pt(u(8. + super::UNDER + GAP)).px(u(GAP)).child(cards))
        });
        div().w(u(width)).flex().items_start().gap(u(BETWEEN)).children(days)
    }

    pub(super) fn week_heads(&self, days: &[Day], width: f32, cx: &App) -> impl IntoElement + use<> {
        let look = look::of(cx);
        let view = self.view.clone();
        let today = days.iter().find(|day| day.today).map(|day| day.date.as_str());
        let heads: Vec<_> = week_of(days)
            .iter()
            .map(|day| {
                let told = week_day(day, today, view.mine, &view.clock);
                div()
                    .w(u(column_width(width)))
                    .h(u(HEAD - 8.))
                    .px(u(10.))
                    .flex()
                    .flex_col()
                    .justify_center()
                    .rounded(u(10.))
                    .bg(if day.today { look.tint_strong } else { look.card })
                    .when(look.outline > 0., |head| head.border_1().border_color(look.line))
                    .child(
                        div()
                            .label_words()
                            .font_weight(FontWeight::SEMIBOLD)
                            .truncate()
                            .text_color(if day.today { look.accent_text } else { look.text })
                            .child(SharedString::from(told.heading)),
                    )
                    .child(div().tiny_words().truncate().text_color(look.muted).child(SharedString::from(told.count)))
            })
            .collect();
        div().flex().flex_none().w(u(width)).gap(u(BETWEEN)).children(heads)
    }

    pub(super) fn week_columns(
        &self,
        days: &[Day],
        width: f32,
        (from, to): (f32, f32),
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let look = look::of(cx).clone();
        let clock = &self.view.clock;
        let next = coming::next_of(days, clock);
        let focused = self.week_focus.is_focused(window) && window.last_input_was_keyboard();
        let today = days.iter().find(|day| day.today).map(|day| day.date.as_str());
        let wide = column_width(width);
        let mut columns = Vec::new();
        for (at, (day, column)) in week_of(days).iter().zip(&self.columns.days).enumerate() {
            let told = week_day(day, today, self.view.mine, clock);
            let first = column.tops.partition_point(|(top, tall)| top + tall < from);
            let last = column.tops.partition_point(|(top, _)| *top <= to).max(first);
            let cards: Vec<AnyElement> = (first..last)
                .filter_map(|item| {
                    let ((top, tall), aired) = (column.tops[item], day.items.get(item)?);
                    let current = focused && self.week_at == (at, item);
                    let card = self.week_card((at, item), aired, same(aired, next), current, tall, window, cx);
                    Some(div().absolute().top(u(top)).left(u(GAP)).right(u(GAP)).child(card).into_any_element())
                })
                .collect();
            let name = format!("{}, {}", day_name(day, today, false), day_date(&day.date));
            let whole = div()
                .id(("week-day", at))
                .role(Role::Group)
                .aria_label(SharedString::from(name))
                .relative()
                .w(u(wide))
                .h(u(column.height))
                .rounded(u(10.))
                .bg(if day.today { look.tint } else { look.card.opacity(0.5) })
                .children(
                    told.empty
                        .map(|words| div().px(u(10.)).py(u(14.)).small_words().text_color(look.muted).child(words)),
                )
                .children(column.now.map(|top| now_line(top, clock, &look)))
                .children(cards);
            columns.push(whole);
        }
        div()
            .id("week")
            .role(Role::List)
            .aria_label("The week")
            .test_support()
            .track_focus(&self.week_focus)
            .on_key_down(cx.listener(Self::week_key))
            .w(u(width))
            .h(u(self.columns.height))
            .flex()
            .items_start()
            .gap(u(BETWEEN))
            .children(columns)
            .into_any_element()
    }

    fn week_card(
        &self,
        (day, at): (usize, usize),
        item: &Aired,
        next: bool,
        current: bool,
        tall: f32,
        _: &Window,
        cx: &App,
    ) -> AnyElement {
        let look = look::of(cx).clone();
        let clock = &self.view.clock;
        let aired = item.airing_at <= clock.now();
        let state = release_state(item, clock);
        let bell = control(item, clock) == Control::Alert;
        let time = clock.time(item.airing_at);
        let episode = format!("Ep {}", item.episode);
        let mut said = vec![time.clone(), item.title.clone(), episode.clone()];
        said.extend(state.as_ref().map(|state| state.word.to_string()));
        said.extend(item.on_list.then(|| "On your list".to_string()));
        let (over, thing) = (look.control, Thing::from(Episode::airing(item)));
        let (title, menu) = (SharedString::from(item.title.clone()), thing.clone());
        div()
            .id(SharedString::from(format!("week-{day}-{at}")))
            .group("week-card")
            .role(Role::Link)
            .aria_label(SharedString::from(said.join(", ")))
            .relative()
            .h(u(tall))
            .pl(u(BEFORE))
            .pr(u(INSIDE))
            .py(u(INSIDE))
            .flex()
            .items_start()
            .gap(u(APART))
            .overflow_hidden()
            .rounded(u(8.))
            .bg(look.card)
            .cursor_pointer()
            .hover(move |card| card.bg(over))
            .when(next, |card| card.border_1().border_color(look.accent_text))
            .when(look.outline > 0. && !next, |card| card.border_1().border_color(look.line))
            .when(current, |card| card.aria_active_descendant().shadow(ring(&look)))
            .on_click(go(item.anime_id))
            .on_aux_click(coming::aside(item.anime_id))
            .on_mouse_down(MouseButton::Right, move |event, window, cx| {
                cx.stop_propagation();
                let items = actions::menu_for(&menu, window, cx);
                layers::menu(title.clone(), items, At::Point(event.position), window, cx);
            })
            .when(item.on_list, |card| {
                card.child(div().absolute().left_0().top_0().bottom_0().w(u(3.)).bg(look.accent))
            })
            .child(
                picture(shared(item.thumb.as_ref()).or_else(|| shared(item.cover.as_ref())))
                    .colour(shared(item.colour.as_ref()))
                    .flex_none()
                    .w(u(ART))
                    .h(u(56.))
                    .rounded(u(6.))
                    .when(aired, |art| art.opacity(0.75)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .small_words()
                            .h(u(TIME))
                            .text_color(if next { look.accent_text } else { look.muted })
                            .child(SharedString::from(time)),
                    )
                    .child(
                        div()
                            .small_words()
                            .font_weight(FontWeight::MEDIUM)
                            .line_clamp(MOST_LINES)
                            .text_ellipsis()
                            .text_color(if aired { look.body } else { look.text })
                            .child(SharedString::from(item.title.clone())),
                    )
                    .child(
                        div()
                            .tiny_words()
                            .flex()
                            .gap(u(6.))
                            .text_color(look.muted)
                            .child(div().flex_none().child(SharedString::from(episode)))
                            .children(state.map(|state| {
                                let ink = ink(state.tone, &look);
                                div().flex_1().min_w_0().truncate().text_color(ink).child(state.word)
                            })),
                    ),
            )
            .when(bell, |card| card.child(self.week_bell(item, cx)))
            .test_support()
            .into_any_element()
    }

    fn week_bell(&self, item: &Aired, cx: &App) -> impl IntoElement + use<> {
        let look = look::of(cx);
        let show = Show::from(item);
        let on = show.now(cx).alert == Some(true);
        let words = if on { "Alert on" } else { "Alert" };
        let (over, ring) = (look.control_hover, ring_inside(look));
        let off = self.view.alerts_off;
        let thing = Thing::from(show);
        div()
            .id("bell")
            .group("bell")
            .role(Role::Button)
            .aria_label(SharedString::from(format!("{words}: {}", item.title)))
            .aria_toggled(on.into())
            .absolute()
            .top(u(-6.))
            .right(u(-6.))
            .size(u(TARGET))
            .flex()
            .items_center()
            .justify_center()
            .focus_visible(move |bell| bell.shadow(ring))
            .tooltip(tip(if off { coming::ALERTS_OFF } else { words }))
            .when(off, |bell| bell.aria_disabled(true).opacity(0.4))
            .on_click(move |_, window, cx| {
                cx.stop_propagation();
                if !off {
                    actions::run(Action::Alert, &thing, window, cx);
                }
            })
            .child(
                div()
                    .size(u(32.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .when(!off, |face| face.group_hover("bell", move |face| face.bg(over)))
                    .child(icon(if on { "bell-ring" } else { "bell" }).size(u(16.)).text_color(if on {
                        look.accent_text
                    } else {
                        look.muted
                    })),
            )
            .test_support()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_798_545_600;

    fn clock() -> Clock {
        Clock { now_millis: NOW * 1000, zone: jiff::tz::TimeZone::UTC, hour24: true }
    }

    fn day(date: &str, today: bool, hours: &[i64]) -> Day {
        let item = |hour: &i64| Aired { airing_at: NOW + hour * 3600, ..Aired::default() };
        Day { date: date.into(), today, items: hours.iter().map(item).collect(), ..Day::default() }
    }

    fn columns() -> Columns {
        let days = [
            day("2026-12-28", false, &[-20]),
            day("2026-12-29", true, &[-3, -1, 2]),
            day("2026-12-30", false, &[]),
            day("2026-12-31", false, &[50, 51]),
        ];
        Columns::of(&days, &clock(), |_| 3)
    }

    #[test]
    fn a_card_is_as_tall_as_its_title_needs() {
        let days = [day("2026-12-29", true, &[1, 2, 3])];
        let lines = |item: &Aired| ((item.airing_at - NOW) / 3600) as usize;
        let talls: Vec<f32> = Columns::of(&days, &clock(), lines).days[0].tops.iter().map(|top| top.1).collect();
        assert_eq!(talls, [70., 88., 106.]);
        assert_eq!((card_tall(0), card_tall(9)), (70., 106.));
    }

    #[test]
    fn the_week_starts_today_and_has_a_now_line() {
        let (all, card) = (columns(), card_tall(3));
        assert_eq!(all.days.iter().map(|day| day.tops.len()).collect::<Vec<_>>(), [3, 0, 2]);
        assert_eq!(all.days[0].now, Some(GAP + 2. * (card + GAP)));
        assert_eq!(all.place((0, 2)), Some((GAP + 2. * (card + GAP) + LINE + GAP, card)));
        assert_eq!((all.days[1].now, all.days[1].height), (None, SAID));
        assert_eq!(all.height, all.days[0].height);
    }

    #[test]
    fn keys_go_over_empty_days_to_the_nearest_card() {
        let all = columns();
        assert_eq!(all.step((0, 1), "right"), Some((2, 1)));
        assert_eq!(all.step((0, 2), "right"), Some((2, 1)));
        assert_eq!(all.step((2, 0), "left"), Some((0, 0)));
        assert_eq!((all.step((2, 1), "right"), all.step((0, 0), "up")), (None, None));
        assert_eq!((all.step((0, 2), "down"), all.step((0, 0), "end")), (Some((0, 2)), Some((0, 2))));
        assert_eq!((all.first(), Columns::default().first()), (Some((0, 0)), None));
    }
}
