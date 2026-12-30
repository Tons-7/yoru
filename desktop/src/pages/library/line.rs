use gpui::prelude::*;
use gpui::{AnyElement, Context, SharedString, div};

use super::{LAYOUT, Library, sift, views};
use crate::look::u;
use crate::parts::Space;
use crate::parts::button::button;
use crate::parts::controls::{Choice, field, page_tabs, pill, segments, select, toggle_pill};
use crate::rules::library::{
    FORMATS, SEASONS, clear_filters, filter_count, matches_line, sorts_with, tabs, year_choices,
};
use crate::server::library::Shelf;
use crate::state::store::Look;

pub type Clear = fn(&mut Shelf);

fn label(all: &[(&str, &'static str)], value: &str) -> String {
    all.iter().find(|(own, _)| *own == value).map_or(value, |(_, words)| words).to_string()
}

pub fn set_ones(shelf: &Shelf) -> Vec<(&'static str, String, Clear)> {
    let mut set: Vec<(&'static str, String, Clear)> = Vec::new();
    if !shelf.format.is_empty() {
        set.push(("format", format!("Format: {}", label(&FORMATS, &shelf.format)), |own| own.format.clear()));
    }
    if !shelf.season.is_empty() {
        set.push(("season", format!("Season: {}", label(&SEASONS, &shelf.season)), |own| own.season.clear()));
    }
    if shelf.year != 0 {
        set.push(("year", format!("Year: {}", shelf.year), |own| own.year = 0));
    }
    if !shelf.genre.is_empty() {
        set.push(("genre", format!("Genre: {}", shelf.genre), |own| own.genre.clear()));
    }
    if shelf.airing {
        set.push(("airing", "Airing now".into(), |own| own.airing = false));
    }
    if shelf.on_disk {
        set.push(("on-pc", "On the PC".into(), |own| own.on_disk = false));
    }
    if shelf.favourites {
        set.push(("favourites", "Favourites".into(), |own| own.favourites = false));
    }
    set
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
        set: fn(&mut Shelf, &str),
    ) -> impl Fn(Vec<SharedString>, &mut gpui::Window, &mut gpui::App) + 'static {
        let page = cx.weak_entity();
        move |picked, window, cx| {
            let value = picked.first().cloned().unwrap_or_default();
            page.update(cx, |page, cx| {
                let mut shelf = page.place.shelf.clone();
                set(&mut shelf, &value);
                page.turn(shelf, window, cx);
            })
            .ok();
        }
    }

    fn switch(
        &self,
        cx: &mut Context<Self>,
        set: fn(&mut Shelf, bool),
    ) -> impl Fn(bool, &mut gpui::Window, &mut gpui::App) + 'static {
        let page = cx.weak_entity();
        move |on, window, cx| {
            page.update(cx, |page, cx| {
                let mut shelf = page.place.shelf.clone();
                set(&mut shelf, on);
                page.turn(shelf, window, cx);
            })
            .ok();
        }
    }

    pub(super) fn pills(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let shelf = &self.place.shelf;
        let choices = |all: &[(&'static str, &'static str)]| {
            all.iter().map(|(value, words)| Choice::new(*value, *words)).collect::<Vec<_>>()
        };
        let one = |value: &str| (!value.is_empty()).then(|| value.to_string());
        let told = self.choices.data(cx);
        let years = told.as_ref().map(|told| told.years.as_slice()).unwrap_or_default();
        let years = year_choices(years, i64::from(views::clock().today().year()));
        let years: Vec<Choice> = years.into_iter().map(|year| Choice::same(year.to_string())).collect();
        let genres = told.iter().flat_map(|told| &told.genres);
        let genres: Vec<Choice> = genres.map(|own| Choice::same(own.clone())).collect();
        let genre = pill("genre", "Genre").choices(genres).picked(one(&shelf.genre));
        let genre = match self.choices.look(cx) {
            Look::Failed(_) | Look::Away => {
                let page = cx.weak_entity();
                genre.failed("Couldn't load the genres.", move |_, cx| {
                    page.update(cx, |page, cx| page.choices.again(cx)).ok();
                })
            }
            _ => genre,
        };
        vec![
            pill("format", "Format")
                .choices(choices(&FORMATS))
                .picked(one(&shelf.format))
                .on_change(self.change(cx, |own, value| own.format = value.into()))
                .into_any_element(),
            pill("season", "Season")
                .choices(choices(&SEASONS))
                .picked(one(&shelf.season))
                .on_change(self.change(cx, |own, value| own.season = value.into()))
                .into_any_element(),
            pill("year", "Year")
                .choices(years)
                .picked((shelf.year != 0).then(|| shelf.year.to_string()))
                .on_change(self.change(cx, |own, value| own.year = value.parse().unwrap_or(0)))
                .into_any_element(),
            genre.on_change(self.change(cx, |own, value| own.genre = value.into())).into_any_element(),
            toggle_pill("airing", "Airing now", shelf.airing)
                .on_change(self.switch(cx, |own, on| own.airing = on))
                .into_any_element(),
            toggle_pill("on-pc", "On the PC", shelf.on_disk)
                .on_change(self.switch(cx, |own, on| own.on_disk = on))
                .into_any_element(),
            toggle_pill("favourites", "Favourites", shelf.favourites)
                .on_change(self.switch(cx, |own, on| own.favourites = on))
                .into_any_element(),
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
        let made = |(id, words, clear): (&'static str, String, Clear)| {
            button(SharedString::from(format!("set-{id}")), words.clone())
                .after("x")
                .name(format!("Remove the filter {words}"))
                .on_click(cx.listener(move |page, _, window, cx| {
                    let mut shelf = page.place.shelf.clone();
                    clear(&mut shelf);
                    page.turn(shelf, window, cx);
                }))
                .into_any_element()
        };
        set_ones(&self.place.shelf).into_iter().map(made).collect()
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

    fn sort_and_layout(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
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
        div().ml_auto().flex().flex_none().items_center().gap(u(8.)).children(count).child(sorts).child(layout)
    }

    pub(super) fn lines(&self, space: Space, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let roomy = space.content >= 1100.;
        let page = cx.weak_entity();
        let words = field("filter", &self.query, "Filter your list")
            .search()
            .width(if space.content < 700. { 180. } else { 240. })
            .on_clear(move |window, cx| {
                page.update(cx, |page, cx| page.clear_words(window, cx)).ok();
            });
        let row = || div().w_full().flex().flex_wrap().items_center().gap(u(8.));
        let tabs = div().flex_1().min_w_0().child(self.statuses(cx));
        let ends = self.sort_and_layout(cx);
        let both = || div().w_full().flex().flex_col().gap(u(8.)).pb(u(8.));
        if roomy {
            let line = row().child(words).children(self.pills(cx));
            let line = line.when(self.any_set(), |line| line.child(self.clear_all(cx)));
            return both().child(div().w_full().flex().items_center().gap(u(16.)).child(tabs).child(ends)).child(line);
        }
        let both = both().child(div().w_full().flex().child(tabs));
        let set = set_ones(&self.place.shelf).len();
        let name = if set > 0 { format!("Filters · {set}") } else { "Filters".into() };
        let open = self.filters;
        let filters =
            button("filters", name).icon("funnel").on(set > 0).opens(open).on_click(cx.listener(|page, _, _, cx| {
                page.filters = !page.filters;
                cx.notify();
            }));
        let both = both.child(row().child(words).child(filters).child(ends));
        if open {
            let more = row().children(self.pills(cx));
            return both.child(more.when(self.any_set(), |line| line.child(self.clear_all(cx))));
        }
        let some = self.set_pills(cx);
        let clear = (!some.is_empty()).then(|| self.clear_all(cx));
        both.when(set > 0, |all| all.child(row().children(some).children(clear)))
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
            format: "MOVIE".into(),
            season: "FALL".into(),
            year: 2023,
            genre: "Drama".into(),
            airing: true,
            on_disk: true,
            favourites: true,
            ..Shelf::default()
        };
        let words: Vec<String> = set_ones(&shelf).into_iter().map(|(_, words, _)| words).collect();
        assert_eq!(words[..4], ["Format: Films", "Season: Fall", "Year: 2023", "Genre: Drama"]);
        assert_eq!(words[4..], ["Airing now", "On the PC", "Favourites"]);
        for (_, _, clear) in set_ones(&shelf) {
            clear(&mut shelf);
        }
        assert_eq!(shelf, Shelf::default());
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
