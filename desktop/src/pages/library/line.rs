use gpui::prelude::*;
use gpui::{AnyElement, ClickEvent, Context, SharedString, div};

use super::{LAYOUT, Library, sift, views};
use crate::here::on_the_pc;
use crate::look::u;
use crate::parts::button::button;
use crate::parts::controls::{Choice, Pill, chip, field, filters, page_tabs, pill, segments, select};
use crate::parts::settle::{Beneath as _, settle};
use crate::parts::{Space, TARGET};
use crate::rules::library::{
    FORMATS, SEASONS, clear_filters, filter_count, matches_line, sorts_with, tabs, year_choices,
};
use crate::server::library::Shelf;
use crate::state::store::Look;

pub type Clear = Box<dyn Fn(&mut Shelf)>;

const AIRING: &str = "airing";
const ON_PC: &str = "on-pc";
const FAVOURITES: &str = "favourites";

pub(super) fn roomy(space: Space) -> bool {
    space.content >= 1040.
}

fn label(all: &[(&str, &'static str)], value: &str) -> String {
    all.iter().find(|(own, _)| *own == value).map_or(value, |(_, words)| words).to_string()
}

pub fn set_ones(shelf: &Shelf) -> Vec<(String, Clear)> {
    let mut set: Vec<(String, Clear)> = Vec::new();
    for genre in shelf.genres.iter().cloned() {
        set.push((genre.clone(), Box::new(move |own| own.genres.retain(|other| *other != genre))));
    }
    for format in shelf.formats.iter().cloned() {
        let words = label(&FORMATS, &format);
        set.push((words, Box::new(move |own| own.formats.retain(|other| *other != format))));
    }
    for season in shelf.seasons.iter().cloned() {
        let words = label(&SEASONS, &season);
        set.push((words, Box::new(move |own| own.seasons.retain(|other| *other != season))));
    }
    for year in shelf.years.iter().copied() {
        set.push((year.to_string(), Box::new(move |own| own.years.retain(|other| *other != year))));
    }
    if shelf.airing {
        set.push(("Airing now".into(), Box::new(|own| own.airing = false)));
    }
    if shelf.on_disk {
        set.push((on_the_pc().into(), Box::new(|own| own.on_disk = false)));
    }
    if shelf.favourites {
        set.push(("Favourites".into(), Box::new(|own| own.favourites = false)));
    }
    set
}

fn words_of(values: &[SharedString]) -> Vec<String> {
    values.iter().map(|value| value.to_string()).collect()
}

fn show_only(shelf: &mut Shelf, values: &[SharedString]) {
    let on = |word: &str| values.iter().any(|value| value == word);
    (shelf.airing, shelf.on_disk, shelf.favourites) = (on(AIRING), on(ON_PC), on(FAVOURITES));
}

fn sort_choices(sort: &str) -> (String, Vec<Choice>) {
    let (key, back) = sift::read_sort(sort);
    let now = if back { format!("-{key}") } else { key.to_string() };
    let own = sift::own_sort(key);
    let known = if own.is_some() { crate::rules::library::DEFAULT_SORT } else { key };
    let mut choices: Vec<Choice> =
        sorts_with(known).into_iter().map(|(value, words)| Choice::new(value, words)).collect();
    if back || own.is_some() {
        choices.push(Choice::new(now.clone(), sift::sort_words(sort)));
    }
    (now, choices)
}

impl Library {
    fn change(
        &self,
        cx: &mut Context<Self>,
        set: fn(&mut Shelf, &[SharedString]),
    ) -> impl Fn(Vec<SharedString>, &mut gpui::Window, &mut gpui::App) + 'static {
        let page = cx.weak_entity();
        move |picked, window, cx| {
            page.update(cx, |page, cx| {
                let mut shelf = page.place.shelf.clone();
                set(&mut shelf, &picked);
                page.turn(shelf, window, cx);
            })
            .ok();
        }
    }

    fn kinds(&self, cx: &mut Context<Self>) -> [Pill; 5] {
        let shelf = &self.place.shelf;
        let choices = |all: &[(&'static str, &'static str)]| {
            all.iter().map(|(value, words)| Choice::new(*value, *words)).collect::<Vec<_>>()
        };
        let told = self.choices.data(cx);
        let years = told.as_ref().map(|told| told.years.as_slice()).unwrap_or_default();
        let years = year_choices(years, i64::from(views::clock().today().year()));
        let years: Vec<Choice> = years.into_iter().map(|year| Choice::same(year.to_string())).collect();
        let genres = told.iter().flat_map(|told| &told.genres);
        let genres: Vec<Choice> = genres.map(|own| Choice::same(own.clone())).collect();
        let genre = pill("genre", "Genre").many().choices(genres).picked(shelf.genres.clone());
        let genre = match self.choices.look(cx) {
            Look::Failed(_) | Look::Away => {
                let page = cx.weak_entity();
                genre.failed("Couldn't load the genres.", move |_, cx| {
                    page.update(cx, |page, cx| page.choices.again(cx)).ok();
                })
            }
            _ => genre,
        };
        let only = [(AIRING, "Airing now"), (ON_PC, on_the_pc()), (FAVOURITES, "Favourites")];
        let on = [(shelf.airing, AIRING), (shelf.on_disk, ON_PC), (shelf.favourites, FAVOURITES)];
        [
            genre.on_change(self.change(cx, |own, values| own.genres = words_of(values))),
            pill("format", "Format")
                .many()
                .choices(choices(&FORMATS))
                .picked(shelf.formats.clone())
                .on_change(self.change(cx, |own, values| own.formats = words_of(values))),
            pill("year", "Year").many().choices(years).picked(shelf.years.iter().map(i64::to_string)).on_change(
                self.change(cx, |own, values| own.years = values.iter().filter_map(|year| year.parse().ok()).collect()),
            ),
            pill("season", "Season")
                .many()
                .choices(choices(&SEASONS))
                .picked(shelf.seasons.clone())
                .on_change(self.change(cx, |own, values| own.seasons = words_of(values))),
            pill("only", "Show only")
                .many()
                .choices(choices(&only))
                .picked(on.into_iter().filter(|(on, _)| *on).map(|(_, value)| value))
                .on_change(self.change(cx, show_only)),
        ]
    }

    pub(super) fn any_set(&self) -> bool {
        filter_count(&self.place.shelf) > 0 || self.place.shelf.favourites
    }

    pub(super) fn clear_all(&self, cx: &mut Context<Self>) -> AnyElement {
        button("clear-all", "Clear filters")
            .plain()
            .on_click(cx.listener(|page, _, window, cx| page.turn(clear_filters(&page.place.shelf), window, cx)))
            .into_any_element()
    }

    pub(super) fn set_pills(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let made = |(at, (words, clear)): (usize, (String, Clear))| {
            let remove = cx.listener(move |page, _: &ClickEvent, window, cx| {
                let mut shelf = page.place.shelf.clone();
                clear(&mut shelf);
                page.turn(shelf, window, cx);
            });
            chip(("set", at), words, remove, cx)
        };
        set_ones(&self.place.shelf).into_iter().enumerate().map(made).collect()
    }

    pub(super) fn statuses(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let page = cx.weak_entity();
        let counts = self.told.list.is_some().then_some(&self.counts);
        tabs(counts, self.place.shelf.favourites)
            .into_iter()
            .fold(page_tabs("statuses", "Status", self.place.shelf.status), |all, tab| {
                all.tab_with(tab.status, tab.label, tab.count)
            })
            .on_change(move |status, window, cx| {
                page.update(cx, |page, cx| {
                    page.turn(Shelf { status, ..page.place.shelf.clone() }, window, cx);
                })
                .ok();
            })
    }

    fn sort_and_layout(&self, narrow: bool, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let (now, choices) = sort_choices(&self.place.shelf.sort);
        let sorts = select("sort", "Sort", now, choices).icon("arrow-up-down").on_change({
            let page = cx.weak_entity();
            move |value, window, cx| {
                let (key, back) = sift::read_sort(&value);
                let sort = sift::write_sort(key, back);
                page.update(cx, |page, cx| {
                    page.turn(Shelf { sort, ..page.place.shelf.clone() }, window, cx);
                })
                .ok();
            }
        });
        let layout = segments("layout", "Show as", self.grid)
            .icon_part(true, "layout-grid", "Grid")
            .icon_part(false, "table", "Table")
            .on_change({
                let page = cx.weak_entity();
                move |grid, _, cx| {
                    let value = if grid { "" } else { "list" };
                    page.update(cx, |page, cx| page.keep_own(LAYOUT, value, cx)).ok();
                }
            });
        let count = (self.narrowed() && !self.ids.is_empty()).then(|| matches_line(self.total()));
        let count = count.map(|words| views::note(words, cx).flex_none());
        let line = div().flex().flex_none().items_center().gap(u(8.));
        if narrow {
            let middle = div().flex_1().flex().justify_end().children(count);
            return line.w_full().child(sorts).child(middle).child(layout);
        }
        line.ml_auto().children(count).child(sorts).child(layout)
    }

    pub(super) fn lines(&self, space: Space, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let row = || div().w_full().flex().flex_wrap().items_center().gap(u(8.));
        let tabs = div().flex_1().min_w_0().child(self.statuses(cx));
        if self.tuck.on && space.flat() {
            return settle("tools", 2u64, div());
        }
        if self.tuck.on {
            return settle("tools", true, div().w_full().flex().pb(u(8.)).child(tabs));
        }
        let ends = self.sort_and_layout(space.narrow(), cx);
        let all = div().w_full().flex().flex_col().gap(u(8.));
        let all = if roomy(space) {
            all.child(div().w_full().flex().items_center().gap(u(16.)).child(tabs).child(ends))
        } else {
            all.child(div().w_full().flex().child(tabs)).child(row().children(self.finds(space, cx)).child(ends))
        };
        let under = self.set_pills(cx);
        let clear = self.any_set().then(|| self.clear_all(cx));
        let count = under.len() as u64;
        let under = (count > 0).then(|| row().pt(u(8.)).children(under).children(clear));
        settle("tools", false, all.beneath(settle("set", count, div().children(under))).pb(u(8.)))
    }

    pub(super) fn finds(&self, space: Space, cx: &mut Context<Self>) -> [AnyElement; 2] {
        let page = cx.weak_entity();
        let words = field("filter", &self.query, "Filter your list")
            .search()
            .width(match space.narrow() {
                true => space.content - TARGET - 8.,
                false if space.content < 700. => 180.,
                false if space.content >= 1100. => 280.,
                false => 240.,
            })
            .on_clear(move |window, cx| {
                page.update(cx, |page, cx| page.clear_words(window, cx)).ok();
            });
        let clear = {
            let page = cx.weak_entity();
            move |window: &mut gpui::Window, cx: &mut gpui::App| {
                page.update(cx, |page, cx| page.turn(clear_filters(&page.place.shelf), window, cx)).ok();
            }
        };
        let picks = self
            .kinds(cx)
            .into_iter()
            .fold(filters("filters").small(space.narrow()).on_clear(clear), |all, kind| all.part(kind));
        [words.into_any_element(), picks.into_any_element()]
    }

    pub(super) fn total(&self) -> i64 {
        let hidden: usize = self
            .roll
            .lines
            .iter()
            .map(|line| match line {
                sift::Line::Head { count, folded: true, .. } => *count,
                _ => 0,
            })
            .sum();
        (self.ids.len() + hidden) as i64
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_set_filter_can_be_taken_off_alone() {
        let mut shelf = Shelf {
            formats: vec!["MOVIE".into(), "OVA".into()],
            seasons: vec!["FALL".into()],
            years: vec![2023],
            genres: vec!["Drama".into()],
            airing: true,
            on_disk: true,
            favourites: true,
            ..Shelf::default()
        };
        let words: Vec<String> = set_ones(&shelf).into_iter().map(|(words, _)| words).collect();
        assert_eq!(words[..5], ["Drama", "Films", "OVA", "Fall", "2023"]);
        assert_eq!(words[5..], ["Airing now", "On the PC", "Favourites"]);
        let films = set_ones(&shelf).remove(1).1;
        films(&mut shelf);
        assert_eq!(shelf.formats, ["OVA"]);
        for (_, clear) in set_ones(&shelf) {
            clear(&mut shelf);
        }
        assert_eq!(shelf, Shelf::default());
    }

    #[test]
    fn show_only_sets_what_is_ticked_and_takes_off_the_rest() {
        let mut shelf = Shelf { airing: true, ..Shelf::default() };
        show_only(&mut shelf, &[FAVOURITES.into(), ON_PC.into()]);
        assert_eq!((shelf.airing, shelf.on_disk, shelf.favourites), (false, true, true));
    }

    #[test]
    fn the_sort_in_use_is_always_among_the_choices() {
        for sort in ["", "title", "progress", "-score", "genres", "-year"] {
            let (now, choices) = sort_choices(sort);
            assert!(choices.iter().any(|choice| choice.value == now), "{sort}");
        }
        assert_eq!(sort_choices("").1.len(), 6);
        assert_eq!(sort_choices("-year").1.last().unwrap().label, "Year, reversed");
    }
}
