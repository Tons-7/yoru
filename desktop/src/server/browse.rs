use std::collections::BTreeMap;

use serde::Deserialize;

use super::library::Shelved;
use super::shows::{Airing, Date, ListStatus, Page};
use super::{Answer, Client, Items, Reply, Results, Route};

shapes! {
    Studio { id: i64, name: String }

    Names { romaji: String, english: String, native: String, user_preferred: String }

    Pictures { extra_large: String, large: String, medium: String, color: String }

    Studios { nodes: Vec<Studio> }

    Tagged { name: String }

    Trailer { id: String, site: String }

    Media {
        id: i64,
        id_mal: Option<i64>,
        title: Names,
        format: String,
        status: String,
        episodes: Option<i64>,
        duration: Option<i64>,
        season: String,
        season_year: Option<i64>,
        description: String,
        source: String,
        genres: Vec<String>,
        synonyms: Vec<String>,
        average_score: Option<i64>,
        mean_score: Option<i64>,
        popularity: Option<i64>,
        favourites: Option<i64>,
        trending: Option<i64>,
        country_of_origin: String,
        is_adult: bool,
        cover_image: Pictures,
        banner_image: String,
        start_date: Date,
        end_date: Date,
        studios: Studios,
        tags: Vec<Tagged>,
        trailer: Option<Trailer>,
        next_airing_episode: Option<Airing>,
    }

    Card {
        id: i64,
        title: String,
        romaji: String,
        english: Option<String>,
        cover: Option<String>,
        cover_large: Option<String>,
        thumb: Option<String>,
        banner: Option<String>,
        color: Option<String>,
        format: Option<String>,
        status: Option<String>,
        episodes: Option<i64>,
        season: Option<String>,
        season_year: Option<i64>,
        score: Option<i64>,
        popularity: Option<i64>,
        #[serde(rename = "Genres", alias = "genres")]
        genres: Vec<String>,
        description: Option<String>,
        on_list: bool,
        progress: i64,
        list_status: Option<ListStatus>,
        alert_on: Option<bool>,
        favourite: Option<bool>,
        mal_id: Option<i64>,
        next_episode: i64,
        next_airing_at: i64,
        start_date: String,
        end_date: String,
        duration: Option<i64>,
        studios: Vec<Studio>,
        art: Option<Drawn>,
    }

    Drawn { url: String, kind: String }

    SeasonName { season: String, year: i64 }

    Discover {
        items: Vec<Card>,
        sort: String,
        page: i64,
        has_more: bool,
        sorts: Vec<String>,
        season: SeasonName,
    }

    Found {
        items: Vec<Card>,
        page: i64,
        has_more: bool,
        japanese_order: bool,
        total: Option<i64>,
        studio: Option<Studio>,
    }

    Count { count: i64, capped: bool }

    Tag { name: String, category: String, is_adult: bool }

    Filters {
        genres: Vec<String>,
        tags: Vec<Tag>,
        formats: Vec<String>,
        statuses: Vec<String>,
        seasons: Vec<String>,
        sorts: Vec<String>,
        years: Vec<i64>,
        current: SeasonName,
        partial: bool,
    }

    Like { items: Vec<Card>, source: String, genres: Vec<String> }

    Corpus { anime: i64, titles: i64, dead: i64, indexed: i64, new_data: BTreeMap<String, i64> }
}

impl Drawn {
    pub fn key(&self) -> Option<&str> {
        (self.kind == "key").then_some(self.url.as_str())
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct Wanted {
    pub text: String,
    pub genres: Vec<String>,
    pub tags: Vec<String>,
    pub year: i64,
    pub season: String,
    pub formats: Vec<String>,
    pub statuses: Vec<String>,
    pub sort: String,
    pub studio: i64,
    pub adult: bool,
}

impl Pictures {
    pub fn best(&self) -> &str {
        [&self.extra_large, &self.large, &self.medium].into_iter().find(|url| !url.is_empty()).map_or("", |url| url)
    }
}

impl Trailer {
    pub fn link(&self) -> String {
        match self.site.to_ascii_lowercase().as_str() {
            "youtube" if !self.id.is_empty() => format!("https://www.youtube.com/watch?v={}", self.id),
            "dailymotion" if !self.id.is_empty() => format!("https://www.dailymotion.com/video/{}", self.id),
            _ => String::new(),
        }
    }
}

impl Wanted {
    fn asked(&self, path: &str) -> Route {
        Route::to(path)
            .text("q", &self.text)
            .list("genres", &self.genres)
            .list("tags", &self.tags)
            .number("year", self.year)
            .text("season", &self.season)
            .list("formats", &self.formats)
            .list("statuses", &self.statuses)
            .number("studio", self.studio)
            .flag("adult", self.adult, "true")
    }
}

impl Client {
    pub fn discover(&self, sort: &str, page: i64, per_page: i64) -> Reply<Answer<Discover>> {
        self.look(Route::to("/api/discover").text("sort", sort).number("page", page).number("perPage", per_page))
    }

    pub fn picked_for_you(&self) -> Reply<Answer<Vec<Card>>> {
        self.cards("/api/home/for-you")
    }

    pub fn sequels(&self) -> Reply<Answer<Vec<Card>>> {
        self.cards("/api/home/sequels")
    }

    fn cards(&self, path: &str) -> Reply<Answer<Vec<Card>>> {
        Ok(self.look::<Items<Card>>(path)?.map(|page| page.items))
    }

    pub fn card(&self, id: i64) -> Reply<Answer<Card>> {
        self.look(format!("/api/anime/{id}/card"))
    }

    pub fn like_this(&self, id: i64, limit: i64) -> Reply<Answer<Like>> {
        self.look(Route::to("/api/recommend").with("anime", id).number("limit", limit))
    }

    pub fn browse(&self, wanted: &Wanted, page: i64, per_page: i64) -> Reply<Answer<Found>> {
        self.look(
            wanted.asked("/api/browse").text("sort", &wanted.sort).number("page", page).number("perPage", per_page),
        )
    }

    pub fn browse_count(&self, wanted: &Wanted) -> Reply<Count> {
        self.once().get(wanted.asked("/api/browse/count"))
    }

    pub fn studios(&self, text: &str) -> Reply<Vec<Studio>> {
        #[derive(Deserialize)]
        struct Named {
            #[serde(default)]
            studios: Vec<Studio>,
        }
        Ok(self.get::<Named>(Route::to("/api/studios").with("q", text))?.studios)
    }

    pub fn filters(&self) -> Reply<Answer<Filters>> {
        self.look("/api/filters")
    }

    pub fn search(&self, text: &str, limit: i64) -> Reply<Answer<Vec<Media>>> {
        let told: Answer<Results<Media>> =
            self.look(Route::to("/api/search").with("q", text).number("limit", limit))?;
        Ok(told.map(|page| page.results))
    }

    pub fn search_mine(&self, text: &str, limit: i64) -> Reply<Vec<Shelved>> {
        Ok(self.get::<Results<Shelved>>(Route::to("/api/search/local").with("q", text).number("limit", limit))?.results)
    }

    pub fn random(&self, genres: &[String], format: &str, year: i64) -> Reply<Page> {
        let route = Route::to("/api/random").list("genres", genres).text("format", format).number("year", year);
        let answer = self.raw(route.as_ref())?;
        super::shows::read_page(&answer.bytes).map_err(|err| super::Fault::unreadable("/api/random", &err))
    }

    pub fn corpus(&self) -> Reply<Corpus> {
        self.get("/api/corpus")
    }
}
