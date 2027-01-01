use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use super::facts::Extra;
use crate::rules::library::{DEFAULT_SORT, SEASONS, STATUSES, sort_label};
use crate::server::library::{Counts, Shelf, Shelved};
use crate::server::shows::ListStatus;
use crate::state::places::Place;

pub const OWN_SORTS: [(&str, &str); 5] =
    [("format", "Format"), ("season", "Season"), ("year", "Year"), ("genres", "Genres"), ("pc", "On the PC")];

pub fn read_sort(sort: &str) -> (&str, bool) {
    let (key, back) = sort.strip_prefix('-').map_or((sort, false), |key| (key, true));
    (if key.is_empty() { DEFAULT_SORT } else { key }, back)
}

pub fn write_sort(key: &str, back: bool) -> String {
    match (key, back) {
        (DEFAULT_SORT, false) => String::new(),
        (key, false) => key.into(),
        (key, true) => format!("-{key}"),
    }
}

pub fn own_sort(key: &str) -> Option<&'static str> {
    let label = OWN_SORTS.iter().find(|(own, _)| *own == key).map(|(_, label)| *label)?;
    Some(if key == "pc" { crate::here::on_the_pc() } else { label })
}

pub fn sort_words(sort: &str) -> String {
    let (key, back) = read_sort(sort);
    let words = own_sort(key).unwrap_or_else(|| sort_label(key));
    if back { format!("{words}, reversed") } else { words.into() }
}

pub fn for_server(shelf: &Shelf) -> Shelf {
    let (key, _) = read_sort(&shelf.sort);
    Shelf {
        sort: if own_sort(key).is_some() { "title".into() } else { key.into() },
        favourites: shelf.favourites,
        on_disk: shelf.on_disk,
        years: shelf.years.clone(),
        seasons: shelf.seasons.clone(),
        genres: shelf.genres.clone(),
        ..Shelf::default()
    }
}

pub fn server_sifts(shelf: &Shelf) -> bool {
    shelf.on_disk || !shelf.years.is_empty() || !shelf.seasons.is_empty() || !shelf.genres.is_empty()
}

pub fn needs_extras(shelf: &Shelf) -> bool {
    own_sort(read_sort(&shelf.sort).0).is_some_and(|label| label != "Format")
}

fn fits(show: &Shelved, shelf: &Shelf) -> bool {
    let format = show.format.as_deref().unwrap_or_default();
    let is = |wanted: &String| wanted == format || (wanted == "TV" && format == "TV_SHORT");
    let same_format = shelf.formats.is_empty() || shelf.formats.iter().any(is);
    let listed = if shelf.favourites { show.favourite } else { show.status.is_some() };
    listed
        && same_format
        && shelf.status.is_none_or(|status| show.status == Some(status))
        && (!shelf.airing || show.airing.as_deref() == Some("RELEASING"))
}

fn season_rank(season: Option<&String>) -> usize {
    let at = season.and_then(|season| SEASONS.iter().position(|(value, _)| value == season));
    at.unwrap_or(SEASONS.len())
}

fn sort_own(rows: &mut [usize], shows: &[Shelved], key: &str, extras: &HashMap<i64, Extra>) {
    let none = Extra::default();
    let extra = |at: &usize| extras.get(&shows[*at].id).unwrap_or(&none);
    let year = |at: &usize| extra(at).season_year.or(shows[*at].season_year).unwrap_or(0);
    match key {
        "format" => rows.sort_by_key(|at| shows[*at].format.clone().unwrap_or_else(|| "~".into())),
        "season" => rows.sort_by_key(|at| (Reverse(year(at)), Reverse(season_rank(extra(at).season.as_ref())))),
        "year" => rows.sort_by_key(|at| Reverse(year(at))),
        "genres" => rows.sort_by_key(|at| {
            let genres = extra(at).genres.join(", ");
            (genres.is_empty(), genres)
        }),
        "pc" => rows.sort_by_key(|at| Reverse(extra(at).on_pc)),
        _ => {}
    }
}

