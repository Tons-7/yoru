use crate::server::Route;
use crate::server::browse::Wanted;
use crate::server::library::{LocalKind, Shelf};
use crate::server::rooms::RoomLink;
use crate::server::shows::ListStatus;
use crate::system::link::SCHEME;

pub const LONGEST: usize = 4096;
pub const MOST_TYPED: usize = 200;
const MOST_CHOICES: usize = 60;
const LONGEST_WORD: usize = 80;
const LAST_YEAR: i64 = 9999;
const FAVOURITES: &str = "favourites";

const STATUSES: [(ListStatus, &str); 6] = [
    (ListStatus::Current, "Watching"),
    (ListStatus::Planning, "Plan to watch"),
    (ListStatus::Repeating, "Rewatching"),
    (ListStatus::Paused, "On hold"),
    (ListStatus::Completed, "Completed"),
    (ListStatus::Dropped, "Dropped"),
];

const SEASONS: [(&str, &str); 4] = [("WINTER", "Winter"), ("SPRING", "Spring"), ("SUMMER", "Summer"), ("FALL", "Fall")];

#[derive(Clone, Debug, PartialEq)]
pub enum Place {
    Home,
    Show(i64),
    Watch(Watch),
    Browse(Browse),
    Schedule(Schedule),
    Library(Library),
    History(History),
    Local(Local),
    Statistics,
    Downloads(Downloads),
    Notifications,
    Settings(Settings),
    Setup(Step),
    Person(i64),
    Character(i64),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Watch {
    pub show: i64,
    pub episode: i64,
    pub release: String,
    pub room: Option<RoomLink>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Browse {
    pub wanted: Wanted,
    pub studio: String,
    pub page: i64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Schedule {
    pub view: When,
    pub range: Range,
    pub day: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum When {
    #[default]
    LastUsed,
    Out,
    Coming,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Range {
    Day,
    #[default]
    ThreeDays,
    Week,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Library {
    pub shelf: Shelf,
    pub page: i64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct History {
    pub text: String,
    pub page: i64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Local {
    pub kind: LocalKind,
    pub page: i64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Downloads {
    pub this_device: bool,
    pub free_up: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Settings {
    pub tab: Option<Tab>,
    pub row: String,
    pub text: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Tab {
    New,
    Playback,
    Language,
    Sound,
    Quality,
    Appearance,
    Accounts,
    Library,
    Notifications,
    Downloads,
    Storage,
    Devices,
    Computer,
    About,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Step {
    #[default]
    Welcome,
    Sources,
    Account,
    Watching,
    Storage,
    Computer,
    Done,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Section {
    Home,
    Library,
    Browse,
    Schedule,
    Downloads,
    Settings,
}

impl Place {
    pub fn read(address: &str) -> Option<Self> {
        let address = address.trim();
        if address.len() > LONGEST {
            return None;
        }
        let inside = inside(address)?;
        let inside = inside.split_once('#').map_or(inside, |(before, _)| before);
        let (path, asked) = inside.split_once('?').unwrap_or((inside, ""));
        let asked = Asked::read(asked);
        let mut parts = path.split('/').filter(|part| !part.is_empty());
        let name = parts.next().unwrap_or_default().to_ascii_lowercase();
        let (first, second) = (parts.next(), parts.next());
        if parts.next().is_some() {
            return None;
        }
        Some(match (name.as_str(), first, second) {
            ("", None, None) => Self::Home,
            ("anime", Some(show), None) => Self::Show(show_id(show)?),
            ("watch", Some(show), episode) => Self::Watch(Watch::asked(show_id(show)?, episode, &asked)?),
            ("person", Some(id), None) => Self::Person(own_id(id)?),
            ("character", Some(id), None) => Self::Character(own_id(id)?),
            ("browse" | "search", None, None) => Self::Browse(Browse::asked(&asked)),
            ("schedule", None, None) => Self::Schedule(Schedule::asked(&asked)),
            ("recent", None, None) => Self::Schedule(Schedule { view: When::Out, ..Default::default() }),
            ("library", None, None) if asked.get("view") == "history" => Self::History(History::asked(&asked)),
            ("library", None, None) => Self::Library(Library::asked(&asked)),
            ("history", None, None) => Self::History(History::asked(&asked)),
            ("local", None, None) => Self::Local(Local::asked(&asked)),
            ("stats" | "you", None, None) => Self::Statistics,
            ("downloads", None, None) => {
                Self::Downloads(Downloads { this_device: asked.get("on") == "phone", free_up: asked.on("free") })
            }
            ("saved", _, None) => Self::Downloads(Downloads { this_device: true, free_up: false }),
            ("notifications", None, None) => Self::Notifications,
            ("settings", None, None) => Self::Settings(Settings::asked(&asked)),
            ("setup", None, None) => Self::Setup(Step::read(asked.get("step"))),
            _ => return None,
        })
    }

    pub fn address(&self) -> String {
        let to = |path: &str| Route::to(path);
        let route = match self {
            Self::Home => to("/"),
            Self::Show(id) => to(&format!("/anime/{id}")),
            Self::Watch(watch) => to(&format!("/watch/{}/{}", watch.show, watch.episode))
                .maybe("together", watch.room.as_ref().map(RoomLink::text))
                .text("hash", &watch.release),
            Self::Browse(browse) => browse.route(),
            Self::Schedule(schedule) => schedule.route(),
            Self::Library(library) => library.route(),
            Self::History(History { text, page }) => {
                to("/library").with("view", "history").text("q", text).number("page", *page)
            }
            Self::Local(Local { kind, page }) => to("/local")
                .flag("unmatched", *kind == LocalKind::Unmatched, "1")
                .flag("missing", *kind == LocalKind::Missing, "1")
                .number("page", *page),
            Self::Statistics => to("/stats"),
            Self::Downloads(Downloads { this_device: true, .. }) => to("/saved"),
            Self::Downloads(downloads) => to("/downloads").flag("free", downloads.free_up, "1"),
            Self::Notifications => to("/notifications"),
            Self::Settings(Settings { tab, row, text }) => {
                to("/settings").maybe("tab", tab.map(Tab::word)).text("row", row).text("q", text)
            }
            Self::Setup(Step::Welcome) => to("/setup"),
            Self::Setup(step) => to("/setup").with("step", step.word()),
            Self::Person(id) => to(&format!("/person/{id}")),
            Self::Character(id) => to(&format!("/character/{id}")),
        };
        route.as_ref().to_string()
    }

    pub fn link(&self) -> String {
        format!("{SCHEME}:/{}", self.address())
    }

    pub fn title(&self) -> String {
        match self {
            Self::Home => "Home".into(),
            Self::Show(_) => "Show".into(),
            Self::Watch(watch) => format!("Episode {}", watch.episode),
            Self::Browse(browse) => browse.title(),
            Self::Schedule(Schedule { view: When::Out, .. }) => "Out now".into(),
            Self::Schedule(Schedule { view: When::Coming, .. }) => "Coming up".into(),
            Self::Schedule(_) => "Schedule".into(),
            Self::Library(library) => library.title(),
            Self::History(_) => "History".into(),
            Self::Local(_) => "Local files".into(),
            Self::Statistics => "Statistics".into(),
            Self::Downloads(_) => "Downloads".into(),
            Self::Notifications => "Notifications".into(),
            Self::Settings(settings) => settings.tab.map_or("Settings", Tab::title).into(),
            Self::Setup(_) => "Setup".into(),
            Self::Person(_) => "Person".into(),
            Self::Character(_) => "Character".into(),
        }
    }

    pub fn icon(&self) -> &'static str {
        match self {
            Self::Home => "house",
            Self::Show(_) => "film",
            Self::Watch(_) => "play",
            Self::Browse(_) => "compass",
            Self::Schedule(_) => "calendar-days",
            Self::Library(_) => "library",
            Self::History(_) => "clock",
            Self::Local(_) => "folder",
            Self::Statistics => "chart-column",
            Self::Downloads(_) => "download",
            Self::Notifications => "bell",
            Self::Settings(_) | Self::Setup(_) => "settings",
            Self::Person(_) | Self::Character(_) => "user",
        }
    }

    pub fn section(&self) -> Option<Section> {
        Some(match self {
            Self::Home => Section::Home,
            Self::Library(_) | Self::History(_) | Self::Local(_) => Section::Library,
            Self::Browse(_) => Section::Browse,
            Self::Schedule(_) => Section::Schedule,
            Self::Downloads(_) => Section::Downloads,
            Self::Settings(_) => Section::Settings,
            _ => return None,
        })
    }

    pub fn same_page(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Show(a), Self::Show(b)) | (Self::Person(a), Self::Person(b)) => a == b,
            (Self::Character(a), Self::Character(b)) => a == b,
            (Self::Watch(a), Self::Watch(b)) => (a.show, a.episode) == (b.show, b.episode),
            _ => std::mem::discriminant(self) == std::mem::discriminant(other),
        }
    }

    pub fn takes_place_of(&self, old: &Self) -> bool {
        match (self, old) {
            (Self::Browse(new), Self::Browse(old)) => {
                let typed = Wanted { text: old.wanted.text.clone(), ..new.wanted.clone() };
                new.wanted.text != old.wanted.text && typed == old.wanted
            }
            (Self::Library(new), Self::Library(old)) => {
                let typed = Shelf { text: old.shelf.text.clone(), ..new.shelf.clone() };
                new.shelf.text != old.shelf.text && typed == old.shelf
            }
            (Self::History(new), Self::History(old)) => new.text != old.text,
            (Self::Local(new), Self::Local(old)) => new.kind != old.kind,
            (Self::Setup(new), Self::Setup(old)) => new == old,
            _ => self.section().is_some() && self.section() == old.section(),
        }
    }

    pub fn status_name(status: ListStatus) -> &'static str {
        STATUSES.iter().find(|(known, _)| *known == status).map_or("", |(_, name)| name)
    }
}

impl Section {
    pub const ALL: [Self; 6] =
        [Self::Home, Self::Library, Self::Browse, Self::Schedule, Self::Downloads, Self::Settings];

    pub fn place(self) -> Place {
        match self {
            Self::Home => Place::Home,
            Self::Library => Place::Library(Library::default()),
            Self::Browse => Place::Browse(Browse::default()),
            Self::Schedule => Place::Schedule(Schedule::default()),
            Self::Downloads => Place::Downloads(Downloads::default()),
            Self::Settings => Place::Settings(Settings::default()),
        }
    }
}

impl Watch {
    pub fn new(show: i64, episode: i64) -> Self {
        Self { show, episode, ..Default::default() }
    }

    fn asked(show: i64, episode: Option<&str>, asked: &Asked) -> Option<Self> {
        let episode = episode.map_or(Some(1), |n| n.parse::<u32>().ok())?;
        Some(Self {
            show,
            episode: i64::from(episode).max(1),
            release: hash(asked.get("hash")),
            room: RoomLink::read(asked.get("together")),
        })
    }
}

impl Browse {
    fn asked(asked: &Asked) -> Self {
        let studio = asked.number("studio");
        Self {
            wanted: Wanted {
                text: typed(asked.get("q")),
                genres: asked.list("genres"),
                tags: asked.list("tags"),
                year: asked.year(),
                season: season(asked.get("season")),
                formats: asked.list("formats"),
                statuses: asked.list("statuses"),
                sort: word(asked.get("sort")),
                studio,
                adult: false,
            },
            studio: if studio > 0 { typed(asked.get("studioName")) } else { String::new() },
            page: asked.page(),
        }
    }

    fn route(&self) -> Route {
        let wanted = &self.wanted;
        Route::to("/browse")
            .text("q", &wanted.text)
            .list("genres", &wanted.genres)
            .list("tags", &wanted.tags)
            .list("formats", &wanted.formats)
            .list("statuses", &wanted.statuses)
            .number("studio", wanted.studio)
            .text("studioName", &self.studio)
            .number("year", wanted.year)
            .text("season", &wanted.season)
            .text("sort", &wanted.sort)
            .number("page", self.page)
    }

    fn title(&self) -> String {
        let Wanted { text, genres, tags, year, season, .. } = &self.wanted;
        let season = SEASONS.iter().find(|(word, _)| word == season).map(|(_, name)| name);
        match (season, genres.as_slice(), tags.as_slice()) {
            _ if !text.is_empty() => text.clone(),
            _ if !self.studio.is_empty() => self.studio.clone(),
            _ if self.wanted.studio > 0 => "Studio".into(),
            (Some(season), _, _) if *year > 0 => format!("{season} {year}"),
            (_, [only], []) | (_, [], [only]) => only.clone(),
            _ => "Browse".into(),
        }
    }
}

impl Schedule {
    fn asked(asked: &Asked) -> Self {
        let view = match asked.get("view") {
            "out" | "recent" => When::Out,
            "coming" => When::Coming,
            _ => When::LastUsed,
        };
        let range = match asked.get("range") {
            "24" => Range::Day,
            "168" => Range::Week,
            _ => Range::ThreeDays,
        };
        Self { view, range, day: day(asked.get("day")) }
    }

    fn route(&self) -> Route {
        let view = match self.view {
            When::LastUsed => "",
            When::Out => "out",
            When::Coming => "coming",
        };
        let route = Route::to("/schedule").text("view", view);
        let route = if self.range == Range::ThreeDays { route } else { route.number("range", self.range.hours()) };
        route.text("day", &self.day)
    }
}

impl Range {
    pub fn hours(self) -> i64 {
        match self {
            Self::Day => 24,
            Self::ThreeDays => 72,
            Self::Week => 168,
        }
    }
}

impl Library {
    fn asked(asked: &Asked) -> Self {
        let status = asked.get("status");
        Self {
            shelf: Shelf {
                status: Some(ListStatus::from(status)).filter(|status| *status != ListStatus::Other),
                text: typed(asked.get("q")),
                sort: word(asked.get("sort")),
                favourites: status == FAVOURITES || asked.on("fav"),
                formats: known(asked.list("format").iter().map(|text| word(text))),
                airing: asked.on("airing"),
                on_disk: asked.on("disk"),
                years: asked.years(),
                seasons: known(asked.list("season").iter().map(|text| season(text))),
                genres: asked.list("genre"),
            },
            page: asked.page(),
        }
    }

    fn route(&self) -> Route {
        let shelf = &self.shelf;
        Route::to("/library")
            .maybe("status", shelf.status)
            .text("q", &shelf.text)
            .text("sort", &shelf.sort)
            .flag("fav", shelf.favourites, "1")
            .list("format", &shelf.formats)
            .list("season", &shelf.seasons)
            .list("year", &shelf.years)
            .list("genre", &shelf.genres)
            .flag("airing", shelf.airing, "1")
            .flag("disk", shelf.on_disk, "1")
            .number("page", self.page)
    }

    fn title(&self) -> String {
        match (self.shelf.status, self.shelf.favourites) {
            (Some(status), _) => format!("Library · {}", Place::status_name(status)),
            (None, true) => "Library · Favourites".into(),
            (None, false) => "Library".into(),
        }
    }
}

impl History {
    fn asked(asked: &Asked) -> Self {
        Self { text: typed(asked.get("q")), page: asked.page() }
    }
}

impl Local {
    fn asked(asked: &Asked) -> Self {
        let kind = match (asked.on("unmatched"), asked.on("missing")) {
            (true, _) => LocalKind::Unmatched,
            (false, true) => LocalKind::Missing,
            (false, false) => LocalKind::All,
        };
        Self { kind, page: asked.page() }
    }
}

impl Default for Local {
    fn default() -> Self {
        Self { kind: LocalKind::All, page: 0 }
    }
}

impl Settings {
    pub fn on(tab: Tab) -> Self {
        Self { tab: Some(tab), ..Default::default() }
    }

    fn asked(asked: &Asked) -> Self {
        let tab = Tab::read(asked.get("tab"));
        let signed_in = !asked.get("connected").is_empty();
        Self {
            tab: tab.or(signed_in.then_some(Tab::Accounts)),
            row: word(asked.get("row")),
            text: typed(asked.get("q")),
        }
    }
}

impl Tab {
    pub const ALL: [Self; 14] = [
        Self::New,
        Self::Playback,
        Self::Language,
        Self::Sound,
        Self::Quality,
        Self::Appearance,
        Self::Accounts,
        Self::Library,
        Self::Notifications,
        Self::Downloads,
        Self::Storage,
        Self::Devices,
        Self::Computer,
        Self::About,
    ];

    pub fn word(self) -> &'static str {
        match self {
            Self::New => "New",
            Self::Playback => "Playback",
            Self::Language => "Language",
            Self::Sound => "Sound",
            Self::Quality => "Quality",
            Self::Appearance => "Appearance",
            Self::Accounts => "Accounts",
            Self::Library => "Library",
            Self::Notifications => "Notifications",
            Self::Downloads => "Downloads",
            Self::Storage => "Storage",
            Self::Devices => "Devices",
            Self::Computer => "Computer",
            Self::About => "About",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::New => "New since your update",
            Self::Language => "Audio and subtitles",
            Self::Sound => "Sound and picture",
            Self::Quality => "Quality and releases",
            Self::Devices => "Phones and TVs",
            Self::Computer => "This computer",
            tab => tab.word(),
        }
    }

    fn read(word: &str) -> Option<Self> {
        let word = match word {
            "Trackers" => "Accounts",
            "Access" => "Devices",
            "Jobs" => "About",
            word => word,
        };
        Self::ALL.into_iter().find(|tab| tab.word().eq_ignore_ascii_case(word))
    }
}

impl Step {
    pub const ALL: [Self; 7] =
        [Self::Welcome, Self::Sources, Self::Account, Self::Watching, Self::Storage, Self::Computer, Self::Done];

    pub fn word(self) -> &'static str {
        match self {
            Self::Welcome => "welcome",
            Self::Sources => "sources",
            Self::Account => "account",
            Self::Watching => "watching",
            Self::Storage => "storage",
            Self::Computer => "computer",
            Self::Done => "done",
        }
    }

    fn read(word: &str) -> Self {
        Self::ALL.into_iter().find(|step| step.word() == word).unwrap_or_default()
    }
}

pub fn window_title(place: &Place, name: &str) -> String {
    match (place, name) {
        (Place::Home, _) => "Yoru".into(),
        (_, "") => format!("{} · Yoru", place.title()),
        (_, name) => format!("{name} · Yoru"),
    }
}

pub struct Asked(Vec<(String, String)>);

impl Asked {
    pub fn read(text: &str) -> Self {
        let pairs = text.split('&').filter(|pair| !pair.is_empty()).take(MOST_CHOICES);
        Self(pairs.map(|pair| pair.split_once('=').unwrap_or((pair, ""))).map(|(k, v)| (plain(k), plain(v))).collect())
    }

    pub fn get(&self, key: &str) -> &str {
        self.0.iter().find(|(known, _)| known == key).map_or("", |(_, value)| value)
    }

    fn on(&self, key: &str) -> bool {
        self.get(key) == "1"
    }

    fn number(&self, key: &str) -> i64 {
        self.get(key).parse().unwrap_or(0).max(0)
    }

    fn page(&self) -> i64 {
        Some(self.number("page")).filter(|page| *page > 1).unwrap_or(0)
    }

    fn year(&self) -> i64 {
        Some(self.number("year")).filter(|year| *year <= LAST_YEAR).unwrap_or(0)
    }

    fn years(&self) -> Vec<i64> {
        let fits = |year: &i64| (1..=LAST_YEAR).contains(year);
        self.list("year").iter().filter_map(|year| year.parse().ok()).filter(fits).collect()
    }

    fn list(&self, key: &str) -> Vec<String> {
        let parts =
            self.get(key).split(',').map(str::trim).filter(|part| !part.is_empty() && part.len() <= LONGEST_WORD);
        parts.take(MOST_CHOICES).map(String::from).collect()
    }
}

fn inside(address: &str) -> Option<&str> {
    if address.starts_with('/') {
        return Some(address);
    }
    let (scheme, rest) = address.split_once(':')?;
    scheme.eq_ignore_ascii_case(SCHEME).then_some(rest)
}

fn show_id(text: &str) -> Option<i64> {
    text.parse().ok().filter(|id| *id != 0)
}

fn own_id(text: &str) -> Option<i64> {
    text.parse().ok().filter(|id| *id > 0)
}

pub fn typed(text: &str) -> String {
    let clean: String = text.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    clean.trim().chars().take(MOST_TYPED).collect::<String>().trim_end().to_string()
}

fn word(text: &str) -> String {
    let fits = text.len() <= LONGEST_WORD && text.bytes().all(|b| b.is_ascii_alphanumeric() || b"_-.".contains(&b));
    if fits { text.into() } else { String::new() }
}

fn season(text: &str) -> String {
    SEASONS.iter().find(|(word, _)| word.eq_ignore_ascii_case(text)).map_or("", |(word, _)| word).into()
}

fn known(words: impl Iterator<Item = String>) -> Vec<String> {
    words.filter(|word| !word.is_empty()).collect()
}

fn day(text: &str) -> String {
    let shaped = text.len() == 10
        && text.bytes().enumerate().all(|(at, b)| if at == 4 || at == 7 { b == b'-' } else { b.is_ascii_digit() });
    if shaped { text.into() } else { String::new() }
}

fn hash(text: &str) -> String {
    let fits = text.len() == 40 && text.bytes().all(|b| b.is_ascii_hexdigit());
    if fits { text.to_ascii_lowercase() } else { String::new() }
}

pub fn plain(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while let Some(&byte) = bytes.get(at) {
        let pair = bytes.get(at + 1..at + 3).filter(|_| byte == b'%');
        let coded = pair.and_then(|pair| Some(nibble(pair[0])? << 4 | nibble(pair[1])?));
        out.push(coded.unwrap_or(if byte == b'+' { b' ' } else { byte }));
        at += if coded.is_some() { 3 } else { 1 };
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn nibble(byte: u8) -> Option<u8> {
    char::from(byte).to_digit(16).map(|digit| digit as u8)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::system::link::Link;

    const HASH: &str = "0123456789abcdef0123456789abcdef01234567";

    fn again(address: &str) -> String {
        Place::read(address).map_or("none".into(), |place| place.address())
    }

    fn every() -> Vec<Place> {
        let room = RoomLink::read("https://a.trycloudflare.com/together/abc123?k=Zz_-9");
        let wanted = Wanted {
            text: "one & two = 50% + ü".into(),
            genres: vec!["Slice of Life".into(), "Action".into()],
            tags: vec!["Boys' Love".into()],
            year: 2026,
            season: "FALL".into(),
            formats: vec!["TV".into(), "ONA".into()],
            statuses: vec!["NOT_YET_RELEASED".into()],
            sort: "popular".into(),
            studio: 11,
            adult: false,
        };
        let shelf = Shelf {
            status: Some(ListStatus::Repeating),
            text: "神".into(),
            sort: "airing".into(),
            favourites: true,
            formats: vec!["TV_SHORT".into(), "MOVIE".into()],
            airing: true,
            on_disk: true,
            years: vec![1999, 2004],
            seasons: vec!["WINTER".into(), "FALL".into()],
            genres: vec!["Sci-Fi".into(), "Slice of Life".into()],
        };
        let mut all = vec![
            Place::Home,
            Place::Show(21),
            Place::Show(-5114),
            Place::Watch(Watch::new(154587, 28)),
            Place::Watch(Watch { room, release: HASH.into(), ..Watch::new(-3, 2) }),
            Place::Browse(Browse { wanted, studio: "MADHOUSE & co".into(), page: 3 }),
            Place::Library(Library { shelf, page: 2 }),
            Place::History(History { text: "frieren".into(), page: 4 }),
            Place::Statistics,
            Place::Notifications,
            Place::Person(95061),
            Place::Character(40),
            Place::Downloads(Downloads { this_device: true, free_up: false }),
            Place::Downloads(Downloads { this_device: false, free_up: true }),
            Place::Settings(Settings { tab: None, row: "queue.at_once".into(), text: "smooth motion".into() }),
        ];
        all.extend(Section::ALL.map(Section::place));
        all.extend(Tab::ALL.map(|tab| Place::Settings(Settings::on(tab))));
        all.extend(Step::ALL.map(Place::Setup));
        for kind in [LocalKind::All, LocalKind::Unmatched, LocalKind::Missing] {
            all.push(Place::Local(Local { kind, page: 5 }));
        }
        for view in [When::LastUsed, When::Out, When::Coming] {
            for range in [Range::Day, Range::ThreeDays, Range::Week] {
                all.push(Place::Schedule(Schedule { view, range, day: "2026-12-29".into() }));
            }
        }
        all
    }

    #[test]
    fn every_place_comes_back_from_its_address_and_link() {
        for place in every() {
            assert_eq!(Place::read(&place.address()).as_ref(), Some(&place), "{}", place.address());
            assert_eq!(Place::read(&place.link()).as_ref(), Some(&place), "{}", place.link());
            assert!(!place.title().is_empty() && !place.icon().is_empty());
            assert!(place.same_page(&place));
        }
    }

    #[test]
    fn every_address_the_web_app_writes_is_known() {
        for (web, ours) in [
            ("/", "/"),
            ("/?edit=home", "/"),
            ("/anime/21", "/anime/21"),
            ("/watch/21/1050", "/watch/21/1050"),
            ("/watch/21", "/watch/21/1"),
            ("/watch/21/0", "/watch/21/1"),
            ("/browse?sort=trending", "/browse?sort=trending"),
            ("/browse?season=FALL&year=2026&sort=popular", "/browse?year=2026&season=FALL&sort=popular"),
            ("/browse?genres=Slice%20of%20Life", "/browse?genres=Slice%20of%20Life"),
            ("/browse?genres=Action%2CDrama", "/browse?genres=Action%2CDrama"),
            ("/browse?studio=11&studioName=Madhouse", "/browse?studio=11&studioName=Madhouse"),
            ("/browse?q=one+piece", "/browse?q=one%20piece"),
            ("/search?q=one%20piece#top", "/browse?q=one%20piece"),
            ("/schedule?view=coming", "/schedule?view=coming"),
            ("/schedule?view=recent", "/schedule?view=out"),
            ("/schedule?view=out&range=72", "/schedule?view=out"),
            ("/recent", "/schedule?view=out"),
            ("/library?status=CURRENT", "/library?status=CURRENT"),
            ("/library?status=favourites", "/library?fav=1"),
            ("/library?view=list&page=1", "/library"),
            ("/history?page=2", "/library?view=history&page=2"),
            ("/downloads?on=pc&free=1", "/downloads?free=1"),
            ("/downloads?on=phone", "/saved"),
            ("/saved/21-5", "/saved"),
            ("/you", "/stats"),
            ("/settings?tab=Quality", "/settings?tab=Quality"),
            ("/settings?tab=Trackers", "/settings?tab=Accounts"),
            ("/settings?tab=Access", "/settings?tab=Devices"),
            ("/settings?tab=Jobs", "/settings?tab=About"),
            ("/settings?tab=Downloads&q=largest", "/settings?tab=Downloads&q=largest"),
            ("/settings?connected=anilist", "/settings?tab=Accounts"),
            ("/settings?q=download%20queue", "/settings?q=download%20queue"),
            ("/setup?step=essentials", "/setup"),
            ("/setup?step=storage", "/setup?step=storage"),
            ("/local?unmatched=1&missing=1", "/local?unmatched=1"),
        ] {
            assert_eq!(again(web), ours, "{web}");
        }
    }

    #[test]
    fn links_from_other_programs_mean_the_same_place() {
        for (link, ours) in [
            ("YORU://Watch/21/3/", "/watch/21/3"),
            ("yoru:/anime/21", "/anime/21"),
            ("yoru:///anime/21", "/anime/21"),
            ("yoru://", "/"),
            ("yoru://settings/?tab=About", "/settings?tab=About"),
        ] {
            assert_eq!(again(link), ours, "{link}");
            assert_eq!(Link::read(link).map(|link| again(&link.address())).as_deref(), Some(ours), "{link}");
        }
    }

    #[test]
    fn what_is_no_place_is_refused() {
        let long = format!("/browse?q={}", "a".repeat(LONGEST));
        for text in [
            "",
            "anime/21",
            "https://yoru.moe/anime/21",
            "/anime",
            "/anime/0",
            "/anime/x",
            "/anime/99999999999999999999",
            "/anime/1/2",
            "/watch/1/-2",
            "/watch/1/2/3",
            "/person/-4",
            "/settings/deep",
            "/exit",
            "/open?url=x",
            "yoru://exit",
            "javascript:alert(1)",
            "//evil.example/anime/21",
            &long,
        ] {
            assert_eq!(Place::read(text), None, "{text}");
        }
    }

    #[test]
    fn odd_values_fall_away_and_nothing_grows() {
        let many = format!("/browse?genres={}", vec!["Action"; 200].join("%2C"));
        let Some(Place::Browse(browse)) = Place::read(&many) else { panic!("{many}") };
        assert_eq!(browse.wanted.genres.len(), MOST_CHOICES);
        for (odd, ours) in [
            ("/browse?year=-5&season=MONSOON&page=-2&sort=%3Cb%3E", "/browse"),
            ("/browse?year=123456&studioName=Alone", "/browse"),
            ("/browse?q=%00%0A%20", "/browse"),
            ("/browse?q=50%&page=x", "/browse?q=50%25"),
            ("/browse?q=%ZZ%4", "/browse?q=%25ZZ%254"),
            ("/browse?&&=&q=a&q=b", "/browse?q=a"),
            ("/schedule?view=x&range=9999&day=tomorrow", "/schedule"),
            ("/settings?tab=Nothing&row=%2F..%2F", "/settings"),
            ("/watch/21/3?hash=abc&together=https://x", "/watch/21/3"),
            ("/library?status=NOPE&fav=yes", "/library"),
        ] {
            assert_eq!(again(odd), ours, "{odd}");
        }
        assert!(Place::read("/browse?q=%FF%FE").is_some());
        assert_eq!(typed(&"あ".repeat(900)).chars().count(), MOST_TYPED);
    }

    #[test]
    fn titles_say_where_you_are() {
        for (address, title) in [
            ("/browse", "Browse"),
            ("/browse?q=frieren&genres=Action", "frieren"),
            ("/browse?studio=11&studioName=Madhouse", "Madhouse"),
            ("/browse?studio=11", "Studio"),
            ("/browse?season=FALL&year=2026&sort=popular", "Fall 2026"),
            ("/browse?genres=Drama", "Drama"),
            ("/browse?genres=Drama,Action", "Browse"),
            ("/library", "Library"),
            ("/library?status=PLANNING&fav=1", "Library · Plan to watch"),
            ("/library?fav=1", "Library · Favourites"),
            ("/settings", "Settings"),
            ("/settings?tab=Devices", "Phones and TVs"),
            ("/watch/21/5", "Episode 5"),
        ] {
            assert_eq!(Place::read(address).map(|place| place.title()).as_deref(), Some(title), "{address}");
        }
        assert_eq!(window_title(&Place::Home, "Home"), "Yoru");
        assert_eq!(window_title(&Place::Show(1), "Frieren"), "Frieren · Yoru");
        assert_eq!(window_title(&Place::Statistics, ""), "Statistics · Yoru");
    }

    #[test]
    fn typing_and_switches_do_not_fill_the_history() {
        let takes = |old: &str, new: &str| {
            Place::read(new).zip(Place::read(old)).is_some_and(|(new, old)| new.takes_place_of(&old))
        };
        assert!(takes("/browse?q=fr", "/browse?q=fri"));
        assert!(takes("/browse?q=fr&page=2", "/browse?q=fri"));
        assert!(takes("/library?q=fr&status=CURRENT", "/library?status=CURRENT"));
        assert!(takes("/library", "/library?view=history"));
        assert!(takes("/schedule?view=out", "/schedule?view=coming"));
        assert!(takes("/settings?tab=About", "/settings?tab=Sound"));
        assert!(takes("/downloads?free=1", "/downloads"));
        assert!(!takes("/browse", "/browse?genres=Action"));
        assert!(!takes("/browse?q=fr", "/browse?q=fri&genres=Action"));
        assert!(!takes("/library", "/library?status=CURRENT"));
        assert!(!takes("/history", "/history?page=2"));
        assert!(takes("/local", "/local?missing=1") && !takes("/local", "/local?page=2"));
        assert!(!takes("/setup", "/setup?step=sources"));
        assert!(!takes("/anime/1", "/anime/2"));
        assert!(!takes("/", "/browse"));
    }
}
