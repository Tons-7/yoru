use std::rc::Rc;
use std::sync::Arc;

use gpui::{App, Context, SharedString};

use crate::parts::controls::Choice;
use crate::rules::search::{Filter, Query, TagChoices, choice_label, field_hint, genre_choices};
use crate::server::browse::{Filters, Studio};
use crate::state::fetching::{CatalogueSize, FilterChoices, PrefsOf, StudiosNamed};
use crate::state::store::{Look, Watch, Why, watch};

pub const LINE: [Filter; 7] =
    [Filter::Genres, Filter::Tags, Filter::Formats, Filter::Statuses, Filter::Studio, Filter::Year, Filter::Season];
pub const MOST: [Filter; 5] = [Filter::Genres, Filter::Tags, Filter::Formats, Filter::Statuses, Filter::Year];
pub const FEW: [Filter; 3] = [Filter::Genres, Filter::Statuses, Filter::Year];

#[derive(Clone)]
pub enum Said {
    Ready,
    Words(&'static str),
    Failed(&'static str),
}

pub struct Ground {
    filters: Watch<FilterChoices>,
    prefs: Watch<PrefsOf>,
    size: Watch<CatalogueSize>,
    studios: Option<(String, Watch<StudiosNamed>)>,
    read: Option<(Arc<Filters>, bool)>,
    lists: [Rc<[Choice]>; 6],
    popular: Rc<[SharedString]>,
    tags_hint: SharedString,
    sorts: Vec<String>,
}

pub fn title(filter: Filter) -> &'static str {
    match filter {
        Filter::Genres => "Genre",
        Filter::Tags => "Tags",
        Filter::Formats => "Format",
        Filter::Statuses => "Status",
        Filter::Studio => "Studio",
        Filter::Year => "Year",
        Filter::Season => "Season",
    }
}

pub fn many(filter: Filter) -> bool {
    !matches!(filter, Filter::Studio | Filter::Year | Filter::Season)
}

pub fn picked(filter: Filter, query: &Query) -> Vec<String> {
    if filter == Filter::Studio && !query.studio_name.is_empty() {
        return vec![query.studio_name.clone()];
    }
    query.chips().into_iter().filter(|chip| chip.filter == filter).map(|chip| chip.value).collect()
}

pub fn with(query: &Query, filter: Filter, values: &[SharedString], studios: &[Studio]) -> Query {
    let mut next = query.on_page(0);
    let all = || values.iter().map(|value| value.to_string()).collect();
    let one = values.first().map(|value| value.to_string()).unwrap_or_default();
    match filter {
        Filter::Genres => next.wanted.genres = all(),
        Filter::Tags => next.wanted.tags = all(),
        Filter::Formats => next.wanted.formats = all(),
        Filter::Statuses => next.wanted.statuses = all(),
        Filter::Year => next.wanted.year = one.parse().unwrap_or(0),
        Filter::Season => next.wanted.season = one,
        Filter::Studio => return query.with_studio(studios.iter().find(|studio| studio.name == one)),
    }
    next
}

fn place(filter: Filter) -> usize {
    LINE.iter().filter(|own| **own != Filter::Studio).position(|own| *own == filter).unwrap_or(0)
}

fn choices(filter: Filter, values: impl IntoIterator<Item = impl Into<String>>) -> Rc<[Choice]> {
    let one = |value: String| {
        let label = choice_label(filter, &value);
        Choice::new(value, label)
    };
    values.into_iter().map(|value| one(value.into())).collect()
}

fn list_said(empty: bool, look: &Look<Filters>) -> Said {
    match look {
        _ if !empty => Said::Ready,
        Look::Loading | Look::Old(_, Why::Updating | Why::Before) => Said::Words("Loading…"),
        _ => Said::Failed("Couldn't load these."),
    }
}

impl Ground {
    pub fn new<V: 'static>(cx: &mut Context<V>) -> Self {
        let mut ground = Self {
            filters: watch(FilterChoices, cx),
            prefs: watch(PrefsOf(0), cx),
            size: watch(CatalogueSize, cx),
            studios: None,
            read: None,
            lists: std::array::from_fn(|_| Rc::from([])),
            popular: Rc::from([]),
            tags_hint: SharedString::default(),
            sorts: Vec::new(),
        };
        ground.learn(cx);
        ground
    }

    pub fn learn(&mut self, cx: &App) {
        let adult = self.prefs.data(cx).is_some_and(|prefs| prefs.word("home.adult_picks") == "true");
        let Some(told) = self.filters.data(cx) else { return };
        if self.read.as_ref().is_some_and(|(read, shown)| Arc::ptr_eq(read, &told) && *shown == adult) {
            return;
        }
        let tags = TagChoices::read(&told);
        self.lists[place(Filter::Genres)] = choices(Filter::Genres, genre_choices(&told, adult));
        self.lists[place(Filter::Tags)] = choices(Filter::Tags, tags.all.clone());
        self.lists[place(Filter::Formats)] = choices(Filter::Formats, told.formats.clone());
        self.lists[place(Filter::Statuses)] = choices(Filter::Statuses, told.statuses.clone());
        self.lists[place(Filter::Year)] = choices(Filter::Year, told.years.iter().map(i64::to_string));
        self.lists[place(Filter::Season)] = choices(Filter::Season, told.seasons.clone());
        self.popular = tags.popular.iter().map(|tag| SharedString::from(tag.clone())).collect();
        self.tags_hint = tags.hint().into();
        self.sorts = told.sorts.clone();
        self.read = Some((told, adult));
    }

