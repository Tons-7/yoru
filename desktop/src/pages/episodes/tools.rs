use gpui::prelude::*;
use gpui::{AnyElement, App, Context, Role, SharedString, Window, canvas, div};
use gpui_kit::TestSupportExt as _;

use super::grid::pages;
use super::{Episodes, LONG, NOTE, Place, TOOLS, doing};
use crate::here;
use crate::look::{self, Words, u};
use crate::parts::NARROW;
use crate::parts::button::{button, icon_button};
use crate::parts::controls::{field, segments, toggle_pill};
use crate::parts::layers::{self, At};
use crate::parts::menu::Item;
use crate::rules::activity::size;
use crate::rules::episodes::{Filter, Mark, PLANNED, PLANNED_SOME, PLANNED_WHY, UNSEARCHED};
use crate::rules::library::grouped;

pub(super) const ROOMY: f32 = 1200.;
const ROOM_FOR_MARK: f32 = 900.;
const TIGHT: f32 = 480.;
const FEW: usize = 24;

fn filter_name(filter: Filter) -> &'static str {
    match filter {
        Filter::Downloaded => here::on_the_pc(),
        other => other.label(),
    }
}

fn on_the_pc(words: &str) -> String {
    match words.strip_suffix(" downloaded") {
        Some(count) => format!("{count} on {}", here::the_pc()),
        None => words.to_string(),
    }
}

fn measured(place: &Place, child: impl IntoElement) -> gpui::Div {
    let place = place.clone();
    let child = child.into_any_element();
    let see = canvas(move |bounds, _, _| place.set(bounds), |_, (), _, _| {});
    div().relative().flex_none().child(child).child(see.absolute().inset_0())
}

impl Episodes {
    fn tight(&self) -> bool {
        self.grid.width < TIGHT
    }

    fn roomy(&self) -> bool {
        self.grid.width >= ROOMY
    }

    pub(super) fn planned_line(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let all = self.told.planned?;
        let look = look::of(cx).clone();
        let some = if all { String::new() } else { format!(" {PLANNED_SOME}") };
        Some(
            div()
                .pb(u(4.))
                .small_words()
                .text_color(look.muted)
                .child(div().flex().items_center().child(div().min_w_0().child(PLANNED)).child(
                    button("why", "Why").plain().name("Why numbers may differ").opens(self.why).on_click(cx.listener(
                        |list, _, _, cx| {
                            list.why = !list.why;
                            list.redraw(cx);
                        },
                    )),
                ))
                .when(self.why, |all| all.child(div().max_w(u(560.)).pb(u(8.)).child(format!("{PLANNED_WHY}{some}")))),
        )
    }

    fn heading(&self, stuck: bool, cx: &App) -> impl IntoElement + use<> {
        let look = look::of(cx).clone();
        let title = div()
            .id("episodes-title")
            .role(Role::Heading)
            .aria_label("Episodes")
            .flex_none()
            .section_words()
            .text_color(look.text)
            .child("Episodes")
            .test_support();
        let summary = self.told.summary.as_ref().map(|summary| {
            let mut words = vec![summary.text.clone()];
            words.extend(summary.more.iter().map(|words| on_the_pc(words)));
            let words = words.join(" · ");
            div()
                .id("summary")
                .role(Role::Status)
                .aria_label(words.clone())
                .min_w_0()
                .truncate()
                .small_words()
                .text_color(look.muted)
                .child(words)
                .test_support()
        });
        div().flex().items_baseline().gap(u(12.)).children((!stuck).then_some(title)).children(summary)
    }

    pub(super) fn summary_line(&self, cx: &App) -> Option<impl IntoElement + use<>> {
        if self.beside || self.roomy() {
            return None;
        }
        Some(div().pt(u(4.)).pb(u(4.)).child(self.heading(false, cx)))
    }

    fn ask_mark(&mut self, mark: Mark, window: &mut Window, cx: &mut Context<Self>) {
        self.asked = None;
        if mark.ask.is_none() {
            return self.send_mark_of_many(mark.episode, mark.watched, cx);
        }
        self.asked_all = Some(mark);
        self.safe.focus(window, cx);
        self.redraw(cx);
    }