fn sort_here(rows: &mut [usize], shows: &[Shelved], key: &str) {
    let title = |at: &usize| shows[*at].title.to_lowercase();
    let played = |at: &usize| shows[*at].resume.as_ref().map_or(0, |resume| resume.last_played);
    rows.sort_by_cached_key(title);
    match key {
        "score" => rows.sort_by_key(|at| Reverse(shows[*at].score)),
        "progress" => rows.sort_by_key(|at| Reverse(shows[*at].progress)),
        "status" => rows.sort_by_key(|at| STATUSES.iter().position(|own| Some(*own) == shows[*at].status)),
        "airing" => rows.sort_by_key(|at| shows[*at].next_airing_at.unwrap_or(i64::MAX)),
        "watched" | "new" | "added" | "updated" => rows.sort_by_key(|at| Reverse(played(at))),
        _ => {}
    }
}

pub struct Sift<'a> {
    pub shows: &'a [Shelved],
    pub order: Option<&'a [i64]>,
    pub found: Option<&'a HashSet<usize>>,
    pub shelf: &'a Shelf,
    pub extras: Option<&'a HashMap<i64, Extra>>,
}

impl Sift<'_> {
    pub fn rows(&self) -> Vec<usize> {
        let (key, back) = read_sort(&self.shelf.sort);
        let fits = |at: &usize| self.found.is_none_or(|found| found.contains(at)) && fits(&self.shows[*at], self.shelf);
        let mut rows: Vec<usize> = (0..self.shows.len()).filter(fits).collect();
        match self.order {
            Some(order) => {
                let places: HashMap<i64, usize> = order.iter().enumerate().map(|(at, id)| (*id, at + 1)).collect();
                if server_sifts(self.shelf) {
                    rows.retain(|at| places.contains_key(&self.shows[*at].id));
                }
                rows.sort_by_key(|at| places.get(&self.shows[*at].id).copied().unwrap_or(0));
            }
            None => sort_here(&mut rows, self.shows, key),
        }
        if own_sort(key).is_some() {
            let none = HashMap::new();
            sort_own(&mut rows, self.shows, key, self.extras.unwrap_or(&none));
        }
        if back {
            rows.reverse();
        }
        rows
    }
}

pub fn as_seen(ids: &[i64], back: bool) -> Option<Vec<i64>> {
    let seen = |ids: &[i64]| if back { ids.iter().rev().copied().collect() } else { ids.to_vec() };
    (!ids.is_empty()).then(|| seen(ids))
}

pub fn counts(shows: &[Shelved]) -> Counts {
    let mut counts = Counts::default();
    let add = |into: &mut BTreeMap<String, i64>, status: ListStatus| {
        *into.entry(status.word().to_string()).or_default() += 1;
    };
    let (mut statuses, mut favourites) = (BTreeMap::new(), BTreeMap::new());
    for show in shows {
        if let Some(status) = show.status {
            counts.total += 1;
            add(&mut statuses, status);
        }
        if show.favourite {
            counts.favourites += 1;
            if let Some(status) = show.status {
                add(&mut favourites, status);
            }
        }
    }
    Counts { statuses, favourite_statuses: favourites, ..counts }
}

