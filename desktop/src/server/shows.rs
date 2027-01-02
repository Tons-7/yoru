use serde::Deserialize;
use serde_json::{Value, json};

use super::browse::{Drawn, Media, Studio};
use super::{Answer, Client, Reply, Route};

words! {
    ListStatus {
        Current = "CURRENT",
        Planning = "PLANNING",
        Completed = "COMPLETED",
        Paused = "PAUSED",
        Dropped = "DROPPED",
        Repeating = "REPEATING",
    }

    Source {
        AniList = "anilist",
        MyAnimeList = "myanimelist",
        Corpus = "corpus",
    }
}

shapes! {
    Date { year: Option<i64>, month: Option<i64>, day: Option<i64> }

    Airing { episode: i64, airing_at: i64 }

    Resume {
        ep_key: String,
        episode: Option<i64>,
        position: f64,
        duration: Option<f64>,
        percent: f64,
        watched: bool,
        last_played: i64,
    }

    Bookmark { favourite: bool, hidden: bool, note: String }

    Follow { on: bool, because: String, wanted: i64, tracked: bool, instead: i64 }

    Synced { anilist: bool, mal: bool }

    Delay { episode: i64, was_at: i64, now_at: i64 }

    Page {
        id: i64,
        source: Source,
        title: String,
        on_list: bool,
        progress: i64,
        mal_id: Option<i64>,
        episodes: Option<i64>,
        status: Option<String>,
        cover: Option<String>,
        partial: bool,
        list_status: Option<ListStatus>,
        episode_count: Option<i64>,
        repeat: i64,
        score: i64,
        bookmark: Bookmark,
        notify: Follow,
        resume: Option<Resume>,
        delay: Option<Delay>,
        airing_due: bool,
        sync: Option<Synced>,
        art: Option<Drawn>,
        #[serde(skip)]
        facts: Facts,
    }

    Facts {
        id: i64,
        mal_id: Option<i64>,
        romaji: String,
        english: String,
        native: String,
        synonyms: Vec<String>,
        format: String,
        status: String,
        episodes: Option<i64>,
        minutes: Option<i64>,
        season: String,
        year: Option<i64>,
        description: String,
        origin: String,
        genres: Vec<String>,
        tags: Vec<String>,
        studios: Vec<Studio>,
        score: Option<i64>,
        popularity: Option<i64>,
        favourites: Option<i64>,
        country: String,
        adult: bool,
        cover: String,
        color: String,
        banner: String,
        start: Date,
        end: Date,
        trailer: String,
        next: Option<Airing>,
        link: String,
    }

    MalFacts {
        mal_id: i64,
        romaji: String,
        english: String,
        native: String,
        synonyms: Vec<String>,
        format: String,
        status: String,
        episodes: i64,
        duration: i64,
        season: String,
        season_year: i64,
        average_score: i64,
        members: i64,
        favourites: i64,
        description: String,
        cover: String,
        trailer: String,
        genres: Vec<String>,
        studios: Vec<String>,
        source: String,
        url: String,
    }

    CorpusFacts {
        id: i64,
        mal_id: i64,
        format: String,
        episodes: i64,
        year: i64,
        season: String,
        romaji: String,
        titles: Vec<String>,
    }

    Voice { id: i64, name: String, image: String, language: String }

    Character { id: i64, name: String, image: String, role: String, favorites: i64, voices: Vec<Voice> }

    Theme { title: String, artist: String, episodes: String }

    Credit { id: i64, name: String, role: String, image: String }

    Extra {
        openings: Vec<Theme>,
        endings: Vec<Theme>,
        staff: Vec<Credit>,
        trailer: String,
        staff_missing: bool,
    }

    Season {
        id: i64,
        ordinal: i64,
        kind: String,
        title: String,
        romaji: String,
        english: Option<String>,
        cover: Option<String>,
        episodes: Option<i64>,
        year: Option<i64>,
        format: Option<String>,
        status: Option<String>,
        list_status: Option<ListStatus>,
        progress: i64,
        on_list: bool,
        alerts: bool,
    }

    Franchise { root_id: i64, seasons: Vec<Season>, related: Vec<Season>, incomplete: bool }

    SeasonPlace { season: i64, total: i64 }

    Listed { anime_id: i64, status: ListStatus, removed: bool, notify: Option<Follow> }

    Scored { anime_id: i64, score: i64 }

    Done { ok: bool }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Marks {
    pub favourite: Option<bool>,
    pub hidden: Option<bool>,
    pub note: Option<String>,
}

#[derive(Deserialize)]
struct Told {
    #[serde(flatten)]
    page: Page,
    #[serde(default)]
    anime: Value,
}

fn above(n: i64) -> Option<i64> {
    (n > 0).then_some(n)
}

impl From<Media> for Facts {
    fn from(media: Media) -> Self {
        let trailer = media.trailer.as_ref().map(|t| t.link()).unwrap_or_default();
        Self {
            id: media.id,
            mal_id: media.id_mal,
            romaji: media.title.romaji,
            english: media.title.english,
            native: media.title.native,
            synonyms: media.synonyms,
            format: media.format,
            status: media.status,
            episodes: media.episodes,
            minutes: media.duration,
            season: media.season,
            year: media.season_year.or(media.start_date.year),
            description: media.description,
            origin: media.source,
            genres: media.genres,
            tags: media.tags.into_iter().map(|t| t.name).collect(),
            studios: media.studios.nodes,
            score: media.average_score.or(media.mean_score),
            popularity: media.popularity,
            favourites: media.favourites,
            country: media.country_of_origin,
            adult: media.is_adult,
            cover: media.cover_image.best().to_string(),
            color: media.cover_image.color,
            banner: media.banner_image,
            start: media.start_date,
            end: media.end_date,
            trailer,
            next: media.next_airing_episode,
            link: format!("https://anilist.co/anime/{}", media.id),
        }
    }
}

impl From<MalFacts> for Facts {
    fn from(told: MalFacts) -> Self {
        Self {
            id: -told.mal_id,
            mal_id: above(told.mal_id),
            romaji: told.romaji,
            english: told.english,
            native: told.native,
            synonyms: told.synonyms,
            format: told.format,
            status: told.status,
            episodes: above(told.episodes),
            minutes: above(told.duration),
            season: told.season,
            year: above(told.season_year),
            description: told.description,
            origin: told.source,
            genres: told.genres,
            studios: told.studios.into_iter().map(|name| Studio { id: 0, name }).collect(),
            score: above(told.average_score),
            popularity: above(told.members),
            favourites: above(told.favourites),
            cover: told.cover,
            trailer: told.trailer,
            link: told.url,
            ..Self::default()
        }
    }
}

impl From<CorpusFacts> for Facts {
    fn from(told: CorpusFacts) -> Self {
        Self {
            id: told.id,
            mal_id: above(told.mal_id),
            romaji: told.romaji,
            synonyms: told.titles,
            format: told.format,
            episodes: above(told.episodes),
            season: told.season,
            year: above(told.year),
            ..Self::default()
        }
    }
}

fn facts(source: Source, told: Value) -> Result<Facts, serde_json::Error> {
    match source {
        Source::MyAnimeList => Ok(serde_json::from_value::<MalFacts>(told)?.into()),
        Source::Corpus => Ok(serde_json::from_value::<CorpusFacts>(told)?.into()),
        _ => Ok(serde_json::from_value::<Media>(told)?.into()),
    }
}

impl Told {
    fn page(self) -> Result<Page, serde_json::Error> {
        let told = if self.anime.is_null() { json!({}) } else { self.anime };
        let mut page = self.page;
        page.facts = facts(page.source, told)?;
        Ok(page)
    }
}

pub fn read_page(bytes: &[u8]) -> Result<Page, serde_json::Error> {
    super::read::<Told>(bytes)?.page()
}

impl Client {
    pub fn show(&self, id: i64) -> Reply<Answer<Page>> {
        let route = format!("/api/anime/{id}");
        let told: Answer<Told> = self.look(&route)?;
        let Answer { value, saved, refreshing, live } = told;
        let value = value.page().map_err(|err| super::Fault::unreadable(&route, &err))?;
        Ok(Answer { value, saved, refreshing, live })
    }

    pub fn show_from_mal(&self, mal_id: i64) -> Reply<i64> {
        #[derive(Deserialize)]
        struct Found {
            id: i64,
        }
        Ok(self.get::<Found>(Route::to("/api/anime/from-mal").with("id", mal_id))?.id)
    }

    pub fn characters(&self, id: i64) -> Reply<Answer<Vec<Character>>> {
        let told: Answer<super::Items<Character>> = self.look(format!("/api/anime/{id}/characters"))?;
        Ok(told.map(|page| page.items))
    }

    pub fn extra(&self, id: i64) -> Reply<Answer<Extra>> {
        self.look(format!("/api/anime/{id}/extra"))
    }

    pub fn franchise(&self, id: i64) -> Reply<Answer<Franchise>> {
        self.look(Route::to("/api/franchise").with("id", id))
    }

    pub fn season_place(&self, id: i64) -> Reply<SeasonPlace> {
        self.get(Route::to("/api/seasons").with("id", id))
    }

    pub fn set_status(&self, id: i64, status: ListStatus, score: Option<i64>, only_new: bool) -> Reply<Listed> {
        let mut body = json!({ "animeId": id, "status": status, "onlyNew": only_new });
        if let Some(score) = score {
            body["score"] = score.into();
        }
        self.post("/api/status", body)
    }

    pub fn remove_from_list(&self, id: i64) -> Reply<Listed> {
        self.within(60).delete(format!("/api/status/{id}"))
    }

    pub fn undo_add_to_list(&self, id: i64, followed: bool) -> Reply<Listed> {
        let alert = if followed { "followed" } else { "plain" };
        self.within(60).delete(format!("/api/status/{id}?undo={alert}"))
    }

    pub fn set_score(&self, id: i64, score: i64) -> Reply<Scored> {
        self.post("/api/score", json!({ "animeId": id, "score": score }))
    }

    pub fn set_marks(&self, id: i64, marks: &Marks) -> Reply<Done> {
        let mut body = json!({ "animeId": id });
        if let Some(favourite) = marks.favourite {
            body["favourite"] = favourite.into();
        }
        if let Some(hidden) = marks.hidden {
            body["hidden"] = hidden.into();
        }
        if let Some(note) = &marks.note {
            body["note"] = note.as_str().into();
        }
        self.post("/api/bookmarks", body)
    }

    pub fn set_alerts(&self, id: i64, on: bool) -> Reply<Follow> {
        self.post(format!("/api/anime/{id}/notify"), json!({ "on": on }))
    }

    pub fn want_episode(&self, id: i64, episode: i64) -> Reply<Follow> {
        self.post(format!("/api/anime/{id}/want"), json!({ "episode": episode }))
    }
}
