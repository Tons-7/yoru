use serde::Deserialize;

use super::browse::Card;
use super::shows::ListStatus;
use super::{Answer, Client, Items, Reply, Route};

words! {
    Notice {
        Release = "release",
        Season = "season",
        Delay = "delay",
        Update = "update",
        Restore = "restore",
    }
}

shapes! {
    Aired {
        anime_id: i64,
        episode: i64,
        airing_at: i64,
        title: String,
        romaji: String,
        english: Option<String>,
        cover: Option<String>,
        cover_large: Option<String>,
        thumb: Option<String>,
        colour: Option<String>,
        format: Option<String>,
        on_list: bool,
        alerts: bool,
        progress: i64,
        behind: i64,
        watched: bool,
        out: bool,
        watch: bool,
        no_sites: bool,
        checked_at: i64,
        position: f64,
        duration: f64,
        delayed_from: i64,
        jst_weekday: String,
        show: Option<Card>,
    }

    Day { date: String, weekday: String, today: bool, items: Vec<Aired>, missing: bool }

    Schedule {
        items: Vec<Aired>,
        count: i64,
        start: i64,
        end: i64,
        partial: bool,
        days: Vec<Day>,
    }

    AlertShow {
        anime_id: i64,
        title: String,
        cover: Option<String>,
        status: String,
        next_episode: i64,
        next_airing_at: i64,
        start_date: String,
        because: String,
        list_status: Option<ListStatus>,
        progress: i64,
        score: i64,
        list_known: bool,
        favourite: Option<bool>,
    }

    Alerts { enabled: bool, shows: Vec<AlertShow>, airing_due: bool }

    Payload {
        now_at: i64,
        was_at: i64,
        updated: bool,
        version: String,
        through: i64,
        follows: i64,
        info_hash: String,
    }

    Note {
        id: i64,
        kind: Notice,
        anime_id: Option<i64>,
        episode: Option<i64>,
        title: String,
        body: String,
        payload: Payload,
        created_at: i64,
        read: bool,
        show: String,
        cover: Option<String>,
        film: bool,
    }

    Notes {
        items: Vec<Note>,
        unread: i64,
        last: i64,
        checking: bool,
        releases: String,
        list: String,
        files: String,
        alerts: String,
    }

    Held { anime_id: i64, episode: i64, title: String, cover: Option<String>, until: i64, wants: String }

    Preview {
        anime_id: i64,
        title: String,
        episode: i64,
        state: String,
        release: String,
        size: i64,
        reason: String,
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct Week {
    pub days: i64,
    pub minutes_east: i64,
    pub zone: String,
    pub start: i64,
    pub mine: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Which {
    All,
    Through(i64),
    These(Vec<i64>),
}

impl Which {
    fn of(&self, path: &str) -> Route {
        match self {
            Self::All => Route::to(path),
            Self::Through(last) => Route::to(path).with("through", last),
            Self::These(ids) => Route::to(path).list("id", ids),
        }
    }

    fn nothing(&self) -> bool {
        matches!(self, Self::These(ids) if ids.is_empty())
    }
}

impl Client {
    pub fn schedule(&self, week: &Week) -> Reply<Answer<Schedule>> {
        let route = Route::to("/api/schedule")
            .number("days", week.days)
            .with("tz", week.minutes_east)
            .text("zone", &week.zone)
            .number("start", week.start)
            .flag("mine", week.mine, "true");
        self.look(route)
    }

    pub fn alerts(&self) -> Reply<Alerts> {
        self.get("/api/alerts")
    }

    pub fn notes(&self, limit: i64, unread: bool) -> Reply<Notes> {
        self.get(Route::to("/api/notifications").number("limit", limit).flag("unread", unread, "true"))
    }

    pub fn read_notes(&self, which: &Which) -> Reply<()> {
        if which.nothing() {
            return Ok(());
        }
        self.poke::<super::shows::Done>(which.of("/api/notifications/read")).map(|_| ())
    }

    pub fn remove_notes(&self, which: &Which) -> Reply<i64> {
        #[derive(Deserialize)]
        struct Told {
            #[serde(default)]
            removed: i64,
        }
        if which.nothing() {
            return Ok(0);
        }
        Ok(self.delete::<Told>(which.of("/api/notifications"))?.removed)
    }

    pub fn held_releases(&self) -> Reply<Vec<Held>> {
        Ok(self.get::<Items<Held>>("/api/releases/waiting")?.items)
    }

    pub fn take_held_release(&self, id: i64, episode: i64) -> Reply<()> {
        self.poke::<super::shows::Done>(format!("/api/releases/waiting/{id}/{episode}")).map(|_| ())
    }

    pub fn preview_downloads(&self) -> Reply<Vec<Preview>> {
        Ok(self.within(300).poke::<Items<Preview>>("/api/releases/preview")?.items)
    }
}