pub fn bare(counts: &Counts, shelf: &Shelf) -> bool {
    let plain = Shelf { sort: shelf.sort.clone(), ..Shelf::default() };
    counts.total == 0 && counts.favourites == 0 && *shelf == plain
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Line {
    Head { status: ListStatus, count: usize, folded: bool },
    Covers { from: usize, to: usize },
    Row(usize),
    End,
}

#[derive(Debug, Default, PartialEq)]
pub struct Laid {
    pub lines: Vec<Line>,
    pub ids: Vec<i64>,
}

pub fn lay(rows: &[usize], shows: &[Shelved], columns: Option<usize>, folds: Option<&BTreeSet<ListStatus>>) -> Laid {
    let mut laid = Laid::default();
    let put =
        |laid: &mut Laid, some: &[usize]| {
            let start = laid.ids.len();
            laid.ids.extend(some.iter().map(|at| shows[*at].id));
            match columns {
                Some(columns) => laid.lines.extend((0..some.len()).step_by(columns.max(1)).map(|from| Line::Covers {
                    from: start + from,
                    to: start + (from + columns.max(1)).min(some.len()),
                })),
                None => laid.lines.extend((0..some.len()).map(|at| Line::Row(start + at))),
            }
        };
    match folds {
        None => put(&mut laid, rows),
        Some(folds) => {
            for status in STATUSES {
                let own: Vec<usize> = rows.iter().copied().filter(|at| shows[*at].status == Some(status)).collect();
                if own.is_empty() {
                    continue;
                }
                let folded = folds.contains(&status);
                laid.lines.push(Line::Head { status, count: own.len(), folded });
                if !folded {
                    put(&mut laid, &own);
                }
            }
        }
    }
    if !laid.lines.is_empty() {
        laid.lines.push(Line::End);
    }
    laid
}

pub fn head_over(lines: &[Line], at: usize) -> Option<usize> {
    let upto = lines.get(..=at)?;
    upto.iter().rposition(|line| matches!(line, Line::Head { .. }))
}

pub fn next_head(lines: &[Line], at: usize) -> Option<usize> {
    let from = at + 1;
    let after = lines.get(from..)?.iter().position(|line| matches!(line, Line::Head { .. }))?;
    Some(from + after)
}

pub fn write_folds(folds: &BTreeSet<ListStatus>) -> String {
    folds.iter().map(|status| Place::status_name(*status)).collect::<Vec<_>>().join(",")
}

pub fn read_folds(text: &str) -> BTreeSet<ListStatus> {
    let known = |name: &str| STATUSES.into_iter().find(|status| Place::status_name(*status) == name);
    text.split(',').filter(|name| !name.is_empty()).filter_map(known).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::server::shows::ListStatus::{Completed, Current, Planning};

    fn show(id: i64, title: &str, status: ListStatus) -> Shelved {
        Shelved { id, title: title.into(), status: Some(status), ..Shelved::default() }
    }

    fn shows() -> Vec<Shelved> {
        vec![
            Shelved { format: Some("TV_SHORT".into()), score: 80, ..show(1, "Bee", Current) },
            Shelved { format: Some("MOVIE".into()), favourite: true, ..show(2, "ant", Completed) },
            Shelved { airing: Some("RELEASING".into()), score: 90, ..show(3, "Cat", Current) },
            Shelved { id: 4, title: "Only liked".into(), favourite: true, ..Shelved::default() },
        ]
    }

    fn ids(order: Option<&[i64]>, shelf: Shelf) -> Vec<i64> {
        let shows = shows();
        let sift = Sift { shows: &shows, order, found: None, shelf: &shelf, extras: None };
        sift.rows().into_iter().map(|at| shows[at].id).collect()
    }

    #[test]
    fn the_order_of_the_server_is_kept_and_new_shows_come_first() {
        assert_eq!(ids(Some(&[3, 1, 2]), Shelf::default()), [3, 1, 2]);
        assert_eq!(ids(Some(&[3, 2]), Shelf::default()), [1, 3, 2]);
        assert_eq!(ids(Some(&[3, 1, 2]), Shelf { sort: "-title".into(), ..Shelf::default() }), [2, 1, 3]);
    }

    #[test]
    fn what_only_the_server_can_sift_hides_the_others() {
        let shelf = Shelf { genres: vec!["Drama".into()], ..Shelf::default() };
        assert_eq!(ids(Some(&[2]), shelf.clone()), [2]);
        assert_eq!(for_server(&Shelf { status: Some(Current), text: "x".into(), ..shelf.clone() }).genres, ["Drama"]);
        assert_eq!(for_server(&Shelf { status: Some(Current), ..shelf }).status, None);
    }

    #[test]
    fn status_format_and_airing_are_sifted_here() {
        let order: Option<&[i64]> = Some(&[1, 2, 3, 4]);
        let with = |shelf: Shelf| ids(order, shelf);
        assert_eq!(with(Shelf { status: Some(Current), ..Shelf::default() }), [1, 3]);
        assert_eq!(with(Shelf { formats: vec!["OVA".into(), "TV".into()], ..Shelf::default() }), [1]);
        assert_eq!(with(Shelf { airing: true, ..Shelf::default() }), [3]);
        assert_eq!(with(Shelf { favourites: true, ..Shelf::default() }), [2, 4]);
    }

    #[test]
    fn without_the_server_the_list_still_sorts_itself() {
        let sorted = |sort: &str| ids(None, Shelf { sort: sort.into(), ..Shelf::default() });
        assert_eq!((sorted("title"), sorted("-title")), (vec![2, 1, 3], vec![3, 1, 2]));
        assert_eq!(sorted("score"), [3, 1, 2]);
        assert_eq!(sorted("status"), [1, 3, 2]);
    }

    #[test]
    fn a_new_list_keeps_the_order_on_screen_until_its_own_arrives() {
        for sort in ["", "-title"] {
            let shelf = || Shelf { sort: sort.into(), ..Shelf::default() };
            let shown = ids(Some(&[3, 1, 2]), shelf());
            let seen = as_seen(&shown, !sort.is_empty());
            assert_eq!(ids(seen.as_deref(), shelf()), shown);
        }
        assert_eq!(as_seen(&[], false), None);
    }

    #[test]
    fn a_column_of_our_own_sorts_too() {
        let extra = |id, year, on_pc| (id, Extra { id, season_year: Some(year), on_pc, ..Extra::default() });
        let extras = HashMap::from([extra(1, 2001, 0), extra(2, 2020, 4), extra(3, 2010, 1)]);
        let shows = shows();
        let sorted = |sort: &str| {
            let shelf = Shelf { sort: sort.into(), ..Shelf::default() };
            let sift =
                Sift { shows: &shows, order: Some(&[1, 2, 3]), found: None, shelf: &shelf, extras: Some(&extras) };
            sift.rows().into_iter().map(|at| shows[at].id).collect::<Vec<_>>()
        };
        assert_eq!((sorted("year"), sorted("-year"), sorted("pc")), (vec![2, 3, 1], vec![1, 3, 2], vec![2, 3, 1]));
    }

    #[test]
    fn a_sort_is_written_so_the_usual_one_stays_out_of_the_address() {
        assert_eq!((write_sort("watched", false), write_sort("score", true)), (String::new(), "-score".into()));
        assert_eq!(
            (read_sort(""), read_sort("-score"), read_sort("title")),
            (("watched", false), ("score", true), ("title", false))
        );
        assert_eq!(sort_words("-score"), "Your score, reversed");
        assert_eq!(sort_words("pc"), "On the PC");
    }

    #[test]
    fn counts_come_from_the_list_itself() {
        let counts = counts(&shows());
        assert_eq!((counts.total, counts.favourites), (3, 2));
        assert_eq!((counts.statuses["CURRENT"], counts.favourite_statuses["COMPLETED"]), (2, 1));
    }

    #[test]
    fn the_filters_stay_while_there_is_anything_to_filter() {
        let sorted = Shelf { sort: "title".into(), ..Shelf::default() };
        assert!(bare(&Counts::default(), &Shelf::default()) && bare(&Counts::default(), &sorted));
        assert!(!bare(&Counts { favourites: 1, ..Counts::default() }, &Shelf::default()));
        assert!(!bare(&Counts { total: 1, ..Counts::default() }, &Shelf::default()));
        assert!(!bare(&Counts::default(), &Shelf { favourites: true, ..Shelf::default() }));
        assert!(!bare(&Counts::default(), &Shelf { status: Some(Current), ..Shelf::default() }));
    }

    #[test]
    fn one_grid_has_a_heading_for_each_status_and_folds() {
        let shows = shows();
        let laid = lay(&[2, 1, 0], &shows, Some(1), Some(&BTreeSet::from([Completed])));
        assert_eq!(laid.ids, [3, 1]);
        assert_eq!(
            laid.lines,
            [
                Line::Head { status: Current, count: 2, folded: false },
                Line::Covers { from: 0, to: 1 },
                Line::Covers { from: 1, to: 2 },
                Line::Head { status: Completed, count: 1, folded: true },
                Line::End,
            ]
        );
        assert_eq!((head_over(&laid.lines, 2), next_head(&laid.lines, 0)), (Some(0), Some(3)));
        assert_eq!((head_over(&laid.lines, 4), next_head(&laid.lines, 3)), (Some(3), None));
        assert_eq!(lay(&[0, 1, 2], &shows, None, None).lines.len(), 4);
        assert!(lay(&[], &shows, Some(4), None).lines.is_empty());
    }

    #[test]
    fn folds_are_remembered_by_name() {
        let folds = BTreeSet::from([Completed, Planning]);
        assert_eq!(read_folds(&write_folds(&folds)), folds);
        assert!(read_folds("nonsense,,").is_empty());
    }
}