    pub fn hold(&self, rests: bool, cx: &mut App) {
        self.filters.hold(rests, cx);
        self.size.hold(rests, cx);
    }

    pub fn hint(&self, cx: &App) -> SharedString {
        field_hint(self.size.data(cx).map_or(0, |size| size.anime)).into()
    }

    pub fn sorts(&self) -> &[String] {
        &self.sorts
    }

    pub fn popular(&self) -> Rc<[SharedString]> {
        self.popular.clone()
    }

    pub fn tags_hint(&self) -> SharedString {
        self.tags_hint.clone()
    }

    pub fn again(&self, cx: &mut App) {
        self.filters.again(cx);
    }

    pub fn said(&self, filter: Filter, cx: &App) -> Said {
        list_said(self.lists[place(filter)].is_empty(), &self.filters.look(cx))
    }

    pub fn list(&self, filter: Filter) -> Rc<[Choice]> {
        self.lists[place(filter)].clone()
    }

    pub fn ask_studios<V: 'static>(&mut self, typed: &str, cx: &mut Context<V>) {
        let typed = typed.trim().to_string();
        if typed.is_empty() {
            self.studios = None;
        } else {
            match &mut self.studios {
                Some((asked, watch)) => {
                    watch.turn(StudiosNamed(typed.clone()), cx);
                    *asked = typed;
                }
                None => self.studios = Some((typed.clone(), watch(StudiosNamed(typed), cx))),
            }
        }
        cx.notify();
    }

    pub fn studios_again(&self, cx: &mut App) {
        if let Some((_, studios)) = &self.studios {
            studios.again(cx);
        }
    }

    pub fn studios(&self, cx: &App) -> (Vec<Studio>, Said) {
        let Some((_, watch)) = &self.studios else {
            return (Vec::new(), Said::Words("Type a name, e.g. MAPPA"));
        };
        let said = match watch.look(cx) {
            Look::Loading | Look::Old(_, Why::Before) => Said::Words("Searching…"),
            Look::Failed(_) | Look::Away => Said::Failed("Studio search didn't answer."),
            _ => Said::Ready,
        };
        (watch.data(cx).map(|found| (*found).clone()).unwrap_or_default(), said)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picked_studio_brings_its_name_and_none_takes_it_away() {
        let mappa = Studio { id: 569, name: "MAPPA".into() };
        let set = with(&Query::default(), Filter::Studio, &["MAPPA".into()], std::slice::from_ref(&mappa));
        assert_eq!((set.wanted.studio, set.studio_name.as_str()), (569, "MAPPA"));
        assert_eq!(picked(Filter::Studio, &set), ["MAPPA"]);
        assert_eq!(picked(Filter::Studio, &Query { studio_name: String::new(), ..set.clone() }), ["569"]);
        let none = with(&set, Filter::Studio, &[], &[mappa]);
        assert_eq!(none, Query::default());
    }

    #[test]
    fn a_new_choice_starts_at_the_first_page_and_keeps_the_rest() {
        let start = Query::sorted("score").with_text("magic").on_page(4);
        let set = with(&start, Filter::Genres, &["Action".into(), "Drama".into()], &[]);
        assert_eq!((set.page, set.wanted.genres.len()), (0, 2));
        assert_eq!((set.wanted.text.as_str(), set.wanted.sort.as_str()), ("magic", "score"));
        let year = with(&set, Filter::Year, &["2023".into()], &[]);
        assert_eq!(picked(Filter::Year, &year), ["2023"]);
        assert_eq!(with(&year, Filter::Year, &[], &[]), set);
    }

    #[test]
    fn a_list_that_came_works_when_another_did_not() {
        let told = Arc::new(Filters::default());
        assert!(matches!(list_said(false, &Look::Shown(told.clone())), Said::Ready));
        assert!(matches!(list_said(true, &Look::Shown(told.clone())), Said::Failed(_)));
        assert!(matches!(list_said(true, &Look::Old(told, Why::Updating)), Said::Words(_)));
        assert!(matches!(list_said(true, &Look::Loading), Said::Words(_)));
        assert!(matches!(list_said(true, &Look::Away), Said::Failed(_)));
    }

    #[test]
    fn shorter_lines_keep_the_order_of_the_whole_line() {
        for short in [&MOST[..], &FEW[..]] {
            let kept: Vec<Filter> = LINE.into_iter().filter(|filter| short.contains(filter)).collect();
            assert_eq!(kept, short);
        }
        let mut names: Vec<_> = LINE.iter().map(|filter| title(*filter)).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), LINE.len());
    }
}
