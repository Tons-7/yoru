use crate::server::browse::{Studio, Wanted};
use crate::server::shows::{Facts, Page, Source};
use crate::state::places::{Browse, Place};

fn browse(wanted: Wanted, studio: &str) -> Place {
    Place::Browse(Browse { wanted, studio: studio.into(), ..Browse::default() })
}

pub fn genre(genre: &str) -> Place {
    browse(Wanted { genres: vec![genre.into()], ..Wanted::default() }, "")
}

pub fn studio(studio: &Studio) -> Option<Place> {
    (studio.id > 0).then(|| browse(Wanted { studio: studio.id, ..Wanted::default() }, &studio.name))
}

pub fn season(facts: &Facts) -> Option<Place> {
    let year = facts.year.filter(|year| *year > 0)?;
    Some(browse(Wanted { year, season: facts.season.clone(), ..Wanted::default() }, ""))
}

pub fn sites(page: &Page) -> Vec<(&'static str, String)> {
    let anilist = (page.source == Source::AniList).then_some(page.id);
    let mal = page.mal_id.filter(|mal| *mal > 0);
    [("AniList", anilist, "https://anilist.co/anime/"), ("MyAnimeList", mal, "https://myanimelist.net/anime/")]
        .into_iter()
        .filter_map(|(name, id, start)| Some((name, format!("{start}{}", id?))))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_filter_opens_browse_with_an_address_of_its_own() {
        let facts = Facts { season: "FALL".into(), year: Some(2023), ..Facts::default() };
        let places = [
            genre("Slice of Life"),
            studio(&Studio { id: 11, name: "MADHOUSE & co".into() }).unwrap(),
            season(&facts).unwrap(),
        ];
        for place in places {
            assert_eq!(Place::read(&place.address()).map(|read| read.address()), Some(place.address()));
        }
    }

    #[test]
    fn a_studio_without_a_number_and_a_show_without_a_year_open_nothing() {
        assert_eq!(studio(&Studio { id: 0, name: "Madhouse".into() }), None);
        assert_eq!(season(&Facts::default()), None);
    }

    #[test]
    fn only_known_sites_are_linked() {
        let page = Page { id: 21, source: Source::AniList, mal_id: Some(21), ..Page::default() };
        let names: Vec<_> = sites(&page).into_iter().map(|(name, _)| name).collect();
        assert_eq!(names, ["AniList", "MyAnimeList"]);
        let page = Page { id: -21, source: Source::MyAnimeList, mal_id: Some(21), ..Page::default() };
        assert_eq!(sites(&page), [("MyAnimeList", "https://myanimelist.net/anime/21".into())]);
    }
}