    fn question(&self, mark: &Mark, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let look = look::of(cx).clone();
        let ask = mark.ask.clone();
        let (question, yes, note) = ask.map(|ask| (ask.question, ask.yes, ask.note)).unwrap_or_default();
        let safe = !note.is_empty();
        let no = button("all-no", "Cancel").plain().on_click(cx.listener(|list, _, window, cx| {
            list.asked_all = None;
            list.focus.focus(window, cx);
            cx.notify();
        }));
        let yes = button("all-yes", yes).main().on_click(cx.listener(|list, _, window, cx| {
            list.focus.focus(window, cx);
            if let Some(mark) = list.asked_all.take() {
                list.send_mark_of_many(mark.episode, mark.watched, cx);
            }
        }));
        let (no, yes) = if safe { (no.focus(&self.safe), yes) } else { (no, yes.focus(&self.safe)) };
        div()
            .size_full()
            .flex()
            .items_center()
            .gap(u(8.))
            .child(
                div()
                    .id("all-question")
                    .role(Role::Alert)
                    .aria_label(question.clone())
                    .flex_1()
                    .min_w_0()
                    .child(div().label_words().text_color(look.text).child(question))
                    .when(safe, |all| all.child(div().small_words().text_color(look.wait).child(note)))
                    .test_support(),
            )
            .child(no)
            .child(yes)
    }

    fn jump_items(&self, cx: &Context<Self>) -> Vec<Item> {
        let mut items = Vec::new();
        let list = cx.entity().downgrade();
        if let Some(next) = self.told.next.filter(|next| self.index_of(*next).is_some()) {
            let list = list.clone();
            let go = Item::run(format!("Next, episode {}", self.shown_of(next)), move |window, cx| {
                list.update(cx, |list, cx| list.jump_to(next, window, cx)).ok();
            });
            items.extend([go.icon("play"), Item::line()]);
        }
        let starts = pages(self.told.numbers.len(), LONG);
        for (words, range) in self.told.ranges.iter().zip(starts) {
            let Some(&first) = self.told.numbers.get(range.start) else { continue };
            let list = list.clone();
            items.push(Item::run(words.clone(), move |window, cx| {
                list.update(cx, |list, cx| list.jump_to(first, window, cx)).ok();
            }));
        }
        items
    }

    fn jump_to(&mut self, number: i64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(at) = self.index_of(number) else { return };
        if self.grid.place(at).is_none() {
            self.unfold(window, cx);
        }
        (self.at, self.stop) = (Some(number), None);
        self.focus.focus(window, cx);
        if let Some((_, y)) = self.grid.place(at) {
            self.bring(y, window, cx);
        }
        cx.notify();
    }

    fn more_items(&self, cx: &Context<Self>) -> Vec<Item> {
        let mut items = Vec::new();
        let list = cx.entity().downgrade();
        if self.tight() && !self.told.ranges.is_empty() {
            let jump = self.opener("Jump to", &self.more_place, Self::jump_items, true, cx);
            items.push(Item::run("Jump to", move |window, cx| jump(&gpui::ClickEvent::default(), window, cx)));
        }
        if self.tight() && self.told.both {
            let (list, lean) = (list.clone(), self.told.lean);
            let turn = move |window: &mut Window, cx: &mut App| {
                list.update(cx, |list, cx| list.set_no_filler(!lean, window, cx)).ok();
            };
            items.push(Item::run("No filler", turn).ticked(lean));
        }
        if self.told.sortable {
            let (list, newest) = (list.clone(), super::kept::newest(self.show, cx));
            items.push(
                Item::run("Newest first", move |window, cx| {
                    list.update(cx, |list, cx| list.set_newest(!newest, window, cx)).ok();
                })
                .icon("arrow-up-down")
                .ticked(newest),
            );
        }
        if let Some(spoilers) = self.told.spoilers.clone() {
            let show = self.show;
            let sign = if spoilers.value.is_empty() { "eye-off" } else { "eye" };
            items.push(Item::run(spoilers.label, move |_, cx| doing::show_titles(show, spoilers.value, cx)).icon(sign));
        }
        if let Some(mark) = self.told.all.clone() {
            let off = self.picks.on.then(SharedString::default);
            let ask = move |window: &mut Window, cx: &mut App| {
                list.update(cx, |list, cx| list.ask_mark(mark.clone(), window, cx)).ok();
            };
            items.push(Item::run("Mark all watched", ask).icon("circle-check").off(off));
        }
        items
    }

    fn filter_items(&self, cx: &Context<Self>) -> Vec<Item> {
        let list = cx.entity().downgrade();
        let one = |filter: &Filter| {
            let (list, filter) = (list.clone(), *filter);
            Item::run(filter_name(filter), move |window, cx| {
                list.update(cx, |list, cx| list.set_filter(filter, window, cx)).ok();
            })
            .ticked(self.filter == filter)
        };
        self.told.filters.iter().map(one).collect()
    }

    fn opener(
        &self,
        title: &'static str,
        place: &Place,
        items: fn(&Self, &Context<Self>) -> Vec<Item>,
        right: bool,
        cx: &Context<Self>,
    ) -> impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static + use<> {
        let (place, list) = (place.clone(), cx.entity().downgrade());
        move |_, window, cx| {
            let at = if right { At::UnderRight(place.get()) } else { At::Under(place.get()) };
            let items = list.update(cx, |list, cx| items(list, cx)).unwrap_or_default();
            layers::menu(title, items, at, window, cx);
        }
    }

    fn row_of_tools(&self, stuck: bool, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let roomy = self.roomy();
        let narrow = self.grid.width < NARROW;
        let told = &self.told;
        let filters = (told.filters.len() > 1).then(|| {
            if !roomy {
                let words = filter_name(self.filter);
                let words = if narrow { words.to_string() } else { format!("Show: {words}") };
                let open = self.opener("Show", &self.show_place, Self::filter_items, false, cx);
                let show = button("filters", words).after("chevron-down").opens(false).on_click(open);
                return measured(&self.show_place, show).into_any_element();
            }
            let all = segments("filters", "Show episodes", self.filter);
            let all = told.filters.iter().fold(all, |all, filter| all.part(*filter, filter_name(*filter)));
            let list = cx.entity().downgrade();
            all.on_change(move |filter, window, cx| {
                list.update(cx, |list, cx| list.set_filter(filter, window, cx)).ok();
            })
            .into_any_element()
        });
        let list = cx.entity().downgrade();
        let tight = self.tight();
        let no_filler = (told.both && !tight).then(|| {
            toggle_pill("no-filler", "No filler", told.lean).on_change(move |on, window, cx| {
                list.update(cx, |list, cx| list.set_no_filler(on, window, cx)).ok();
            })
        });
        let search = told.searchable.then(|| {
            let search = field("find-episode", &self.search, "Search episodes, a number or a range").search();
            div().min_w(u(120.)).map(|all| if roomy { all.w(u(216.)).flex_none() } else { all.flex_1() }).child(search)
        });
        let jump = (!told.ranges.is_empty() && !tight).then(|| {
            let open = self.opener("Jump to", &self.jump_place, Self::jump_items, false, cx);
            measured(&self.jump_place, button("jump-to", "Jump to").after("chevron-down").opens(false).on_click(open))
        });
        let picks = self.picks.on;
        let select = (picks || !told.field.listed.is_empty()).then(|| {
            let select = if narrow {
                icon_button("select", "square-check", "Select episodes").backed()
            } else {
                button("select", "Select").name("Select episodes")
            };
            select
                .off(picks.then(|| SharedString::from("Press Done below to stop selecting")))
                .on_click(cx.listener(|list, _, window, cx| list.start(None, window, cx)))
        });
        let moved = tight && (told.both || !told.ranges.is_empty());
        let more = (told.sortable || told.spoilers.is_some() || told.all.is_some() || moved).then(|| {
            let open = self.opener("Episodes", &self.more_place, Self::more_items, true, cx);
            measured(
                &self.more_place,
                icon_button("more-tools", "ellipsis", "More for the list").backed().opens(false).on_click(open),
            )
        });
        let heading = roomy.then(|| div().flex_1().min_w_0().mr(u(8.)).child(self.heading(stuck, cx)));
        div()
            .size_full()
            .flex()
            .items_center()
            .gap(u(8.))
            .children(heading)
            .children(no_filler)
            .children(filters)
            .when(!roomy && !told.searchable, |row| row.child(div().flex_1()))
            .children(search)
            .children(jump)
            .children(select)
            .children(more)
    }

    fn note_row(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let look = look::of(cx).clone();
        let told = &self.told;
        let row = div().size_full().flex().items_center().gap(u(8.)).small_words().text_color(look.body);
        if let Some(problem) = self.problem.as_ref().filter(|_| !self.picks.on) {
            return row.child(self.trouble(problem, cx));
        }
        let list = cx.entity().downgrade();
        let tight = self.tight();
        let words = told.note.as_ref().map(|note| {
            div()
                .id("found")
                .role(Role::Status)
                .aria_label(note.text.clone())
                .when(tight, |words| words.min_w_0().truncate())
                .whitespace_nowrap()
                .child(note.text.clone())
                .test_support()
        });
        let all = told.note.as_ref().filter(|note| note.show_all).map(|note| {
            let drop = note.drop_no_filler;
            button("show-all", "Show all").on_click(cx.listener(move |list, _, window, cx| {
                list.show_all(drop, window, cx);
            }))
        });
        let most = if tight { 1 } else { usize::MAX };
        let offers = told.offers.iter().take(most).enumerate().map(|(at, (words, numbers))| {
            let (list, numbers) = (list.clone(), numbers.clone());
            button(("offer", at), words.clone()).on_click(move |_, window, cx| {
                list.update(cx, |list, cx| list.pick_these(&numbers, window, cx)).ok();
            })
        });
        let offers: Vec<_> = offers.collect();
        let free = !self.picks.on;
        let count = told.missing.len();
        let get = (free && count > 0).then(|| {
            let about = size((count as f64 * self.each).round() as i64);
            let to = if told.guest { " to the PC" } else { "" };
            let words = format!("Download {}{to} · about {about}", grouped(count as i64));
            let made = match tight {
                true => icon_button("get-found", "download", words).backed(),
                false => button("get-found", words).icon("download"),
            };
            made.busy(self.sending.is_some()).on_click(cx.listener(|list, _, window, cx| list.get_found(window, cx)))
        });
        let mark = told.through.clone().filter(|_| free && !told.offers.is_empty() && self.grid.width >= ROOM_FOR_MARK);
        let mark = mark.map(|mark| {
            button("mark-found", mark.label.clone())
                .on_click(cx.listener(move |list, _, window, cx| list.ask_mark(mark.clone(), window, cx)))
        });
        row.children(words)
            .children(all)
            .when(!self.beside, |row| row.children(offers).children(get).children(mark))
            .when(told.unsearched && (!tight || told.note.is_none()), |row| {
                row.child(div().text_color(look.quiet).truncate().child(UNSEARCHED))
            })
    }

    fn get_found(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let numbers = self.told.missing.clone();
        if numbers.len() <= FEW {
            return self.send_downloads(numbers, window, cx);
        }
        self.pick_these(&numbers, window, cx);
        self.get_picked(window, cx);
    }

    fn show_all(&mut self, drop_no_filler: bool, window: &mut Window, cx: &mut Context<Self>) {
        if drop_no_filler {
            self.set_no_filler(false, window, cx);
        }
        self.set_filter(Filter::All, window, cx);
        self.search_now(window, cx);
    }

    pub(super) fn tools(&self, stuck: bool, cx: &mut Context<Self>) -> AnyElement {
        let look = look::of(cx).clone();
        let line = if self.beside {
            let search = field("find-episode", &self.search, "Search episodes, a number or a range").search();
            div().size_full().flex().items_center().child(search).into_any_element()
        } else if let Some(mark) = &self.asked_all {
            self.question(mark, cx).into_any_element()
        } else {
            self.row_of_tools(stuck, cx).into_any_element()
        };
        let bar = if self.picks.on { TOOLS } else { self.told.bar(self.beside, self.roomy()) };
        let under = stuck.then(|| {
            div()
                .absolute()
                .top_0()
                .bottom_0()
                .left(u(-8.))
                .right(u(-8.))
                .occlude()
                .bg(if self.beside && !self.on_page { look.float } else { look.page })
        });
        div()
            .id("tools")
            .role(Role::Toolbar)
            .aria_label("Episode tools")
            .relative()
            .size_full()
            .children(under)
            .when(bar > 0., |all| all.child(div().relative().h(u(bar)).child(line)))
            .when(self.grid.top > bar, |all| {
                let shown = 1. - (-self.lift() / NOTE).clamp(0., 1.);
                all.child(div().relative().h(u(NOTE)).opacity(shown).child(self.note_row(cx)))
            })
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_here_is_called_on_the_pc() {
        assert_eq!(on_the_pc("5 downloaded"), "5 on the PC");
        assert_eq!(on_the_pc("28 in total"), "28 in total");
        assert_eq!(Filter::Downloaded.label(), "Downloaded");
        assert_eq!((filter_name(Filter::Downloaded), filter_name(Filter::Unwatched)), ("On the PC", "Unwatched"));
    }
}
