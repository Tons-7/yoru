use std::collections::BTreeMap;
use std::time::Duration;

use jiff::Timestamp;

use super::keys::{Action, Keymap};
use super::theme::{Colour, Theme, Tone};
use crate::server::devices::{Access, Adapters, Approval, DeviceStatus, Devices, Https, HttpsState, PeersFirewall};
use crate::server::devices::{Firewall, FirewallStatus};
use crate::server::downloads::Cache;
use crate::server::episodes::SkipFinder;
use crate::server::settings::{Account, Prefs, Profile, Tracker};
use crate::server::system::{
    Component, GpuVideo, Install, InstallStage, Job, Setup, Since, Startup, Update, UpdateStage,
};

pub const NEXT: &str = "2027.01.01.1";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tab {
    Playback,
    Language,
    Sound,
    Accounts,
    Library,
    Notifications,
    Downloads,
    Storage,
    Devices,
    Computer,
    About,
}

impl Tab {
    pub const GROUPS: [(&str, &[Self]); 3] = [
        ("Watching", &[Self::Playback, Self::Language, Self::Sound]),
        ("You", &[Self::Accounts, Self::Library, Self::Notifications]),
        (here!(This), &[Self::Downloads, Self::Storage, Self::Devices, Self::Computer, Self::About]),
    ];

    pub fn all() -> impl Iterator<Item = Self> {
        Self::GROUPS.into_iter().flat_map(|(_, tabs)| tabs.iter().copied())
    }

    pub fn of(id: &str) -> Option<Self> {
        match id {
            "Quality" => Some(Self::Downloads),
            "Trackers" => Some(Self::Accounts),
            "Access" => Some(Self::Devices),
            "Jobs" => Some(Self::About),
            _ => Self::all().find(|tab| tab.id() == id),
        }
    }

    pub fn id(self) -> &'static str {
        self.words().0
    }

    pub fn name(self) -> &'static str {
        self.words().1
    }

    pub fn summary(self) -> &'static str {
        self.words().2
    }

    pub fn tile(self) -> Colour {
        Colour::rgb(self.words().3)
    }

    fn words(self) -> (&'static str, &'static str, &'static str, u32) {
        match self {
            Self::Playback => ("Playback", "Playback", "Auto next, skipping, player", 0x5865f2),
            Self::Language => ("Language", "Language and display", "Audio, subtitles, titles, Home rows", 0x2b8fbf),
            Self::Sound => ("Sound", "Sound and picture", "Voice boost, night mode, Anime4K, smooth motion", 0xc0623a),
            Self::Accounts => ("Accounts", "Accounts", "AniList, MyAnimeList, Discord", 0x3c9a6b),
            Self::Library => ("Library", "Library", "Local files, backup", 0x8a6bd0),
            Self::Notifications => ("Notifications", "Notifications", "New episode alerts", 0xc9a23a),
            Self::Downloads => ("Downloads", "Downloads", "Sites, quality, auto-download, speed", 0x2f7d5b),
            Self::Storage => ("Storage", "Storage", "Space, clean-up, folders", 0x4b7fa8),
            Self::Devices => ("Devices", "Devices", "Phones, TVs, pairing, install", 0x5d6475),
            Self::Computer => ("Computer", "This computer", "Window, startup, sleep", 0x5d6475),
            Self::About => ("About", "About", "Version, updates, programs", 0x3b4152),
        }
    }
}

#[derive(Clone, Copy, Default)]
pub struct Facts<'a> {
    pub prefs: Option<&'a Prefs>,
    pub device: Option<&'a BTreeMap<String, String>>,
    pub keys: Option<&'a Keymap>,
    pub access: Option<&'a Access>,
    pub accounts: Option<&'a [Account]>,
    pub profile: Option<&'a Profile>,
    pub setup: Option<&'a Setup>,
    pub card: Option<&'a GpuVideo>,
    pub startup: Option<&'a Startup>,
    pub update: Option<&'a Update>,
    pub jobs: Option<&'a [Job]>,
    pub new_data: Option<&'a BTreeMap<String, i64>>,
    pub finder: Option<&'a SkipFinder>,
    pub jimaku: Option<bool>,
    pub hidden_shows: usize,
    pub cache: Option<&'a Cache>,
    pub adapters: Option<&'a Adapters>,
    pub adapters_failed: bool,
    pub peers: Option<&'a PeersFirewall>,
    pub peers_failed: bool,
    pub firewall: Option<&'a Firewall>,
    pub firewall_failed: bool,
    pub https: Option<&'a Https>,
    pub devices: Option<&'a Devices>,
    pub server: &'a str,
    pub mac: bool,
    pub ago: Option<&'a dyn Fn(i64) -> String>,
    pub since: Option<&'a dyn Fn(i64) -> String>,
    pub day: Option<&'a dyn Fn(i64) -> String>,
}

impl Facts<'_> {
    fn word(&self, key: &str) -> &str {
        self.prefs.map_or("", |prefs| prefs.word(key))
    }

    fn on(&self, key: &str) -> bool {
        self.word(key) == "true"
    }

    fn number(&self, key: &str) -> i64 {
        self.word(key).parse().unwrap_or_default()
    }

    fn kept_here(&self, key: &str) -> &str {
        self.device.and_then(|device| device.get(key)).map_or("", String::as_str)
    }

    fn host(&self) -> bool {
        self.access.is_some_and(|access| access.host)
    }

    fn elsewhere(&self) -> bool {
        self.access.is_some_and(|access| !access.host)
    }

    fn reachable(&self) -> bool {
        self.access.is_some_and(|access| access.reachable)
    }

    fn behind_proxy(&self) -> bool {
        self.host() && self.access.is_some_and(|access| access.proxy.is_some())
    }

    fn account(&self, tracker: Tracker) -> Option<&Account> {
        self.accounts?.iter().find(|account| account.provider == tracker)
    }

    fn built_from_source(&self) -> bool {
        self.update.is_some_and(|update| update.fixed)
    }

    fn updated_by_hand(&self) -> bool {
        self.update.is_some_and(|update| update.fixed && !matches!(update.current.as_str(), "" | "dev"))
    }

    fn told_ago(&self, at: i64) -> String {
        self.ago.map(|ago| ago(at)).unwrap_or_default()
    }

    fn told_since(&self, at: i64) -> String {
        self.since.map(|since| since(at)).unwrap_or_default()
    }

    fn told_day(&self, at: i64) -> String {
        self.day.map(|day| day(at)).unwrap_or_default()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Switch,
    Choice,
    Number,
    Secret,
    List,
    Order,
    Several,
    Action,
    Status,
    Panel,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kept {
    Server(&'static str),
    Device(&'static str),
    Request(&'static str),
    Nowhere,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Native {
    Same,
    Changed(&'static str),
    OnlyAway(&'static str),
    Gone(&'static str),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Open {
    Yes,
    Off(&'static str),
    No(&'static str),
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Choice {
    pub value: String,
    pub label: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Note {
    pub tone: Tone,
    pub text: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Line {
    pub id: String,
    pub title: String,
    pub about: String,
    words: &'static str,
}

type Pairs = &'static [(&'static str, &'static str)];

#[derive(Clone, Copy)]
enum Choices {
    Fixed(Pairs),
    Live(fn(&Facts) -> Vec<Choice>),
}

#[derive(Clone, Copy)]
pub struct Row {
    pub id: &'static str,
    pub kind: Kind,
    pub kept: Kept,
    pub default: &'static str,
    pub example: &'static str,
    pub buttons: &'static [&'static str],
    pub under: bool,
    pub native: Native,
    pub since: &'static str,
    title: &'static str,
    about: &'static str,
    words: &'static str,
    choices: Choices,
    titled: Option<fn(&Facts) -> String>,
    told: Option<fn(&Facts) -> String>,
    read: Option<fn(&Facts) -> String>,
    noted: Option<fn(&Facts) -> Vec<Note>>,
    lined: Option<fn(&Facts) -> Vec<Line>>,
    open: fn(&Facts) -> Open,
}

pub struct Group {
    pub tab: Tab,
    pub rows: &'static [Row],
    pub native: Native,
    title: &'static str,
    about: &'static str,
    words: &'static str,
    titled: Option<fn(&Facts) -> String>,
    told: Option<fn(&Facts) -> String>,
    open: fn(&Facts) -> Open,
    away: Option<(&'static str, &'static str)>,
}

const fn row(id: &'static str, kind: Kind, title: &'static str, about: &'static str, words: &'static str) -> Row {
    Row {
        id,
        kind,
        kept: Kept::Nowhere,
        default: "",
        example: "",
        buttons: &[],
        under: false,
        native: Native::Same,
        since: "",
        title,
        about,
        words,
        choices: Choices::Fixed(&[]),
        titled: None,
        told: None,
        read: None,
        noted: None,
        lined: None,
        open: |_| Open::Yes,
    }
}

const fn switch(key: &'static str, on: bool, title: &'static str, about: &'static str, words: &'static str) -> Row {
    let default = if on { "true" } else { "false" };
    Row { kept: Kept::Server(key), default, ..row(key, Kind::Switch, title, about, words) }
}

const fn choice(
    key: &'static str,
    default: &'static str,
    choices: Pairs,
    title: &'static str,
    about: &'static str,
    words: &'static str,
) -> Row {
    let choices = Choices::Fixed(choices);
    Row { kept: Kept::Server(key), default, choices, ..row(key, Kind::Choice, title, about, words) }
}

const fn list(
    key: &'static str,
    example: &'static str,
    title: &'static str,
    about: &'static str,
    words: &'static str,
) -> Row {
    Row { kept: Kept::Server(key), default: "[]", example, ..row(key, Kind::List, title, about, words) }
}

const fn number(
    key: &'static str,
    default: &'static str,
    choices: fn(&Facts) -> Vec<Choice>,
    title: &'static str,
    about: &'static str,
    words: &'static str,
) -> Row {
    let choices = Choices::Live(choices);
    Row { kept: Kept::Server(key), default, choices, ..row(key, Kind::Number, title, about, words) }
}

impl Row {
    pub const fn name(&self) -> &'static str {
        self.title
    }

    const fn under(self) -> Self {
        Self { under: true, ..self }
    }

    const fn since(self, since: &'static str) -> Self {
        Self { since, ..self }
    }

    const fn kept(self, kept: Kept) -> Self {
        Self { kept, ..self }
    }

    const fn default(self, default: &'static str) -> Self {
        Self { default, ..self }
    }

    const fn example(self, example: &'static str) -> Self {
        Self { example, ..self }
    }

    const fn buttons(self, buttons: &'static [&'static str]) -> Self {
        Self { buttons, ..self }
    }

    const fn native(self, how: &'static str) -> Self {
        Self { native: Native::Changed(how), ..self }
    }

    const fn marked(self, native: Native) -> Self {
        Self { native, ..self }
    }

    const fn fixed(self, choices: Pairs) -> Self {
        Self { choices: Choices::Fixed(choices), ..self }
    }

    const fn live(self, choices: fn(&Facts) -> Vec<Choice>) -> Self {
        Self { choices: Choices::Live(choices), ..self }
    }

    const fn titled(self, titled: fn(&Facts) -> String) -> Self {
        Self { titled: Some(titled), ..self }
    }

    const fn told(self, told: fn(&Facts) -> String) -> Self {
        Self { told: Some(told), ..self }
    }

    const fn read(self, read: fn(&Facts) -> String) -> Self {
        Self { read: Some(read), ..self }
    }

    const fn noted(self, noted: fn(&Facts) -> Vec<Note>) -> Self {
        Self { noted: Some(noted), ..self }
    }

    const fn lined(self, lined: fn(&Facts) -> Vec<Line>) -> Self {
        Self { lined: Some(lined), ..self }
    }

    const fn open(self, open: fn(&Facts) -> Open) -> Self {
        Self { open, ..self }
    }

    pub fn find(id: &str) -> Option<&'static Self> {
        GROUPS.iter().flat_map(|group| group.rows).find(|row| row.id == id)
    }

    pub fn title(&self, facts: &Facts) -> String {
        self.titled.map_or_else(|| self.title.into(), |titled| titled(facts))
    }

    pub fn about(&self, facts: &Facts) -> String {
        self.told.map_or_else(|| self.about.into(), |told| told(facts))
    }

    pub fn open_for(&self, facts: &Facts) -> Open {
        (self.open)(facts)
    }

    pub fn notes(&self, facts: &Facts) -> Vec<Note> {
        self.noted.map(|noted| noted(facts)).unwrap_or_default()
    }

    pub fn lines(&self, facts: &Facts) -> Vec<Line> {
        self.lined.map(|lined| lined(facts)).unwrap_or_default()
    }

    pub fn value(&self, facts: &Facts) -> String {
        if let Some(read) = self.read {
            return read(facts);
        }
        let saved = match self.kept {
            Kept::Server(key) => facts.word(key),
            Kept::Device(key) => facts.kept_here(key),
            _ => "",
        };
        let odd = matches!(self.kept, Kept::Device(_)) && !self.offers(facts, saved);
        if saved.is_empty() || odd { self.default.into() } else { saved.into() }
    }

    fn offers(&self, facts: &Facts, value: &str) -> bool {
        self.choices(facts).iter().any(|choice| choice.value == value)
    }

    pub fn choices(&self, facts: &Facts) -> Vec<Choice> {
        match self.choices {
            Choices::Fixed(pairs) => pairs.iter().map(|(value, label)| pick(*value, *label)).collect(),
            Choices::Live(live) => live(facts),
        }
    }

    pub fn amount(&self, facts: &Facts) -> Option<Amount> {
        let Kept::Server(key) = self.kept else { return None };
        let range = facts.prefs?.ranges.get(key)?;
        let (unit, scale) = match key {
            "cache.budget_bytes" => ("GB", GB),
            "sync.poll_seconds" => ("min", 60.),
            "downloads.limit_bytes" if facts.word("display.speed") == "mbs" => ("MB/s", MB),
            "downloads.limit_bytes" => ("Mbps", MEGABIT),
            _ => return None,
        };
        let low = (range.min as f64 / scale * 100.).ceil() / 100.;
        let high = (range.max as f64 / scale * 100.).floor() / 100.;
        let now: f64 = self.value(facts).parse().unwrap_or_default();
        let start = if now > 0. { short(now / scale, 2) } else { String::new() };
        Some(Amount { unit, scale, low, high, start })
    }

    pub fn saves(&self, value: &str, facts: &Facts) -> Vec<(Kept, String)> {
        let plain = (self.kept, value.to_string());
        match self.id {
            "cache.prefetch_next" if value == "0" => vec![(self.kept, "false".into())],
            "cache.prefetch_next" => {
                vec![(Kept::Server("cache.prefetch_count"), value.into()), (self.kept, "true".into())]
            }
            "display.theme" if value == "custom" && Colour::parse(facts.word("display.accent")).is_none() => {
                let accent = Theme::of(facts.word("display.theme")).accent().hex();
                vec![(Kept::Server("display.accent"), accent), plain]
            }
            "alerts-here" => vec![(self.kept, if value == "true" { "1" } else { "0" }.into())],
            _ if matches!(self.kept, Kept::Device(_)) && value == self.default => vec![(self.kept, String::new())],
            _ => vec![plain],
        }
    }

    pub fn asks_first(&self, now: &str, next: &str) -> bool {
        match self.id {
            "cache.budget_bytes" => next.parse::<f64>().unwrap_or(0.) < now.parse::<f64>().unwrap_or(0.),
            "cache.autodelete" => matches!((now, next), ("off", "now" | "keep2") | ("keep2", "now")),
            "cache.autodelete_downloads" => next == "true",
            _ => false,
        }
    }
}

impl Group {
    const fn new(
        tab: Tab,
        title: &'static str,
        about: &'static str,
        words: &'static str,
        rows: &'static [Row],
    ) -> Self {
        Self {
            tab,
            rows,
            native: Native::Same,
            title,
            about,
            words,
            titled: None,
            told: None,
            open: |_| Open::Yes,
            away: None,
        }
    }

    const fn titled(self, titled: fn(&Facts) -> String) -> Self {
        Self { titled: Some(titled), ..self }
    }

    const fn told(self, told: fn(&Facts) -> String) -> Self {
        Self { told: Some(told), ..self }
    }

    const fn open(self, open: fn(&Facts) -> Open) -> Self {
        Self { open, ..self }
    }

    const fn native(self, how: &'static str) -> Self {
        Self { native: Native::Changed(how), ..self }
    }

    const fn away(self, text: &'static str, words: &'static str) -> Self {
        Self { away: Some((text, words)), ..self }
    }

    pub fn title(&self, facts: &Facts) -> String {
        self.titled.map_or_else(|| self.title.into(), |titled| titled(facts))
    }

    pub fn about(&self, facts: &Facts) -> String {
        self.told.map_or_else(|| self.about.into(), |told| told(facts))
    }

    pub fn open_for(&self, facts: &Facts) -> Open {
        (self.open)(facts)
    }

    pub fn only_there(&self, facts: &Facts) -> Option<&'static str> {
        self.away.filter(|_| facts.elsewhere()).map(|(text, _)| text)
    }

    fn matches(&self, words: &[String], facts: &Facts) -> bool {
        let words_here = self.away.filter(|_| facts.elsewhere()).map_or(self.words, |(_, words)| words);
        says(words, &[&self.title(facts), &self.about(facts), words_here])
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Amount {
    pub unit: &'static str,
    pub low: f64,
    pub high: f64,
    pub start: String,
    scale: f64,
}

impl Amount {
    pub fn limits(&self) -> String {
        format!("{} to {} {}", short(self.low, 2), short(self.high, 2), self.unit)
    }

    pub fn value(&self, typed: &str) -> Option<String> {
        let number: f64 = typed.trim().replacen(',', ".", 1).parse().ok()?;
        let fits = number.is_finite() && number >= self.low && number <= self.high;
        fits.then(|| ((number * self.scale).round() as i64).to_string())
    }
}

#[derive(Clone)]
pub struct Item {
    pub row: &'static Row,
    pub title: String,
    pub about: String,
    pub value: String,
    pub choices: Vec<Choice>,
    pub notes: Vec<Note>,
    pub lines: Vec<Line>,
    pub off: Option<&'static str>,
}

pub struct Section {
    pub group: &'static Group,
    pub title: String,
    pub about: String,
    pub only_there: Option<&'static str>,
    pub items: Vec<Item>,
}

enum Which<'a> {
    Everything,
    Saying(&'a [String]),
    NewerThan(&'a str),
}

pub fn page(tab: Tab, facts: &Facts) -> Vec<Section> {
    sections(tab, facts, Which::Everything)
}

pub fn search(typed: &str, facts: &Facts) -> Vec<Section> {
    let words: Vec<String> = typed.to_lowercase().split_whitespace().map(String::from).collect();
    if words.is_empty() {
        return Vec::new();
    }
    Tab::all().flat_map(|tab| sections(tab, facts, Which::Saying(&words))).collect()
}

pub fn news(since: &str, facts: &Facts) -> Vec<Section> {
    Tab::all().flat_map(|tab| sections(tab, facts, Which::NewerThan(since))).collect()
}

pub fn news_since<'a>(updated_from: &'a str, seen: &'a str) -> Option<&'a str> {
    let from = if !seen.is_empty() && newer(updated_from, seen) { seen } else { updated_from };
    (!updated_from.is_empty()).then_some(from)
}

pub fn has_unseen(since: &Since, facts: &Facts) -> bool {
    let seen = facts.prefs.map(|prefs| prefs.word("settings.new_seen")).unwrap_or_default();
    let from = news_since(&since.updated_from, seen).filter(|_| seen != since.current);
    from.is_some_and(|from| !news(from, facts).is_empty())
}

pub fn newer(one: &str, other: &str) -> bool {
    let parts = |version: &str| version.split('.').map(|n| n.parse().unwrap_or(f64::NAN)).collect::<Vec<f64>>();
    let (one, other) = (parts(one), parts(other));
    let at = |parts: &[f64], i: usize| parts.get(i).copied().unwrap_or(0.);
    let differs = (0..one.len().max(other.len())).find(|&i| at(&one, i) != at(&other, i));
    differs.is_some_and(|i| at(&one, i) > at(&other, i))
}

fn sections(tab: Tab, facts: &Facts, which: Which) -> Vec<Section> {
    let whole_tab = match which {
        Which::Everything => true,
        Which::Saying(words) => says(words, &[tab.name()]),
        Which::NewerThan(_) => false,
    };
    let groups = GROUPS.iter().filter(|group| group.tab == tab && !matches!(group.open_for(facts), Open::No(_)));
    groups.filter_map(|group| section(group, facts, &which, whole_tab)).collect()
}

fn section(group: &'static Group, facts: &Facts, which: &Which, whole_tab: bool) -> Option<Section> {
    let whole = whole_tab || matches!(which, Which::Saying(words) if group.matches(words, facts));
    let only_there = group.only_there(facts);
    let rows = if only_there.is_some() { &[] } else { group.rows };
    let items: Vec<Item> = rows.iter().filter_map(|row| item(row, facts, which, whole)).collect();
    let shown = !items.is_empty() || whole && only_there.is_some();
    shown.then(|| Section { group, title: group.title(facts), about: group.about(facts), only_there, items })
}

fn item(row: &'static Row, facts: &Facts, which: &Which, whole: bool) -> Option<Item> {
    let off = match row.open_for(facts) {
        Open::Yes => None,
        Open::Off(why) => Some(why),
        Open::No(_) => return None,
    };
    match row.native {
        Native::Gone(_) => return None,
        Native::OnlyAway(_) if facts.host() && !(row.id == "on-mobile-data" && crate::here::alone()) => return None,
        _ => {}
    }
    let (title, about, mut lines) = (row.title(facts), row.about(facts), row.lines(facts));
    let fits = |line: &Line| match which {
        Which::Saying(words) if row.id == "jobs" && !says_job(words) => false,
        Which::Saying(words) => says(words, &[&line.title, &line.about, line.words]),
        _ => false,
    };
    if !whole {
        lines.retain(fits);
        let mine = match which {
            Which::Everything => true,
            Which::Saying(words) => row.kind != Kind::Panel && says(words, &[&title, &about, row.words]),
            Which::NewerThan(since) => {
                let pairs = row.id != "pair-device" || facts.access.is_some_and(|a| a.reachable && !a.urls.is_empty());
                !row.since.is_empty() && newer(row.since, since) && pairs
            }
        };
        if !mine && lines.is_empty() {
            return None;
        }
    }
    let (value, choices, notes) = (row.value(facts), row.choices(facts), row.notes(facts));
    Some(Item { row, title, about, value, choices, notes, lines, off })
}

fn says(words: &[String], texts: &[&str]) -> bool {
    let kept: Vec<&str> = texts.iter().copied().filter(|text| !text.is_empty()).collect();
    let all = kept.join(" ").to_lowercase();
    words.iter().all(|word| all.contains(word.as_str()))
}

const KIB: f64 = 1024.;
const MB: f64 = KIB * KIB;
const GB: f64 = MB * KIB;
const MEGABIT: f64 = 125_000.;
const FULL_HD_NEEDS: f64 = 1_000_000.;

fn rounded(number: f64, digits: usize) -> String {
    let exact = format!("{number:.40}");
    let after = exact.find('.').map_or("", |dot| &exact[dot + 1 + digits..]);
    let halfway = after.starts_with('5') && after[1..].bytes().all(|digit| digit == b'0');
    let number = if halfway && number > 0. { number.next_up() } else { number };
    format!("{number:.digits$}")
}

fn short(number: f64, digits: usize) -> String {
    let text = rounded(number, digits);
    if text.contains('.') { text.trim_end_matches('0').trim_end_matches('.').into() } else { text }
}

fn size(bytes: f64) -> String {
    if bytes.is_nan() || bytes < 1. {
        return "0 B".into();
    }
    let step = ((bytes.ln() / KIB.ln()).floor() as i32).clamp(0, 4);
    let unit = ["B", "KB", "MB", "GB", "TB"][step as usize];
    format!("{} {unit}", rounded(bytes / KIB.powi(step), usize::from(step > 0)))
}

fn speed(bytes: f64, facts: &Facts) -> String {
    if facts.word("display.speed") == "mbs" {
        format!("{} MB/s", short(bytes / MB, 1))
    } else {
        format!("{} Mbps", short(bytes * 8. / 1_000_000., 1))
    }
}

fn plural<'a>(count: i64, one: &'a str, more: &'a str) -> &'a str {
    if count == 1 { one } else { more }
}

fn capital(text: &str) -> String {
    let mut chars = text.chars();
    chars.next().map(|first| first.to_uppercase().chain(chars).collect()).unwrap_or_default()
}

fn pick(value: impl Into<String>, label: impl Into<String>) -> Choice {
    Choice { value: value.into(), label: label.into() }
}

fn note(tone: Tone, text: impl Into<String>) -> Vec<Note> {
    vec![Note { tone, text: text.into() }]
}

fn text(yes: bool, one: &str, other: &str) -> String {
    if yes { one.into() } else { other.into() }
}

fn saved_words(saved: &str) -> Option<Vec<String>> {
    let saved: serde_json::Value = serde_json::from_str(saved).ok()?;
    Some(saved.as_array()?.iter().filter_map(|word| word.as_str().map(String::from)).collect())
}

fn write_words(words: &[String]) -> String {
    serde_json::to_string(words).unwrap_or_else(|_| "[]".into())
}

pub fn list_text(saved: &str) -> String {
    saved_words(saved).unwrap_or_default().join(", ")
}

pub fn list_saved(typed: &str) -> String {
    let words: Vec<String> = typed.split(',').map(str::trim).filter(|w| !w.is_empty()).map(String::from).collect();
    write_words(&words)
}

pub fn chosen_languages(saved: &str) -> Vec<String> {
    saved_words(saved).unwrap_or_else(|| vec!["en".into()])
}

pub fn turn_language(saved: &str, code: &str) -> String {
    let mut chosen = chosen_languages(saved);
    if chosen.iter().any(|known| known == code) {
        chosen.retain(|known| known != code);
    } else {
        chosen.push(code.into());
    }
    write_words(&chosen)
}

pub fn hidden_home_rows(saved: &str) -> Vec<String> {
    saved_words(saved).unwrap_or_default()
}

pub fn turn_home_row(saved: &str, id: &str, on: bool) -> String {
    let hidden = hidden_home_rows(saved);
    let hides = |row: &str| if row == id { !on } else { hidden.iter().any(|known| known == row) };
    let kept: Vec<String> = HOME_ROWS.iter().filter(|(row, _)| hides(row)).map(|(row, _)| row.to_string()).collect();
    write_words(&kept)
}

fn with_custom(
    facts: &Facts,
    key: &str,
    now: &str,
    presets: Vec<Choice>,
    label: impl Fn(f64) -> String,
) -> Vec<Choice> {
    let number = |choice: &Choice| choice.value.parse::<f64>().unwrap_or_default();
    let range = facts.prefs.and_then(|prefs| prefs.ranges.get(key));
    let fits = |choice: &Choice| {
        range.is_none_or(|r| {
            r.off && choice.value == "0" || number(choice) >= r.min as f64 && number(choice) <= r.max as f64
        })
    };
    let mut choices: Vec<Choice> = presets.into_iter().filter(fits).collect();
    if !now.is_empty() && !choices.iter().any(|choice| choice.value == now) {
        choices.push(pick(now, label(now.parse().unwrap_or_default())));
        choices.sort_by(|one, other| number(one).total_cmp(&number(other)));
    }
    if range.is_some() {
        choices.push(pick("custom", "Custom…"));
    }
    choices
}

fn budgets(facts: &Facts) -> Vec<Choice> {
    let label = |bytes: f64| format!("{} GB", short(bytes / GB, 2));
    let presets = [5_i64, 10, 20, 40, 80].map(|gb| pick((gb << 30).to_string(), format!("{gb} GB")));
    with_custom(facts, "cache.budget_bytes", facts.word("cache.budget_bytes"), presets.to_vec(), label)
}

fn speed_limits(facts: &Facts) -> Vec<Choice> {
    let presets = match facts.word("display.speed") {
        "mbs" => [1_i64, 2, 3, 5, 10].map(|n| n << 20),
        _ => [5_i64, 10, 20, 40, 80].map(|n| n * 125_000),
    };
    let named = presets.map(|bytes| pick(bytes.to_string(), speed(bytes as f64, facts)));
    let all = std::iter::once(pick("0", "No limit")).chain(named).collect();
    let now = facts.number("downloads.limit_bytes").to_string();
    with_custom(facts, "downloads.limit_bytes", &now, all, |bytes| speed(bytes, facts))
}

fn sync_seconds(facts: &Facts) -> String {
    let least = facts.prefs.and_then(|prefs| prefs.ranges.get("sync.poll_seconds")).map_or(0, |range| range.min);
    facts.number("sync.poll_seconds").max(least).to_string()
}

fn sync_times(facts: &Facts) -> Vec<Choice> {
    let presets = [5, 15, 30, 60, 360, 1440].map(|m| pick((m * 60).to_string(), every(f64::from(m * 60))));
    with_custom(facts, "sync.poll_seconds", &sync_seconds(facts), presets.to_vec(), every)
}

fn every(seconds: f64) -> String {
    let (minutes, hours, days) = (seconds / 60., seconds / 3600., seconds / 86_400.);
    match () {
        _ if minutes < 60. => format!("Every {} min", short(minutes, 1)),
        _ if hours == 1. => "Every hour".into(),
        _ if hours < 24. => format!("Every {} hours", short(hours, 1)),
        _ if days == 1. => "Every day".into(),
        _ => format!("Every {} days", short(days, 1)),
    }
}

const HERE_ONLY: &str = "Changed on the computer Yoru runs on.";
const USES_THE_PC: &str = "This device already uses the PC's setup.";
const NEEDS_AHEAD: &str = "Needs Download ahead while watching.";
const NEEDS_NEXT: &str = "Needs Auto next episode.";

fn needs(there: bool, why: &'static str) -> Open {
    if there { Open::Yes } else { Open::Off(why) }
}

fn here_is<'a>(facts: &'a Facts, key: &str) -> &'a str {
    facts.device.and_then(|device| device.get(key)).map_or("", String::as_str)
}

fn sharper_on(facts: &Facts) -> bool {
    facts.on("playback.anime4k") || ["light", "balanced", "full"].contains(&here_is(facts, "yoru.anime4k"))
}

fn smooth_needs(facts: &Facts) -> Option<&'static str> {
    if cfg!(target_os = "android") || facts.elsewhere() {
        return None;
    }
    let name = if cfg!(windows) { "motion" } else { "flyhigh" };
    let missing = facts.setup?.components.iter().any(|part| part.name == name && !part.present);
    missing.then_some("It isn't working yet. Get its files in Settings, About, under Programs Yoru uses.")
}

fn smooth_on(facts: &Facts) -> bool {
    facts.on("playback.smooth") || here_is(facts, "yoru.smooth") == "on"
}
const NOT_READ_YET: &str = "Not read yet.";
const THEME_WORDS: &str = if cfg!(target_os = "android") {
    "colour color accent appearance look dark blurple violet moon sakura tide black white hex wallpaper material you"
} else {
    "colour color accent appearance look dark blurple violet moon sakura tide black white custom picker hex"
};
const SKIPS: Pairs = &[("off", "Off"), ("button", "Button"), ("auto", "Auto")];
const LOUDER_VOICE: Pairs = &[("off", "Off"), ("medium", "Medium (+6 dB)"), ("high", "High (+12 dB)")];
const LOUDER: Pairs = &[("off", "Off"), ("medium", "Medium (twice as loud)"), ("high", "High (four times)")];
const FILE_WINDOW: &str = "A file window of the system, in place of the browser's download or upload.";

const LANGUAGES: Pairs = &[
    ("en", "English"),
    ("es", "Spanish"),
    ("pt", "Portuguese"),
    ("fr", "French"),
    ("de", "German"),
    ("it", "Italian"),
    ("ru", "Russian"),
    ("ar", "Arabic"),
    ("zh", "Chinese"),
    ("ko", "Korean"),
    ("id", "Indonesian"),
    ("vi", "Vietnamese"),
    ("th", "Thai"),
];

pub const HOME_ROWS: Pairs = &[
    ("upnext", "Up next"),
    ("released", "Recently released"),
    ("airing", "Airing today"),
    ("trending", "Top 10"),
    ("foryou", "For you"),
    ("sequels", "Sequels you missed"),
    ("season", "This season"),
    ("upcoming", "Upcoming"),
];

const ANIME4K_MODES: [(&str, &str); 6] = [
    ("A", "Sharpens soft, blurry lines. Safe default for most 1080p web releases."),
    (
        "B",
        "Gentler. Better when the source is noisy rather than blurry, since it will not harden compression artefacts.",
    ),
    ("C", "Upscales and denoises without touching linework. Cheapest, and the right pick for clean Blu-ray sources."),
    ("A+A", "Mode A run again. For heavily degraded or low-resolution sources like 480p."),
    ("B+B", "Mode B run again, for low-resolution sources that are noisy rather than blurry."),
    ("C+A", "Cleans the noise first, then rebuilds lines. For sources that are both noisy and soft."),
];

fn skip_mode(facts: &Facts, key: &str) -> String {
    match facts.word(key) {
        "auto" | "true" => "auto",
        "off" => "off",
        _ => "button",
    }
    .into()
}

fn player_notes(facts: &Facts) -> Vec<Note> {
    let player = facts.word("playback.player");
    let here = facts.setup.is_some_and(|setup| !setup.config_path.is_empty());
    let mut notes = match facts.setup {
        Some(setup) if player == "mpv" && setup.components.iter().any(|c| c.name == "mpv" && !c.present) => {
            let missing = "mpv is not installed, so nothing plays in it yet.";
            note(Tone::Bad, if here { missing } else { "mpv is not installed on the computer Yoru runs on." })
        }
        Some(setup) if player == "vlc" && setup.vlc.is_empty() && here => note(
            Tone::Bad,
            format!(
                "VLC was not found. Install it from videolan.org, or if it is installed somewhere unusual \
                 set vlc_path in {} to its folder, then restart Yoru.",
                setup.config_path
            ),
        ),
        Some(setup) if player == "vlc" && setup.vlc.is_empty() => {
            note(Tone::Bad, "VLC was not found on the computer Yoru runs on.")
        }
        _ => Vec::new(),
    };
    notes.extend(flash_notes(facts));
    notes
}

fn flash_notes(facts: &Facts) -> Vec<Note> {
    if facts.word("playback.player") != "vlc" || !facts.on("playback.soften_flashing") {
        return Vec::new();
    }
    note(Tone::Waiting, "VLC can't soften flashing. Use mpv or the browser.")
}

fn finder_hint(facts: &Facts) -> String {
    match facts.finder {
        Some(finder) if finder.missing => {
            "ffmpeg isn't installed on Yoru's computer yet. It is needed to find them by sound."
        }
        Some(finder) if !finder.available => {
            "This computer's ffmpeg lacks chromaprint, so only chapters and AniSkip are used."
        }
        _ => "When chapters and AniSkip don't know them, Yoru finds them by sound.",
    }
    .into()
}

fn jimaku_hint(facts: &Facts) -> String {
    match (facts.jimaku, facts.elsewhere()) {
        (None, _) => "Japanese subtitles in the player, from jimaku.cc.",
        (Some(true), true) => "Set on the PC. Jimaku's files show in the player's Audio & subtitles.",
        (Some(false), true) => "Add a Jimaku key on the PC.",
        (Some(true), false) => "Saved. Jimaku's files show in the player's Audio & subtitles.",
        (Some(false), false) => "Paste an API key from jimaku.cc for Japanese subtitles in the player.",
    }
    .into()
}

fn voice_hint(facts: &Facts) -> String {
    let usual = Keymap::default();
    let keys = facts.keys.unwrap_or(&usual);
    let hint = "Lifts dialogue over music and effects.";
    if cfg!(target_os = "android") || keys.key(Action::Voice).is_empty() {
        return hint.into();
    }
    format!("{hint} Press {} in the player.", keys.hint(Action::Voice))
}

fn upscale_needs(facts: &Facts) -> Option<&'static str> {
    match facts.card? {
        card if card.upscale == "nvidia" && card.upscale_off => {
            Some("Super resolution is off in the NVIDIA App: turn it on under System, Video.")
        }
        card if card.upscale.is_empty() && !card.vlc => Some("Needs an NVIDIA RTX, Intel Arc or AMD graphics card."),
        _ => None,
    }
}

fn hdr_needs(facts: &Facts) -> Option<&'static str> {
    match facts.card? {
        card if !card.rtx => Some("Needs an NVIDIA RTX graphics card."),
        card if !card.hdr => Some("HDR is off in Windows: press Win + Alt + B to turn it on."),
        card if card.hdr_off => Some("RTX Video HDR is off in the NVIDIA App: turn it on under System, Video."),
        _ => None,
    }
}

fn open_unless(needs: Option<&'static str>, on: bool) -> Open {
    needs.filter(|_| !on).map_or(Open::Yes, Open::Off)
}

fn warned(needs: Option<&'static str>, on: bool) -> Vec<Note> {
    needs.filter(|_| on).map_or_else(Vec::new, |why| note(Tone::Waiting, why))
}

pub fn waits_for_the_card(card: &GpuVideo) -> bool {
    card.rtx && (!card.hdr || card.hdr_off) || card.upscale == "nvidia" && card.upscale_off
}

fn upscale_hint(facts: &Facts) -> String {
    let (Some(setup), Some(card)) = (facts.setup, facts.card) else { return String::new() };
    if let Some(why) = upscale_needs(facts) {
        return if facts.on("playback.gpu_upscale") { String::new() } else { why.into() };
    }
    let hint = match card.upscale.as_str() {
        "nvidia" => "Sharpens with RTX Video, in place of Anime4K in mpv.",
        "intel" => "Sharpens with Intel's video upscaling, in place of Anime4K in mpv.",
        _ => "VLC only with this graphics card.",
    };
    let vlc_counts = card.vlc && (facts.word("playback.player") == "vlc" || card.upscale.is_empty());
    let lacks = if vlc_counts { vlc_lacks(setup, setup.vlc_upscale, "3.0.19") } else { String::new() };
    format!("{hint}{lacks}")
}

fn hdr_hint(facts: &Facts) -> String {
    let (Some(setup), Some(card)) = (facts.setup, facts.card) else { return String::new() };
    if let Some(why) = hdr_needs(facts) {
        return if facts.on("playback.gpu_hdr") { String::new() } else { why.into() };
    }
    let hint = "Brighter highlights and richer colour with RTX Video HDR.";
    if facts.word("playback.player") != "vlc" {
        return hint.into();
    }
    let lacks = vlc_lacks(setup, setup.vlc_hdr, "3.0.21");
    let second = " Windows must run VLC on the RTX card: set that under System, Display, Graphics.";
    let placed = if lacks.is_empty() && card.rtx_second { second } else { "" };
    format!("{hint}{lacks}{placed}")
}

fn vlc_lacks(setup: &Setup, enough: bool, since: &str) -> String {
    match (setup.vlc.is_empty(), enough) {
        (true, _) => " VLC is not installed.".into(),
        (_, true) => String::new(),
        _ => format!(" Needs VLC {since} or newer."),
    }
}

fn tracker_status(facts: &Facts, tracker: Tracker) -> String {
    let Some(account) = facts.account(tracker) else { return String::new() };
    let named = |user: &str| if user.is_empty() { "Connected".into() } else { format!("Connected as {user}") };
    match account {
        account if account.reconnect => {
            format!("{} refused the saved login. Reconnect to resume syncing.", account.name)
        }
        account if account.connected => named(&account.user),
        account if account.configured => "Set up, not connected".into(),
        account if !account.token_url.is_empty() => "Not connected".into(),
        _ => "Not set up".into(),
    }
}

fn tracker_hint(facts: &Facts, tracker: Tracker) -> String {
    let there = facts.elsewhere().then_some("Connected and changed on the computer Yoru runs on.");
    let copies = tracker == Tracker::MyAnimeList && facts.account(tracker).is_some_and(|account| account.connected);
    let copied = copies.then_some("Import favourites copies them over once; they don't stay in sync.");
    [there, copied].into_iter().flatten().collect::<Vec<_>>().join(" ")
}

fn has_tracker(facts: &Facts, tracker: Tracker) -> Open {
    if facts.account(tracker).is_some() { Open::Yes } else { Open::No(NOT_READ_YET) }
}

fn on_host(facts: &Facts) -> Open {
    if facts.host() { Open::Yes } else { Open::No(HERE_ONLY) }
}

fn off_elsewhere(facts: &Facts) -> Open {
    if facts.elsewhere() { Open::Off(HERE_ONLY) } else { Open::Yes }
}

fn once_known<T>(known: Option<T>) -> Open {
    if known.is_some() { Open::Yes } else { Open::No(NOT_READ_YET) }
}

fn awake_hint(facts: &Facts, key: &str, on: &str, off: &str) -> String {
    let problem = facts.startup.map_or("", |startup| &startup.awake_problem);
    match (facts.on(key), problem) {
        (false, _) => off.into(),
        (true, "") => on.into(),
        _ => format!("This computer can't be kept awake: {problem}"),
    }
}

fn close_hint(facts: &Facts) -> String {
    let tray = facts.startup.is_some_and(|startup| startup.tray);
    match (facts.word("window.on_close") == "tray", tray) {
        (true, true) => {
            "Downloads and your other devices keep going. The tray icon, maybe behind the ^ arrow by the clock, \
             opens or exits Yoru."
        }
        (true, false) => {
            "Downloads and your other devices keep going. Open Yoru again to get back to it, or exit it in the \
             profile menu."
        }
        _ => "Downloads, alerts and your other devices stop with it.",
    }
    .into()
}

pub fn alerts_reach(stays: bool) -> &'static str {
    match stays {
        _ if cfg!(target_os = "android") => "Also with Yoru closed.",
        true => "Also with the window closed, while Yoru keeps running.",
        false => "Only while Yoru is open. It can keep running with its window closed.",
    }
}

fn startup_hint(facts: &Facts) -> String {
    match facts.startup {
        Some(startup) if startup.on => "Downloads, alerts and your other devices work without opening it.".into(),
        Some(startup) if !startup.other.is_empty() => {
            format!("Another copy of Yoru starts instead: {}. Turn this on to start this one.", startup.other)
        }
        _ => "Yoru starts when you open it.".into(),
    }
}

fn start_menu_hint(facts: &Facts) -> String {
    match facts.startup.and_then(|startup| startup.start_menu.as_ref()) {
        Some(menu) if menu.on => "Open the Start menu and type Yoru.".into(),
        Some(menu) if !menu.other.is_empty() => {
            format!("Another copy of Yoru is there: {}. Turn this on to show this one instead.", menu.other)
        }
        _ => "Typing Yoru there finds nothing yet.".into(),
    }
}

fn ahead_hint(facts: &Facts) -> String {
    let budget = facts.number("cache.budget_bytes") as f64;
    let largest = facts.number("quality.max_auto_bytes") as f64;
    let largest = if largest == 0. { 5. * GB } else { largest };
    if facts.on("cache.prefetch_next") && budget > 0. && budget < 2. * largest {
        let budget = size(budget);
        return format!(
            "Downloads whole episodes while one plays. Skips one that doesn't fit the {budget} for watched episodes."
        );
    }
    "Downloads whole episodes while one plays. Leave off on a slow line.".into()
}

fn moving_to<'a>(facts: &'a Facts, net: &Adapters) -> Option<&'a str> {
    let chosen = Some(facts.word("downloads.adapter")).filter(|chosen| !chosen.is_empty())?;
    if net.network.adapter != chosen {
        return Some(chosen);
    }
    let own = &net.adapters.iter().find(|adapter| adapter.name == chosen)?.addresses;
    let used = &net.network.address;
    let elsewhere = !used.split(", ").any(|address| own.iter().any(|known| known == address));
    (!net.network.waiting && !used.is_empty() && elsewhere).then_some(chosen)
}

pub fn torrents_moving(facts: &Facts) -> bool {
    facts.adapters.is_some_and(|net| moving_to(facts, net).is_some())
}

fn network_hint(facts: &Facts) -> String {
    let usual = "Pick your VPN's adapter to keep torrents on it. Only torrents use it.";
    let chosen = facts.word("downloads.adapter");
    let Some(net) = facts.adapters.filter(|_| !chosen.is_empty()) else { return usual.into() };
    if moving_to(facts, net).is_some() {
        return format!("Moving torrents to {chosen}…");
    }
    if net.network.waiting {
        let missing = !net.adapters.iter().any(|adapter| adapter.name == chosen);
        let renamed = missing && chosen.starts_with("utun") && net.adapters.iter().any(|a| a.name.starts_with("utun"));
        let rest = text(
            renamed,
            "macOS may have renamed your VPN. If it is on, pick it again.",
            "Searches and everything else still use your normal connection.",
        );
        return format!("Torrents are paused until {chosen} connects. {rest}");
    }
    let address = &net.network.address;
    let place = if address.is_empty() { String::new() } else { format!(" ({address})") };
    format!(
        "Torrents use only {chosen}{place} and pause if it disconnects. The VPN must allow torrent traffic, and peers \
         can rarely connect in through one, so expect fewer peers and slower downloads."
    )
}

fn networks(facts: &Facts) -> Vec<Choice> {
    let chosen = facts.word("downloads.adapter");
    let known = facts.adapters.map_or(&[][..], |net| &net.adapters);
    let missing = !chosen.is_empty() && !known.iter().any(|adapter| adapter.name == chosen);
    let mut choices = vec![pick("", "Any network")];
    choices.extend(missing.then(|| pick(chosen, format!("{chosen} (not connected)"))));
    choices.extend(known.iter().map(|adapter| {
        let address = adapter.addresses.first().map_or("", String::as_str);
        let vpn = if adapter.vpn { " · VPN" } else { "" };
        pick(&adapter.name, format!("{} · {address}{vpn}", adapter.name))
    }));
    choices
}

fn peers_open(facts: &Facts) -> Open {
    match facts.peers {
        _ if !facts.host() => Open::No(HERE_ONLY),
        None if facts.peers_failed => Open::Yes,
        None => Open::No(NOT_READ_YET),
        Some(peers) => supported(&peers.status),
    }
}

fn networks_open(facts: &Facts) -> Open {
    match facts.adapters {
        _ if !facts.host() => Open::No(HERE_ONLY),
        None if facts.adapters_failed => Open::Off(NOT_READ_YET),
        None => Open::No(NOT_READ_YET),
        Some(_) => Open::Yes,
    }
}

fn supported(status: &FirewallStatus) -> Open {
    if status.supported || !status.firewall.is_empty() { Open::Yes } else { Open::No("No firewall to open.") }
}

fn peers_hint(facts: &Facts) -> String {
    let Some(peers) = facts.peers else { return String::new() };
    let PeersFirewall { status, port, using, allowed, blocked } = peers;
    match () {
        _ if !status.supported => status.hint.clone(),
        _ if *using != 0 && using != port => format!(
            "Port {port} is taken by another program, so Yoru uses {using} until it restarts. Downloads still work, \
             from fewer peers."
        ),
        _ if *allowed => format!("Peers can connect to Yoru on port {port}."),
        _ if *blocked => "Windows Firewall is blocking Yoru, probably from an earlier Cancel on its prompt. \
                          Downloads find fewer peers."
            .into(),
        _ => format!(
            "Windows Firewall keeps peers from connecting in on port {port}. Downloads still work, from fewer peers."
        ),
    }
}

fn command_note(status: &FirewallStatus) -> Vec<Note> {
    let told = !status.supported && !status.command.is_empty();
    if told { note(Tone::Waiting, &status.command) } else { Vec::new() }
}

fn firewall_hint(facts: &Facts) -> String {
    let Some(firewall) = facts.firewall else {
        return "Couldn't check the firewall, so Yoru can't tell if other devices get in.".into();
    };
    let named = |public: bool| {
        let networks = firewall.status.networks.iter().filter(|n| !public || n.category == "Public");
        networks.map(|n| n.name.as_str()).collect::<Vec<_>>().join(", ")
    };
    let public = named(true);
    match firewall {
        firewall if !firewall.status.supported => firewall.status.hint.clone(),
        firewall if firewall.reachable => format!("Windows Firewall lets devices on {} connect.", named(false)),
        firewall if firewall.blocked => {
            "Windows Firewall is blocking Yoru, probably from an earlier Cancel on its prompt. Allowing it fixes that."
                .into()
        }
        _ if !public.is_empty() => format!(
            "Windows calls {public} a Public network and keeps other devices out. If it's your home Wi-Fi, set it to \
             Private, then allow Yoru below."
        ),
        _ => "Windows Firewall isn't letting other devices reach Yoru yet.".into(),
    }
}

fn firewall_open(facts: &Facts) -> Open {
    if !facts.host() || !facts.reachable() {
        return Open::No("Other devices are not allowed in.");
    }
    match facts.firewall {
        Some(firewall) => supported(&firewall.status),
        None if facts.firewall_failed => Open::Yes,
        None => Open::No(NOT_READ_YET),
    }
}

fn origin(url: &str) -> Option<(String, String)> {
    let (scheme, rest) = url.split_once("://")?;
    let scheme = scheme.to_lowercase();
    let place = rest.split(['/', '?', '#']).next()?.to_lowercase();
    let usual = if scheme == "https" { ":443" } else { ":80" };
    let place = place.strip_suffix(usual).unwrap_or(&place);
    let colon = place.rfind(':').filter(|at| !place[*at..].contains(']'));
    Some((format!("{scheme}://{place}"), place[..colon.unwrap_or(place.len())].to_string()))
}

fn pair_address(facts: &Facts) -> Option<String> {
    let direct = facts.access.filter(|access| access.reachable).and_then(|access| access.urls.first());
    if let Some(url) = direct {
        return origin(url).map(|(origin, _)| origin);
    }
    if facts.elsewhere() {
        return Some(facts.server.to_string());
    }
    let proxy = facts.access.filter(|access| access.host)?.proxy.as_ref()?;
    Some(if proxy.site.is_empty() { "the proxy's address".into() } else { proxy.site.clone() })
}

fn pairs_elsewhere(facts: &Facts) -> bool {
    facts.access.is_some_and(|access| !access.host && access.approval)
}

fn pair_open(facts: &Facts) -> Open {
    match pair_address(facts) {
        None => Open::No("No other device can reach Yoru."),
        Some(_) if pairs_elsewhere(facts) => Open::Off(HERE_ONLY),
        _ => Open::Yes,
    }
}

fn pair_hint(facts: &Facts) -> String {
    if pairs_elsewhere(facts) {
        return "Pair new devices on the computer running Yoru.".into();
    }
    let address = pair_address(facts).unwrap_or_default();
    format!("Type the code the Yoru app shows. A TV or console shows one at {address}.")
}

fn mobile_choices(alone: bool) -> Vec<Choice> {
    let all = [("ask", "Ask first"), ("saver", "Data saver"), ("full", "Full quality"), ("wifi", "Wi-Fi only")];
    let fits = |(value, _): &(&str, &str)| !alone || *value != "saver";
    all.into_iter().filter(fits).map(|(value, words)| pick(value, words)).collect()
}

fn allow_hint(facts: &Facts) -> String {
    match facts.access {
        Some(access) if access.reachable => "Phones and TVs on your network can open Yoru.",
        Some(access) if !access.problem.is_empty() => &access.problem,
        _ if facts.behind_proxy() => "Only this computer, and the proxy on it, can open Yoru.",
        _ => "Only this computer can open Yoru.",
    }
    .into()
}

fn link_hint(facts: &Facts) -> String {
    let Some(access) = facts.access else { return String::new() };
    match (access.reachable, access.host) {
        (true, _) if access.urls.is_empty() => {
            "This computer has no home-network address (not on Wi-Fi or Ethernet, or only on a VPN)."
        }
        (true, _) => "Scan with the phone's camera to open the Yoru app or the browser. Or open this on the device:",
        (_, false) => "Devices open Yoru through a proxy on the computer it runs on.",
        _ if access.proxy.is_some() => "Only this computer, and the proxy on it, can open Yoru right now.",
        _ => "Only this computer can open Yoru right now.",
    }
    .into()
}

fn link_notes(facts: &Facts) -> Vec<Note> {
    let Some(access) = facts.access.filter(|a| a.host && a.reachable && !a.urls.is_empty()) else { return Vec::new() };
    if access.urls.iter().any(|url| url.starts_with("https:")) {
        return Vec::new();
    }
    note(
        Tone::Waiting,
        "If this computer's address changes, phones must scan again. A DuckDNS name below avoids that in the browser.",
    )
}

fn proxy_hint(facts: &Facts) -> String {
    let Some(access) = facts.access else { return String::new() };
    let Some(proxy) = &access.proxy else { return String::new() };
    let from = if proxy.client.is_empty() { String::new() } else { format!("from {} ", proxy.client) };
    let opens = if proxy.site.is_empty() {
        format!("the proxy's address with ?token={} added", access.token)
    } else {
        "this link".into()
    };
    format!(
        "Devices also come through a proxy on this computer, last {from}{}. Each opens {opens} once to pair.",
        facts.told_ago(proxy.seen)
    )
}

fn https_address(facts: &Facts, https: &Https) -> String {
    let name = if https.own.is_empty() { &https.domain } else { &https.own };
    let urls = facts.access.map_or(&[][..], |access| &access.urls);
    let known = urls.iter().filter_map(|url| origin(url)).find(|(_, host)| *host == name.to_lowercase());
    known.map_or_else(|| format!("https://{name}"), |(origin, _)| origin)
}

fn https_hint(facts: &Facts) -> String {
    let Some(https) = facts.https else { return "Phones install Yoru as an app only over HTTPS.".into() };
    let Https { domain, problem, home_answer, .. } = https;
    let blocked = https.at_home == Some(false);
    match https.state {
        HttpsState::Ready if blocked && !home_answer.is_empty() => format!(
            "{domain} leads to {home_answer}, not to {}, so phones on this network can't open it. Another PC may \
             use the same name. Check again points it here, which can take a few minutes.",
            here!()
        ),
        HttpsState::Ready if blocked => format!(
            "Your router won't answer {domain} with {}'s address (DNS rebind protection), so phones on this \
             network can't open it. Allow the name in the router's rebind exceptions, then check again. Until then \
             the QR code uses the plain link.",
            here!()
        ),
        HttpsState::Ready => {
            let address = https_address(facts, https);
            let ends = ends(facts, https);
            let checking = " Still checking that phones on this network can open it.";
            let checking = if https.at_home.is_none() { checking } else { "" };
            let renews = if ends.is_empty() || !problem.is_empty() {
                String::new()
            } else {
                format!(" Renews itself; current certificate ends {ends}.")
            };
            format!("Ready at {address}. Open it on the phone and choose Install app.{checking}{renews}")
        }
        HttpsState::Working => format!("Getting a certificate for {domain}. This takes a minute or two."),
        HttpsState::Error => format!("Could not get a certificate yet: {problem}. Yoru keeps trying."),
        _ if !https.own.is_empty() => format!(
            "Ready at {}, with your own certificate. Open it on the phone and choose Install app.",
            https_address(facts, https)
        ),
        _ => "Phones install Yoru as an app only over HTTPS. Make a free name at duckdns.org and paste it and its \
              token here."
            .into(),
    }
}

fn ends(facts: &Facts, https: &Https) -> String {
    if https.expires == 0 { String::new() } else { facts.told_ago(https.expires) }
}

fn https_notes(facts: &Facts) -> Vec<Note> {
    let Some(https) = facts.https.filter(|h| h.state == HttpsState::Ready && !h.problem.is_empty()) else {
        return Vec::new();
    };
    let ends = match ends(facts, https) {
        ends if ends.is_empty() => String::new(),
        ends => format!(" The certificate ends {ends}."),
    };
    let rest = match https.problem.starts_with("the certificate") {
        false => format!(" Until then phones may not reach this address.{ends}"),
        true if ends.is_empty() => String::new(),
        true => format!("{ends} After that, phones can't open Yoru at this address."),
    };
    note(Tone::Waiting, format!("{}. Yoru keeps trying.{rest}", capital(&https.problem)))
}

fn approval(facts: &Facts) -> Approval {
    facts.devices.map_or(Approval::Never, |devices| devices.mode)
}

fn approval_hint(facts: &Facts) -> String {
    match approval(facts) {
        Approval::Once => "A new device waits until you accept it here, then is remembered.".into(),
        Approval::Always => {
            let minutes = facts.devices.map_or(30, |devices| devices.idle_minutes);
            format!("A device waits until you accept it, and asks again after {minutes} minutes away or a restart.")
        }
        _ => "Any device with the link gets in. Choose Once to accept and remove devices one by one.".into(),
    }
}

fn device_lines(facts: &Facts) -> Vec<Line> {
    let listed = facts.devices.map_or(&[][..], |devices| &devices.devices);
    let asks = approval(facts) != Approval::Never;
    let line = |device: &crate::server::devices::Device| {
        let status = match device.status {
            DeviceStatus::Pending => "waiting for you",
            DeviceStatus::Denied => "declined",
            DeviceStatus::Lapsed => "accepted, will ask again",
            _ => "accepted",
        };
        let place = if device.addr.is_empty() { "through a proxy" } else { &device.addr };
        let used = match device.seen_at {
            0 => String::new(),
            at => format!(" · used {}", facts.told_since(at)),
        };
        let asked = facts.told_ago(device.requested_at);
        Line {
            id: device.id.clone(),
            title: device.name.clone(),
            about: format!("{place} · {status} · asked {asked}{used}"),
            words: "",
        }
    };
    listed.iter().filter(|device| asks || device.status != DeviceStatus::Pending).map(line).collect()
}

fn refused_to_start(update: &Update) -> bool {
    let latest = update.latest.as_ref();
    update.stage == UpdateStage::Idle && latest.is_some_and(|l| update.error.contains(&format!(" {} ", l.version)))
}

fn newest(update: &Update) -> &str {
    update.latest.as_ref().map_or("", |latest| &latest.version)
}

pub fn newer_phone_app(update: &Update, own: &str) -> Option<(String, String)> {
    if update.by_link {
        let latest = update.latest.as_ref().filter(|latest| update.available && !latest.url.is_empty())?;
        return Some((latest.version.clone(), latest.url.clone()));
    }
    let there = if newer(newest(update), &update.current) { newest(update) } else { &update.current };
    let link = || format!("https://github.com/Tons-7/yoru/releases/download/v{there}/yoru-phone.apk");
    newer(there, own).then(|| (there.to_string(), link()))
}

pub fn update_percent(update: &Update) -> Option<i64> {
    (update.total > 0).then(|| (update.bytes as f64 / update.total as f64 * 100.).round() as i64)
}

fn not_checked(error: &str, again: &str) -> String {
    if error.starts_with("Get \"") {
        return format!("Couldn't check for updates{again}. GitHub didn't answer.");
    }
    format!("Couldn't check for updates{again}: {}.", error.trim_end_matches('.'))
}

fn update_line(facts: &Facts) -> String {
    let Some(update) = facts.update else { return String::new() };
    if facts.updated_by_hand() {
        return format!("Yoru {}", update.current);
    }
    let version = if update.staged.is_empty() { newest(update) } else { &update.staged };
    match update.stage {
        UpdateStage::Downloading => match update_percent(update) {
            Some(percent) => format!("Downloading… {percent}%"),
            None => "Downloading…".into(),
        },
        UpdateStage::Verifying => "Verifying…".into(),
        UpdateStage::Ready if facts.elsewhere() => format!("{version} is downloaded."),
        UpdateStage::Ready => format!("{version} is downloaded. Restart to finish."),
        UpdateStage::Restarting => "Restarting into the new version…".into(),
        UpdateStage::Failed if update.error.is_empty() => "Update failed".into(),
        UpdateStage::Failed => update.error.clone(),
        _ if update.available && refused_to_start(update) => update.error.clone(),
        _ if update.available && update.latest.is_some() => format!("{} is available", newest(update)),
        _ if !update.check_error.is_empty() => running(update, &not_checked(&update.check_error, "")),
        _ if !update.checked_at.is_empty() => running(update, "Up to date"),
        _ => running(update, "Not checked yet"),
    }
}

fn running(update: &Update, state: &str) -> String {
    if update.current.is_empty() { state.into() } else { format!("Yoru {} · {state}", update.current) }
}

fn update_hint(facts: &Facts) -> String {
    let Some(update) = facts.update else { return String::new() };
    if facts.updated_by_hand() {
        return "To update, install a newer Yoru over this one.".into();
    }
    let mut parts = Vec::new();
    if update.by_link && update.available {
        parts.push("It downloads in your browser. Open it there to install it over this one.".into());
    }
    if update.available && !update.check_error.is_empty() {
        parts.push(not_checked(&update.check_error, " again"));
    }
    if let Some(at) = unix(&update.checked_at) {
        let did = if update.check_error.is_empty() { "Checked" } else { "Tried" };
        let dot = if facts.elsewhere() { "." } else { "" };
        parts.push(format!("{did} {}{dot}", facts.told_ago(at)));
    }
    if facts.elsewhere() {
        let there = "Yoru checks by itself on the computer it runs on.";
        parts.push(text(update.available, "Update it on the computer Yoru runs on.", there));
    }
    parts.join(" ")
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UpdateStep {
    Check,
    Download,
    Restart,
    Fetch,
}

pub fn update_buttons(update: &Update) -> Vec<(UpdateStep, String, bool)> {
    let busy = update.changing();
    let mut buttons = vec![(UpdateStep::Check, "Check now".to_string(), !busy)];
    if !update.available {
        return buttons;
    }
    if update.by_link {
        buttons.push((UpdateStep::Fetch, format!("Get {}", newest(update)), true));
        return buttons;
    }
    buttons.push(match update.stage {
        UpdateStage::Restarting => (UpdateStep::Restart, "Restarting…".into(), false),
        UpdateStage::Ready => (UpdateStep::Restart, "Restart to update".into(), true),
        _ if busy => (UpdateStep::Download, "Downloading…".into(), false),
        UpdateStage::Failed => (UpdateStep::Download, "Try again".into(), true),
        _ => (UpdateStep::Download, format!("Download {}", newest(update)), true),
    });
    buttons
}

pub fn update_pill(update: &Update) -> Option<(Option<UpdateStep>, String)> {
    update.latest.as_ref().filter(|_| update.available)?;
    Some(match update.stage {
        UpdateStage::Downloading if update.total > 0 => {
            (None, format!("Downloading update {}%", update_percent(update).unwrap_or(0)))
        }
        UpdateStage::Downloading | UpdateStage::Verifying => (None, "Downloading update".into()),
        UpdateStage::Ready => (Some(UpdateStep::Restart), "Restart to update".into()),
        UpdateStage::Restarting => (None, "Restart to update".into()),
        UpdateStage::Failed => (None, "Update failed".into()),
        _ => (Some(UpdateStep::Download), "Update".into()),
    })
}

fn update_auto_hint(facts: &Facts) -> String {
    match facts.update {
        Some(update) if update.fixed => "A copy built from source doesn't update. Released versions do.".into(),
        _ if facts.elsewhere() => HERE_ONLY.into(),
        Some(update) if refused_to_start(update) && facts.on("update.auto") => {
            format!("Skips {} and waits for the next version.", newest(update))
        }
        _ => "Downloads new versions by itself. You choose when to restart.".into(),
    }
}

fn update_auto_open(facts: &Facts) -> Open {
    if facts.updated_by_hand() {
        return Open::No("It can't update itself.");
    }
    if facts.built_from_source() { Open::Off("Built from source.") } else { off_elsewhere(facts) }
}

fn unix(stamp: &str) -> Option<i64> {
    stamp.parse::<Timestamp>().ok().map(Timestamp::as_second)
}

fn part_lines(facts: &Facts) -> Vec<Line> {
    let parts = facts.setup.map_or(&[][..], |setup| &setup.components);
    let line = |part: &Component| {
        let newer = !part.latest.is_empty() && !part.version.is_empty() && part.latest != part.version;
        let about = match part {
            part if !part.problem.is_empty() => part.problem.clone(),
            part if part.present && newer => format!("{} · {} is out", part.version, part.latest),
            part if part.present && part.version == "built in" => "Built in".into(),
            part if part.present => part.version.clone(),
            part if part.name == "player" => format!("{} · needed to play", part.size),
            part => format!("{} · {}", part.size, if part.required { "required" } else { "optional" }),
        };
        Line { id: part.name.clone(), title: part.label.clone(), about, words: "" }
    };
    let own = ["player", "motion"];
    let first = own.iter().filter_map(|name| parts.iter().find(|part| part.name == *name));
    first.chain(parts.iter().filter(|part| !own.contains(&part.name.as_str()))).map(line).collect()
}

fn converting_hint(facts: &Facts) -> String {
    let Some(setup) = facts.setup else { return String::new() };
    let formats = setup.formats.iter().map(|f| if f == "av1" { "AV1" } else { "HEVC" });
    let formats = formats.collect::<Vec<_>>().join(" or ");
    let how = match () {
        _ if setup.encoder_resting => {
            "The graphics card refused, so the processor converts for now. Yoru tries the card again within 10 minutes."
                .into()
        }
        _ if setup.encoder == "libx264" => {
            "No graphics card encoder works here, so the processor converts: slower, and seeking waits longer.".into()
        }
        _ if formats.is_empty() => "On the graphics card.".into(),
        _ => {
            format!("On the graphics card, in {formats} for devices that play it: a sharper picture for the same data.")
        }
    };
    let hdr = match setup.tone_mapper.as_str() {
        "libplacebo" => "HDR is tone-mapped on the graphics card.",
        "zscale" => "HDR is tone-mapped on the processor.",
        _ => "HDR can't be tone-mapped with this ffmpeg.",
    };
    format!("{how} {hdr}")
}

fn converting_notes(facts: &Facts) -> Vec<Note> {
    let Some(setup) = facts.setup.filter(|setup| !setup.config_path.is_empty()) else { return Vec::new() };
    let brew = setup.encoder.contains("videotoolbox") || setup.components.iter().any(|c| c.manual.starts_with("brew "));
    if !brew || matches!(setup.tone_mapper.as_str(), "libplacebo" | "zscale") {
        return Vec::new();
    }
    note(Tone::Waiting, "For HDR, install the full ffmpeg, then restart Yoru: brew install ffmpeg-full")
}

pub fn encoder_name(encoder: &str) -> String {
    let (format, maker) = encoder.split_once('_').unwrap_or(("", encoder));
    let maker = match maker {
        "nvenc" => "NVIDIA",
        "qsv" => "Intel Quick Sync",
        "amf" => "AMD",
        "videotoolbox" => "Apple VideoToolbox",
        "vaapi" => "VAAPI",
        "libx264" => "Software",
        _ => return encoder.into(),
    };
    match format {
        "hevc" => format!("{maker} · HEVC"),
        "av1" => format!("{maker} · AV1"),
        _ => maker.into(),
    }
}

const JOB_NAMES: [(&str, &str); 13] = [
    ("cache-sweep", "Storage clean-up"),
    ("readied-sweep", "Unplayed next episodes clean-up"),
    ("anilist-sync", "AniList sync"),
    ("mal-sync", "MyAnimeList sync"),
    ("release-watch", "New episode check"),
    ("filler-data", "Filler lists"),
    ("seadex", "SeaDex picks"),
    ("group-tiers", "Release group ratings"),
    ("update-check", "Update check"),
    ("corpus", "Anime title list"),
    ("library-scan", "Local folder scan"),
    ("airing-refresh", "Airing times"),
    ("pinned-tools", "Smooth motion files"),
];

fn says_job(words: &[String]) -> bool {
    let about = ["Background jobs", "Syncing, release checks and data mirrors.", "tasks schedule sync"];
    let names = JOB_NAMES.iter().flat_map(|(id, name)| [*id, *name]);
    says(words, &about.into_iter().chain(names).collect::<Vec<_>>())
}

fn job_every(every: &str) -> String {
    let mut seconds = 0.;
    let mut rest = every;
    while let Some(end) = rest.find(|c: char| !c.is_ascii_digit() && c != '.') {
        let number: f64 = rest[..end].parse().unwrap_or(0.);
        let unit = &rest[end..];
        let unit = &unit[..unit.find(|c: char| c.is_ascii_digit()).unwrap_or(unit.len())];
        rest = &rest[end + unit.len()..];
        seconds += match unit {
            "h" => number * 3600.,
            "m" => number * 60.,
            "s" => number,
            _ => 0.,
        };
    }
    let (days, hours) = (seconds / 86_400., seconds / 3600.);
    match () {
        _ if seconds == 0. => format!("every {every}"),
        _ if days == 1. => "daily".into(),
        _ if days.fract() == 0. => format!("every {days} days"),
        _ if hours == 1. => "hourly".into(),
        _ if hours.fract() == 0. => format!("every {hours} hours"),
        _ if seconds >= 60. => format!("every {} min", (seconds / 60.).round()),
        _ => format!("every {seconds} s"),
    }
}

fn job_lines(facts: &Facts) -> Vec<Line> {
    let line = |job: &Job| {
        let known = JOB_NAMES.iter().find(|(name, _)| *name == job.name);
        let mut about = vec![job_every(&job.every)];
        about.extend(unix(&job.last_run).filter(|at| *at > 0).map(|at| format!("last {}", facts.told_ago(at))));
        let failed = if job.failures > 0 { format!(" · {} failed", job.failures) } else { String::new() };
        about.push(format!("{} {}{failed}", job.runs, plural(job.runs, "run", "runs")));
        if !job.last_error.is_empty() {
            about.push("Last run failed; tries again by itself.".into());
        }
        let title = known.map_or(job.name.as_str(), |(_, title)| title).to_string();
        let words = known.map_or("", |(name, _)| name);
        Line { id: job.name.clone(), title, about: about.join(" · "), words }
    };
    facts.jobs.unwrap_or_default().iter().map(line).collect()
}

struct Source {
    name: &'static str,
    gives: &'static str,
    list: &'static str,
    from: &'static str,
}

const fn source(name: &'static str, gives: &'static str, list: &'static str, from: &'static str) -> Source {
    Source { name, gives, list, from }
}

const SOURCES: [Source; 9] = [
    source("AniList", "Show details, lists and schedules", "", ""),
    source(
        "MyAnimeList, through Tenrai",
        "Missing English episode titles, filler and recap flags, cast and staff",
        "",
        "",
    ),
    source("TheTVDB and AniDB, through ani.zip", "Episode titles, numbering and pictures", "", ""),
    source("AniSkip", "Opening and ending times", "", ""),
    source("SeaDex", "The best release of a show", "seadex", ""),
    source("TRaSH Guides", "Release group grades (MIT License)", "trash", ""),
    source("AniFiller and Anime Filler List", "Filler episodes", "filler", " from AniFiller"),
    source(
        "manami-project's anime-offline-database",
        "Anime names and the links between sites (Open Database License)",
        "manami",
        "",
    ),
    source("nattadasu's animeApi", "The links between sites", "animeapi", ""),
];

pub const TVDB_LINK: &str = "https://thetvdb.com";

fn source_lines(facts: &Facts) -> Vec<Line> {
    let line = |source: &Source| {
        let dates = facts.new_data.filter(|_| !source.list.is_empty());
        let about = dates.map_or(source.gives.to_string(), |dates| {
            let day = dates.get(source.list).filter(|at| **at != 0).map(|at| facts.told_day(*at));
            let day = day.unwrap_or_else(|| "not known yet".into());
            format!("{} · Last new data{}: {day}", source.gives, source.from)
        });
        Line { id: source.name.into(), title: source.name.into(), about, words: "" }
    };
    SOURCES.iter().map(line).collect()
}

pub fn folders(facts: &Facts) -> Vec<Line> {
    let Some(setup) = facts.setup else { return Vec::new() };
    let budget = match facts.number("cache.budget_bytes") {
        0 => setup.cache_budget,
        budget => budget,
    } as f64;
    let episodes = match facts.cache {
        Some(cache) if cache.away => {
            "The episodes drive isn't connected. Connect it to play and download episodes.".into()
        }
        Some(cache) if budget > 0. => format!("{} of {}", size(cache.bytes as f64), size(budget)),
        _ => format!("Watched episodes stay, up to {}.", size(budget)),
    };
    let own = match setup.library_folders {
        0 => "Episodes you already have on this computer, played without downloading.".into(),
        n => format!("{n} {} of episodes you already have", plural(n, "folder", "folders")),
    };
    let line = |id: &str, title: &str, about: String| Line { id: id.into(), title: title.into(), about, words: "" };
    vec![
        line("data", "History and settings", "What you watched, your lists and every choice in Settings.".into()),
        line("cache", "Episodes", episodes),
        line("bin", "Programs", "The player and the other programs Yoru uses.".into()),
        line("own", "Your own files", own),
    ]
}

fn folder_notes(facts: &Facts) -> Vec<Note> {
    let Some(setup) = facts.setup else { return Vec::new() };
    let mut notes = Vec::new();
    let mut warn = |yes: bool, text: String| {
        if yes {
            notes.push(Note { tone: Tone::Waiting, text });
        }
    };
    warn(
        facts.host() && setup.temporary && !facts.mac,
        "Yoru is running from inside the zip, so the programs and episodes it downloads are lost. Extract it to a \
         folder of its own first."
            .into(),
    );
    warn(
        setup.synced,
        "The episodes folder is synced by OneDrive, so every episode is uploaded. Exit Yoru, then move Yoru's folder, \
         or cache_dir in config.toml, out of OneDrive."
            .into(),
    );
    warn(!setup.tls_problem.is_empty(), setup.tls_problem.clone());
    warn(
        !setup.stray_config.is_empty(),
        format!(
            "There is a config.toml.txt next to config.toml. Yoru only reads config.toml, so move your changes into it \
             and delete the .txt one. {}",
            setup.stray_config
        ),
    );
    warn(
        !setup.unknown_config.is_empty(),
        format!("Yoru ignored these lines in config.toml. Check their spelling. {}", setup.unknown_config.join(", ")),
    );
    notes
}

fn in_use_hint(facts: &Facts) -> String {
    let told =
        |cache: &Cache| format!("{} kept · {} not kept", size(cache.kept_bytes as f64), size(cache.bytes as f64));
    facts.cache.map_or_else(|| "Loading…".into(), told)
}

pub static GROUPS: [Group; 43] = [
    Group::new(
        Tab::Playback,
        "Automatic",
        "Changing Auto play or Auto next in the player changes it here too.",
        "",
        &[
            switch(
                "playback.autoplay",
                true,
                "Auto play",
                "Starts as soon as the page opens.",
                "autoplay start playing when opened",
            ),
            switch(
                "playback.autonext",
                false,
                "Auto next episode",
                "Counts down at the end, then plays the next.",
                "autonext countdown play next by itself",
            ),
            choice(
                "playback.still_watching",
                "3",
                &[("0", "Never"), ("2", "After 2 episodes"), ("3", "After 3 episodes"), ("5", "After 5 episodes")],
                "Ask if still watching",
                "",
                "still watching asleep sleep binge pause",
            )
            .told(|f| {
                let hint = "After this many episodes untouched, Auto next stops and asks.";
                text(f.on("playback.autonext"), hint, NEEDS_NEXT)
            })
            .open(|f| needs(f.on("playback.autonext"), NEEDS_NEXT))
            .under(),
            switch(
                "playback.ask_score",
                true,
                "Ask for a score",
                "After the last episode of a season or film.",
                "rate rating score stars review prompt",
            )
            .since("2026.12.16"),
            switch(
                "playback.skip_filler",
                false,
                "Skip filler and recap episodes",
                "In auto-download, download ahead and Next. Each show can differ, from its page.",
                "canon auto-download automatic release",
            ),
            choice(
                "sync.progress_at",
                "0.9",
                &[
                    ("0.8", "80%"),
                    ("0.85", "85%"),
                    ("0.9", "90%"),
                    ("0.95", "95%"),
                    ("ed", "When the ending starts"),
                ],
                "Counts as watched at",
                "",
                "watched threshold progress percent credits ending",
            )
            .told(|f| {
                let ending = "When the ending song starts, or at 90% if that is unknown.";
                let share = "How far in an episode is ticked and synced to your tracker.";
                text(f.word("sync.progress_at") == "ed", ending, share)
            }),
        ],
    ),
    Group::new(
        Tab::Playback,
        "Skipping",
        "Button shows a Skip button; Auto skips for you, with Undo. Each show can differ, from its watch page.",
        "",
        &[
            choice("playback.autoskip_op", "button", SKIPS, "Skip openings", "", "intro op skip button auto")
                .read(|f| skip_mode(f, "playback.autoskip_op"))
                .since("2026.10.30.2"),
            choice("playback.autoskip_ed", "button", SKIPS, "Skip endings", "", "outro ed credits skip button auto")
                .read(|f| skip_mode(f, "playback.autoskip_ed"))
                .since("2026.10.30.2"),
            switch(
                "playback.skip_keep_bookends",
                true,
                "Keep the songs on a first and last episode",
                "A first episode's opening and a finale's ending still play.",
                "first episode finale opening ending songs",
            )
            .under(),
            switch(
                "playback.autoskip_recap",
                false,
                "Skip recap scenes",
                "The part that retells the last episode.",
                "recap previously",
            ),
            switch(
                "playback.autoskip_preview",
                false,
                "Skip previews",
                "Next-episode previews and eyecatch breaks.",
                "preview next episode eyecatch",
            ),
            list(
                "playback.skip_chapters",
                "Sponsor, Logo",
                "More chapters to skip",
                "Comma separated. Chapters named with these are skipped.",
                "chapters skip names custom",
            ),
            row("skip-finder", Kind::Status, "Find openings and endings", "", "detect find intro chromaprint")
                .told(finder_hint)
                .read(|f| f.finder.map_or(String::new(), |finder| text(finder.available, "Available", "Unavailable"))),
            switch(
                "skips.share",
                false,
                "Share skip times with AniSkip",
                "Sends missing times and votes, anonymously. Only the show, episode and times.",
                "aniskip share submit vote contribute",
            ),
        ],
    ),
    Group::new(
        Tab::Playback,
        "Player",
        "",
        "",
        &[
            choice(
                "playback.player",
                "browser",
                &[("browser", "In browser"), ("mpv", "mpv"), ("vlc", "VLC")],
                "Default player",
                "mpv and VLC play on this computer only; phones and TVs use the browser.",
                "mpv vlc external",
            )
            .noted(player_notes)
            .buttons(&["Install"])
            .native("The first choice is Yoru's own player, saved as browser. mpv and VLC stay."),
            row(
                "keyboard-shortcuts",
                Kind::Action,
                "Keyboard shortcuts",
                "Change the player's keys on this device.",
                "keys hotkeys keyboard accessibility screen reader",
            )
            .kept(Kept::Device("yoru.keys"))
            .buttons(&["Change keys"])
            .since("2026.10.25")
            .native("The list loses Keys work: Anywhere on the page or In the player only."),
        ],
    ),
    Group::new(
        Tab::Playback,
        "Casting",
        "To a TV at home, from the player's menu.",
        "chromecast google tv cast samsung lg sony dlna airplay apple",
        &[switch(
            "cast.burn_subtitles",
            false,
            "Draw subtitles into the picture",
            "",
            "burn burned subtitles signs fonts",
        )
        .told(|f| {
            let on = "The TV shows them as here, signs included. Needs the episode downloaded.";
            text(f.on("cast.burn_subtitles"), on, "Off: the TV shows plain text. Turn on to keep fonts and signs.")
        })],
    ),
    Group::new(
        Tab::Language,
        "Audio and subtitles",
        "",
        "",
        &[
            choice(
                "audio.prefer",
                "sub",
                &[("sub", "Japanese"), ("dub", "English dub"), ("either", "Either")],
                "Audio preference",
                "",
                "sub dub dubbed subbed language japanese english whichever is ready first",
            ),
            row("subtitle.languages", Kind::Order, "Subtitle languages", "", "subs captions")
                .kept(Kept::Server("subtitle.languages"))
                .default(r#"["en"]"#)
                .fixed(LANGUAGES)
                .told(|f| {
                    match chosen_languages(f.word("subtitle.languages")).len() {
                        0 => "None chosen: language doesn't affect which release is picked.",
                        1 => "In order, best first.",
                        _ => "Best first. To move one to the end, turn it off and on.",
                    }
                    .into()
                }),
            choice(
                "subtitle.with_dub",
                "signs",
                &[("signs", "Signs and songs only"), ("off", "Off"), ("same", "Same as with sub")],
                "Subtitles with a dub",
                "When the dub is in one of your subtitle languages.",
                "dub signs songs forced captions",
            ),
            row(
                "jimaku",
                Kind::Secret,
                "Jimaku (Japanese subtitles)",
                "",
                "japanese subtitles jimaku learning immersion api key",
            )
            .kept(Kept::Request("/api/jimaku/key"))
            .example("API key")
            .buttons(&["Save", "Remove key"])
            .told(jimaku_hint)
            .open(off_elsewhere)
            .since("2026.10.25"),
        ],
    ),
    Group::new(
        Tab::Language,
        "Subtitle style",
        "On every device.",
        "",
        &[
            choice(
                "subtitle.look",
                "",
                &[
                    ("", "As made"),
                    ("outline", "White, outlined"),
                    ("yellow", "Yellow, outlined"),
                    ("box", "White on a box"),
                    ("yellow-box", "Yellow on a box"),
                ],
                "Subtitle look",
                "Dialogue only; signs and songs stay as made. Not in VLC.",
                "subs captions style colour color outline box yellow readable",
            )
            .example("Where to next?")
            .since("2026.10.25"),
            switch(
                "subtitle.raise",
                false,
                "Raise subtitles",
                "Moves dialogue clear of text in the picture. Not when casting. Not in VLC.",
                "subs position height margin higher",
            )
            .since("2026.10.30.1"),
        ],
    ),
    Group::new(
        Tab::Language,
        "Display",
        "On every device.",
        "",
        &[
            row(
                "display.theme",
                Kind::Choice,
                "Theme",
                "",
                THEME_WORDS,
            )
            .kept(Kept::Server("display.theme"))
            .buttons(&["Change", "Done"])
            .default("moon")
            .live(|_| Theme::ALL.map(|theme| pick(theme.id(), theme.name())).to_vec())
            .read(|f| Theme::of(f.word("display.theme")).id().into())
            .since("2026.12.02"),
            switch("display.black", false, "Pure black background", "", "oled amoled dark")
                .told(|f| {
                    let mono = f.word("display.theme") == "mono";
                    text(mono, "Black and white always has it.", "Saves power on OLED screens.")
                })
                .read(|f| (f.word("display.theme") == "mono" || f.on("display.black")).to_string())
                .open(|f| match f.word("display.theme") {
                    "mono" => Open::Off("Black and white always has it."),
                    _ => Open::Yes,
                })
                .since("2026.12.02"),
            choice(
                "display.titles",
                "english",
                &[("english", "English"), ("romaji", "Romaji")],
                "Show names in",
                "",
                "english romaji titles language japanese",
            ),
            choice(
                "display.spoilers",
                "after_next",
                &[
                    ("after_next", "After the next episode"),
                    ("unwatched", "Every unwatched episode"),
                    ("off", "Off"),
                ],
                "Hide spoilers",
                "Blurs unwatched episodes and hides their titles. Press an episode's name to see it.",
                "spoilers blur hide titles synopsis thumbnails",
            ),
        ],
    ),
    Group::new(
        Tab::Language,
        "Home",
        "",
        "",
        &[
            row(
                "home.hidden",
                Kind::Several,
                "Rows on Home",
                "On every device. Reorder them with Edit Home, at the top of Home.",
                "home rows rails hide collapse for you sequels trending season upcoming",
            )
            .kept(Kept::Server("home.hidden"))
            .default("[]")
            .fixed(HOME_ROWS)
            .since("2026.10.29"),
            switch(
                "home.adult_picks",
                false,
                "Adult titles",
                "Off hides 18+ shows on Home, Schedule and Search that aren't on your list.",
                "adult 18+ nsfw hentai recommendations schedule recent search genre",
            )
            .since("2026.10.29"),
            row(
                "not-interested",
                Kind::Action,
                "Not interested",
                "",
                "not interested hidden recommendations for you sequels dismissed",
            )
            .kept(Kept::Request("/api/bookmarks"))
            .buttons(&["Show again"])
            .told(|f| match f.hidden_shows {
                0 => "Shows you hide from For you and Sequels are listed here.".into(),
                n => format!("{n} {} hidden from For you and Sequels.", plural(n as i64, "show", "shows")),
            }),
        ],
    ),
    Group::new(
        Tab::Sound,
        "Sound",
        "On every device, in the browser, mpv and VLC. Also in the player, under Settings, Sound.",
        "",
        &[
            choice("playback.voice", "off", LOUDER_VOICE, "Voice boost", "", "dialogue speech clear").told(voice_hint),
            switch(
                "playback.night",
                false,
                "Night mode",
                "Evens out loud effects and quiet lines.",
                "compress dynamic range",
            ),
            switch(
                "playback.headphones",
                false,
                "Headphones",
                "Eases hard-panned sound, as speakers in a room do.",
                "crossfeed",
            ),
            switch("playback.mono", false, "Mono", "Both channels in both ears, for voices mixed to one side.", ""),
            choice(
                "playback.boost",
                "off",
                LOUDER,
                "Volume boost",
                "Raises a quiet release, limited so nothing clips.",
                "louder gain",
            ),
        ],
    )
    .native("The line under it names the browser; here it is Yoru."),
    Group::new(
        Tab::Sound,
        "Anime4K",
        "",
        "upscale sharpen",
        &[
            switch(
                "playback.anime4k",
                false,
                "Anime4K upscaling",
                "Sharpens the picture. Needs mpv or a browser with WebGPU; phones keep it off unless turned on there.",
                "upscale sharpen sharper picture",
            )
            .native("Yoru's player does it on its own; no browser or WebGPU is needed."),
            choice(
                "playback.anime4k_mode",
                "A",
                &[
                    ("A", "A · Restore"),
                    ("B", "B · Soft restore"),
                    ("C", "C · Denoise only"),
                    ("A+A", "A+A · Restore twice"),
                    ("B+B", "B+B · Soft restore twice"),
                    ("C+A", "C+A · Denoise then restore"),
                ],
                "Mode",
                "",
                "anime4k upscale",
            )
            .told(|f| {
                let mode = f.word("playback.anime4k_mode");
                ANIME4K_MODES.iter().find(|(id, _)| *id == mode).map_or("", |(_, hint)| hint).into()
            })
            .open(|f| needs(sharper_on(f), "Needs Sharper picture."))
            .under(),
            choice(
                "playback.anime4k_size",
                "M",
                &[("S", "S"), ("M", "M"), ("L", "L"), ("VL", "VL"), ("UL", "UL")],
                "Size in mpv",
                "",
                "anime4k upscale gpu",
            )
            .told(|f| {
                let cost = match f.word("playback.anime4k_size") {
                    "S" => " Integrated graphics",
                    "M" => " Balanced default",
                    "L" => " Dedicated GPU",
                    "VL" => " Strong GPU",
                    "UL" => " High end only; diminishing returns",
                    _ => "",
                };
                format!("mpv only; each step up roughly doubles GPU cost.{cost}")
            })
            .native("Belongs under Only in mpv and VLC."),
        ],
    ),
    Group::new(
        Tab::Sound,
        "Graphics card",
        "mpv and VLC only.",
        "nvidia rtx intel arc amd driver",
        &[
            switch(
                "playback.gpu_upscale",
                false,
                "Graphics card upscaling",
                "",
                "rtx video super resolution vsr upscale sharpen",
            )
            .told(upscale_hint)
            .noted(|f| warned(upscale_needs(f), f.on("playback.gpu_upscale")))
            .open(|f| open_unless(upscale_needs(f), f.on("playback.gpu_upscale")))
            .since("2026.12.14")
            .native("Belongs under Only in mpv and VLC."),
            switch("playback.gpu_hdr", false, "Convert to HDR", "", "rtx video hdr truehdr sdr brightness")
                .told(hdr_hint)
                .noted(|f| warned(hdr_needs(f), f.on("playback.gpu_hdr")))
                .open(|f| open_unless(hdr_needs(f), f.on("playback.gpu_hdr")))
                .since("2026.12.14")
                .native("Yoru's own player does it too, so it stands with the picture."),
        ],
    )
    .open(|f| match (f.setup, f.card) {
        (Some(_), Some(_)) => Open::Yes,
        (None, _) => Open::No(NOT_READ_YET),
        _ => Open::No("Only where Yoru runs on Windows."),
    }),
    Group::new(
        Tab::Sound,
        "Smooth motion",
        "Browser player only.",
        "frame generation interpolation fps flyhigh 60fps",
        &[
            switch(
                "playback.smooth",
                false,
                "Smooth motion",
                "Adds frames for smoother motion. Phones stay off unless turned on there.",
                "frame generation interpolation fps flyhigh 60fps",
            )
            .since("2026.11.09")
            .noted(|f| warned(smooth_needs(f), smooth_on(f))),
            choice(
                "playback.smooth_rate",
                "auto",
                &[("auto", "Auto"), ("high", "Highest"), ("mid", "Middle"), ("low", "Lowest")],
                "Frame rate",
                "Even steps of each episode's frame rate, at most 120 fps.",
                "smooth motion frame generation fps",
            )
            .open(|f| needs(smooth_on(f), "Needs Smooth motion."))
            .under(),
            switch(
                "playback.smooth_held",
                false,
                "Smooth held drawings",
                "Smooths characters too, not just the camera. Fast moves can look blurry.",
                "smooth motion frame generation cadence twos",
            )
            .open(|f| needs(smooth_on(f), "Needs Smooth motion."))
            .under(),
        ],
    )
    .native("Yoru's player does it on its own, so the line under it goes or names mpv and VLC as without it."),
    Group::new(
        Tab::Sound,
        "Picture",
        "",
        "",
        &[
            switch(
                "playback.soften_flashing",
                false,
                "Soften flashing",
                "Dims sudden bright flashes, on every device, and in mpv from the next episode. Not in VLC, and not in \
                 episodes already saved on a device: save those again. Not a guarantee against photosensitive epilepsy. \
                 Episodes are converted while it's on.",
                "photosensitive epilepsy seizure flash strobe",
            )
            .noted(flash_notes)
            .since("2026.10.25")
            .native("Yoru's player converts nothing for it, so the last sentence goes. Phones still convert."),
            switch(
                "playback.mpv_hwdec",
                true,
                "Hardware decoding",
                "mpv only. Decodes on the graphics card where mpv knows it works; off if the picture glitches.",
                "hwdec gpu",
            )
            .since("2026.10.25")
            .native("Yoru's player decides by itself; the row stays for mpv, under Only in mpv and VLC."),
            switch(
                "playback.mpv_deband",
                false,
                "Smooth banding",
                "mpv only. Evens out stepped gradients in skies and shadows.",
                "deband",
            )
            .since("2026.10.25")
            .native("Yoru's player decides by itself; the row stays for mpv, under Only in mpv and VLC."),
        ],
    ),
    Group::new(
        Tab::Accounts,
        "Profile",
        "",
        "avatar photo profile image picture name nickname rename",
        &[
            row("profile-name", Kind::Choice, "Name", "", "name nickname rename display anilist myanimelist")
                .kept(Kept::Request("/api/profile/name"))
                .fixed(&[
                    ("anilist", "My AniList name"),
                    ("mal", "My MyAnimeList name"),
                    ("own", "A name of my own"),
                ])
                .default("own")
                .example("Type it here")
                .read(name_source)
                .told(|f| text(f.elsewhere(), HERE_ONLY, "How you appear in Yoru and to friends in rooms."))
                .open(off_elsewhere),
            row("profile-picture", Kind::Action, "Picture", "", "avatar photo upload")
                .kept(Kept::Request("/api/profile/avatar"))
                .buttons(&["Upload", "Change", "Remove"])
                .told(|f| {
                    let from = match f.profile.map_or("", |profile| &profile.avatar) {
                        "anilist" => "From AniList. ",
                        "mal" => "From MyAnimeList. ",
                        _ => "",
                    };
                    let shown = format!("{from}Shown in Yoru and to friends in rooms.");
                    if f.elsewhere() { HERE_ONLY.into() } else { shown }
                })
                .open(off_elsewhere)
                .native(FILE_WINDOW),
        ],
    ),
    Group::new(
        Tab::Accounts,
        "AniList",
        "Progress syncs automatically as you watch.",
        "tracker sync list account login mal",
        &[
            row("anilist", Kind::Action, "", "", "")
                .kept(Kept::Request("/api/trackers"))
                .buttons(&["Connect", "Reconnect", "Add keys", "Edit keys", "Use my own client", "Disconnect"])
                .titled(|f| tracker_status(f, Tracker::AniList))
                .told(|f| tracker_hint(f, Tracker::AniList))
                .native("The browser opens to sign in, then says you can go back to Yoru."),
            row("anilist-import", Kind::Panel, "Bring your AniList list into Yoru.", "", "")
                .kept(Kept::Request("/api/sync"))
                .buttons(&["Merge list", "Replace list"])
                .fixed(&[
                    (
                        "merge",
                        "Keeps anything AniList does not have and protects changes you have not pushed yet.",
                    ),
                    (
                        "replace",
                        "Makes your list exactly what AniList holds. Entries only in Yoru are deleted and unpushed \
                         changes are overwritten.",
                    ),
                ])
                .open(|f| match f.account(Tracker::AniList) {
                    Some(account) if account.connected => Open::Yes,
                    _ => Open::No("Not connected to AniList."),
                }),
        ],
    )
    .open(|f| has_tracker(f, Tracker::AniList)),
    Group::new(
        Tab::Accounts,
        "MyAnimeList",
        "Optional second tracker, kept in step from the same local progress.",
        "tracker sync list account login mal",
        &[row("mal", Kind::Action, "", "", "")
            .kept(Kept::Request("/api/trackers"))
            .buttons(&["Connect", "Reconnect", "Add keys", "Edit keys", "Import favourites", "Disconnect"])
            .titled(|f| tracker_status(f, Tracker::MyAnimeList))
            .told(|f| tracker_hint(f, Tracker::MyAnimeList))
            .native("The browser opens to sign in, then says you can go back to Yoru.")],
    )
    .open(|f| has_tracker(f, Tracker::MyAnimeList)),
    Group::new(
        Tab::Accounts,
        "Sync",
        "Your changes are sent right away.",
        "tracker anilist myanimelist mal list",
        &[
            switch(
                "sync.auto",
                true,
                "Check your list for changes",
                "Brings in what you change on the site. Merges, never deletes.",
                "auto sync pull import",
            ),
            number("sync.poll_seconds", "900", sync_times, "How often", "", "sync interval minutes custom")
                .read(sync_seconds)
                .open(|f| match f.on("sync.auto") {
                    true => Open::Yes,
                    false => Open::No("Needs Check your list for changes."),
                }),
        ],
    )
    .open(|f| match f.accounts.is_some_and(|accounts| accounts.iter().any(|account| account.connected)) {
        true => Open::Yes,
        false => Open::No("No tracker is connected."),
    }),
    Group::new(
        Tab::Accounts,
        "Discord",
        "",
        "",
        &[
            switch(
                "discord.enabled",
                false,
                "Show what I'm watching",
                "Your profile shows the show, episode and time left. Needs the Discord desktop app here; adult titles \
                 and shows marked private on AniList never show.",
                "rich presence status",
            ),
            switch(
                "discord.everywhere",
                false,
                "Include other devices",
                "Also what plays on a phone or TV through this Yoru.",
                "",
            )
            .under()
            .open(|f| match f.on("discord.enabled") {
                true => Open::Yes,
                false => Open::No("Needs Show what I'm watching."),
            }),
        ],
    )
    .away("Set on the computer Yoru runs on, in its own window.", "rich presence status")
    .open(|f| once_known(f.access)),
    Group::new(
        Tab::Library,
        "Your own files",
        "Anime already on this computer plays straight from disk, with no torrent.",
        "local files folders library scan disk",
        &[row(
            "local-folders",
            Kind::Panel,
            "Your own files",
            "Add a folder of anime you already have. Yoru matches each file to its show and plays it from disk, with \
             no torrent.",
            "",
        )
        .kept(Kept::Request("/api/local/paths"))
        .buttons(&["Browse…", "Add folder", "Open", "Remove", "See files", "Match files", "Scan again"])
        .told(|f| {
            let add = "Add a folder of anime you already have. Yoru matches each file to its show and plays it from \
                       disk, with no torrent.";
            text(f.elsewhere(), "Folders are added on the computer Yoru runs on.", add)
        })
        .native("A folder window of the app itself, with no wait for the server's.")],
    ),
    Group::new(
        Tab::Library,
        "Backup",
        "Your list, ratings and favourites in one file. Importing merges: progress never moves backwards.",
        "export import myanimelist xml json",
        &[
            row("export", Kind::Action, "Export", "JSON to import again, text to read", "")
                .kept(Kept::Request("/api/library/export"))
                .buttons(&["JSON", "Text"])
                .native(FILE_WINDOW),
            row(
                "import",
                Kind::Action,
                "Import",
                "A file exported here, or a MyAnimeList export (.xml or .xml.gz)",
                "",
            )
            .kept(Kept::Request("/api/library/import"))
            .buttons(&["Choose file"])
            .native(FILE_WINDOW),
            row(
                "full-backup",
                Kind::Action,
                "Full backup",
                "History, lists, settings, devices and sign-ins. Episode files and config.toml are not in it. Keep it \
                 private.",
                "",
            )
            .kept(Kept::Request("/api/backup/full"))
            .buttons(&["Download"])
            .open(on_host)
            .native(FILE_WINDOW),
            row(
                "restore-backup",
                Kind::Action,
                "Restore a full backup",
                "Replaces everything here, then Yoru restarts. The current data is kept beside it.",
                "",
            )
            .kept(Kept::Request("/api/backup/full"))
            .buttons(&["Choose backup"])
            .open(on_host)
            .native(FILE_WINDOW),
        ],
    ),
    Group::new(
        Tab::Notifications,
        "Release notifications",
        "For shows with alerts on and shows you're watching.",
        "alerts new episodes follow",
        &[
            switch("notify.enabled", true, "New episode alerts", "", "enabled"),
            row(
                "alerts-here",
                Kind::Switch,
                "Alerts on this device",
                "",
                "desktop push phone notifications closed",
            )
            .kept(Kept::Device("yoru.notify.desktop"))
            .default("true")
            .buttons(&["Send a test"])
            .read(|f| (f.kept_here("yoru.notify.desktop") != "0").to_string())
            .told(|f| {
                let off = "Nothing alerts you until New episode alerts is on.";
                let reach = alerts_reach(f.word("window.on_close") == "tray");
                text(f.word("notify.enabled") == "false", off, reach)
            })
            .native("One switch and Send a test: Windows asks for no permission, HTTPS or installing."),
            choice(
                "notify.releases",
                "sub",
                &[("sub", "Subbed"), ("dub", "Dubbed"), ("both", "Both")],
                "Notify for",
                "",
                "",
            ),
        ],
    ),
    Group::new(
        Tab::Downloads,
        "Release sites",
        "Where Yoru looks for episodes.",
        "indexer nyaa tokyotosho torrent sites sources search",
        &[row("release-sites", Kind::Panel, "Release sites", "", "")
            .kept(Kept::Request("/api/sites"))
            .buttons(&["Test", "Add", "Move up", "Remove"])
            .fixed(&[("nyaa", "Nyaa-style"), ("tokyotosho", "TokyoTosho")])
            .example("example.org")
            .told(|f| {
                let here = "Yoru ships with no torrent sites. Add one below: its feed type and address.";
                text(f.elsewhere(), "No release sites yet. Add one on the computer Yoru runs on.", here)
            })],
    ),
    Group::new(
        Tab::Downloads,
        "Next episode",
        "",
        "download ahead while you watch prefetch",
        &[
            switch(
                "playback.prepare_next",
                true,
                "Find the next episode early",
                "Looks up its release, a next season or film too. Downloads nothing.",
                "prefetch prepare search ahead of time sequel",
            ),
            switch(
                "playback.ready_next",
                true,
                "Load its start near the end",
                "In the last 3 minutes, loads a few MB so it starts at once, then waits.",
                "prefetch preload ready warm buffer fast start",
            )
            .since("2026.12.16"),
            choice(
                "cache.prefetch_next",
                "0",
                &[("0", "Off"), ("1", "Next episode"), ("2", "Next 2 episodes")],
                "Download ahead while watching",
                "",
                "prefetch preload next",
            )
            .told(ahead_hint)
            .read(|f| match (f.on("cache.prefetch_next"), f.word("cache.prefetch_count")) {
                (false, _) => "0".into(),
                (true, "2") => "2".into(),
                _ => "1".into(),
            }),
            switch(
                "cache.prefetch_sequel",
                false,
                "Carry on into the next season",
                "",
                "prefetch sequel season finale",
            )
            .told(|f| {
                let on = "At a finale, downloads the next season or film too.";
                text(f.on("cache.prefetch_next"), on, NEEDS_AHEAD)
            })
            .read(|f| (f.on("cache.prefetch_next") && f.on("cache.prefetch_sequel")).to_string())
            .open(|f| if f.on("cache.prefetch_next") { Open::Yes } else { Open::Off(NEEDS_AHEAD) })
            .under()
            .since("2026.11.09"),
            switch(
                "cache.prefetch_full",
                true,
                "Keep whole episode",
                "Finishes downloading after you stop, so coming back is instant.",
                "finish complete",
            ),
        ],
    ),
    Group::new(
        Tab::Downloads,
        "Queue",
        "",
        "while you watch",
        &[
            choice(
                "downloads.while_watching",
                "pause",
                &[("pause", "Pause while the episode is still arriving"), ("continue", "Never pause")],
                "Download queue while watching",
                "",
                "pause queued wait",
            )
            .told(|f| {
                let shares = "Pausing leaves the connection to the episode you're watching. Download ahead still \
                              shares it.";
                let alone = "Pausing leaves the connection to the episode you're watching.";
                text(f.on("cache.prefetch_next"), shares, alone)
            }),
            choice(
                "downloads.on_mobile_data",
                "wait",
                &[("wait", "Wait for Wi-Fi"), ("continue", "Download anyway")],
                "Downloads on mobile data",
                "Episodes you play still load.",
                "cellular wifi metered data",
            )
            .open(|_| if crate::here::alone() { Open::Yes } else { Open::No("Only on a phone.") })
            .since(NEXT),
            choice(
                "downloads.parallel",
                "1",
                &[
                    ("1", "One at a time"),
                    ("2", "Up to 2 at a time"),
                    ("3", "Up to 3 at a time"),
                    ("5", "Up to 5 at a time"),
                ],
                "Downloads at once",
                "One finishes each episode soonest.",
                "parallel simultaneous concurrent queue",
            ),
        ],
    ),
    Group::new(
        Tab::Downloads,
        "Quality",
        "What Yoru picks when it finds an episode.",
        "releases",
        &[
            choice(
                "quality.prefer",
                "best",
                &[("best", "Best there is"), ("720p", "Up to 720p"), ("480p", "Up to 480p")],
                "Preferred quality",
                "",
                "resolution 1080p 720p 480p quality data saver best available",
            )
            .told(|f| {
                let limited = "The best release up to this; a bigger one only when nothing smaller exists.";
                let best = matches!(f.word("quality.prefer"), "" | "best");
                text(best, "The best release there is, 1080p first.", limited)
            }),
            choice(
                "quality.codec",
                "hevc",
                &[("av1", "AV1 first"), ("hevc", "HEVC first"), ("any", "No preference")],
                "Preferred video format",
                "",
                "codec av1 hevc h265 x265 format encode",
            )
            .told(|f| {
                match f.word("quality.codec") {
                    "av1" => "For Blu-ray releases. Smaller files, but older phones use more battery.",
                    "hevc" | "" => "For Blu-ray releases. Plays smoothly on almost every phone, TV and PC.",
                    "any" => "Resolution, source, seeders and groups decide.",
                    _ => "",
                }
                .into()
            }),
            choice(
                "quality.max_auto_bytes",
                "3221225472",
                &[
                    ("2147483648", "2 GB"),
                    ("3221225472", "3 GB"),
                    ("5368709120", "5 GB"),
                    ("10737418240", "10 GB"),
                    ("0", "No limit"),
                ],
                "Largest automatic episode",
                "Bigger releases are left for you to pick. Films scale by runtime.",
                "size limit remux 4k gb",
            ),
            switch(
                "quality.allow_hi10p",
                false,
                "Allow 10-bit H.264 (Hi10P)",
                "Heavy on the CPU. Off, it's only a last resort.",
                "hi10p codec",
            ),
        ],
    ),
    Group::new(
        Tab::Downloads,
        "Release groups",
        "",
        "releases fansub",
        &[
            list(
                "release.prefer_groups",
                "SubsPlease, Erai-raws",
                "Preferred release groups",
                "Comma separated. A match ranks higher.",
                "fansub uploader",
            ),
            list(
                "release.avoid_groups",
                "Group, Another",
                "Avoided release groups",
                "Comma separated. Never picked on their own.",
                "block ban fansub uploader exclude",
            ),
            list(
                "release.exclude_terms",
                "x265 mini, CamRip",
                "Excluded words",
                "Comma separated. Releases named with these are never picked on their own.",
                "block filter exclude words terms",
            ),
            switch("release.avoid_lq", false, "Avoid low-quality groups", "", "trash guides lq low quality tier").told(
                |f| {
                    let never = "TRaSH Guides' low-quality groups are never picked on their own.";
                    text(f.on("release.avoid_lq"), never, "TRaSH Guides' low-quality groups rank lower.")
                },
            ),
        ],
    ),
    Group::new(
        Tab::Downloads,
        "Auto-download",
        "Picked by the rules above.",
        "automatic",
        &[
            switch(
                "autodownload.enabled",
                false,
                "Auto-download new episodes",
                "For shows with alerts on and shows you're watching.",
                "automatic follow followed anime by themselves",
            ),
            choice(
                "autodownload.wait_hours",
                "0",
                &[
                    ("0", "Don't wait"),
                    ("1", "Up to 1 hour"),
                    ("3", "Up to 3 hours"),
                    ("6", "Up to 6 hours"),
                    ("12", "Up to 12 hours"),
                ],
                "Wait for a better release",
                "",
                "wait upgrade preferred group better release v2 repack",
            )
            .told(|f| match f.word("autodownload.wait_hours") {
                "" | "0" => "Takes the first good release. A fixed v2 still replaces it.".into(),
                hours => format!(
                    "Waits up to {hours} {} for a preferred group or the top resolution, then takes the best there is.",
                    if hours == "1" { "hour" } else { "hours" }
                ),
            }),
            row(
                "auto-download-preview",
                Kind::Action,
                "Preview auto-download",
                "What it would take next for each show, and why. Nothing is downloaded.",
                "auto download check dry run why",
            )
            .kept(Kept::Request("/api/releases/preview"))
            .buttons(&["Preview", "Preview again"]),
        ],
    ),
    Group::new(
        Tab::Downloads,
        "Connection",
        "",
        "",
        &[
            number(
                "downloads.limit_bytes",
                "0",
                speed_limits,
                "Download speed limit",
                "",
                "bandwidth throttle cap custom",
            )
            .read(|f| f.number("downloads.limit_bytes").to_string())
            .told(|f| {
                let limit = f.number("downloads.limit_bytes") as f64;
                if limit <= 0. || limit >= FULL_HD_NEEDS {
                    return "Leaves room for everything else. Streaming counts too.".into();
                }
                format!(
                    "Under about {} a 1080p episode plays faster than it downloads, so it stops to wait.",
                    speed(FULL_HD_NEEDS, f)
                )
            }),
            choice(
                "display.speed",
                "mbps",
                &[("mbps", "Mbps"), ("mbs", "MB/s")],
                "Show speeds in",
                "8 Mbps is about 1 MB/s.",
                "mbps mb/s units",
            ),
            row("downloads.adapter", Kind::Choice, "Network for torrents", "", "vpn adapter interface")
                .kept(Kept::Server("downloads.adapter"))
                .live(networks)
                .told(network_hint)
                .open(networks_open),
            choice(
                "downloads.upload",
                "while_downloading",
                &[("while_downloading", "While downloading"), ("never", "Never")],
                "Sharing",
                "",
                "upload seed seeding",
            )
            .told(|f| {
                let never = "Downloads get slower: peers favour those who share back.";
                let shares = "Shares only while downloading, so peers keep sending to you.";
                text(f.word("downloads.upload") == "never", never, shares)
            }),
            row("incoming-peers", Kind::Status, "Incoming peers", "", "firewall port peers torrent windows")
                .kept(Kept::Request("/api/torrent/firewall"))
                .buttons(&["Allow"])
                .read(|f| match f.peers {
                    Some(peers) if peers.allowed && (peers.using == 0 || peers.using == peers.port) => {
                        "✓ Allowed".into()
                    }
                    _ => String::new(),
                })
                .told(peers_hint)
                .noted(|f| f.peers.map(|peers| command_note(&peers.status)).unwrap_or_default())
                .open(peers_open),
        ],
    ),
    Group::new(
        Tab::Storage,
        "Space",
        "Watched episodes stay for an instant rewatch; the oldest go first. Episodes you keep don't count.",
        "cache disk",
        &[
            number(
                "cache.budget_bytes",
                "5368709120",
                budgets,
                "Budget",
                "How much watched episodes may take.",
                "size space gb cache custom tidy",
            ),
            choice(
                "cache.autodelete",
                "off",
                &[("off", "Leave it"),("keep2", "After two"), ("now", "Right away")],
                "Auto-delete watched",
                "",
                "remove clean up tidy off keep it leave right after watching once two more are watched",
            )
            .told(|f| {
                match f.word("cache.autodelete") {
                    "now" => "Each goes as soon as it is watched.",
                    "keep2" => "Keeps the one before, so going back is free.",
                    _ => "Watched episodes stay until the budget is full.",
                }
                .into()
            }),
            switch(
                "cache.autodelete_downloads",
                false,
                "Also delete kept episodes",
                "Episodes you keep go too, once watched.",
                "",
            )
            .under()
            .open(|f| match f.word("cache.autodelete") {
                "" | "off" => Open::No("Only when finished episodes are deleted."),
                _ => Open::Yes,
            }),
        ],
    ),
    Group::new(
        Tab::Storage,
        "Clean up",
        "",
        "cache disk",
        &[
            row("in-use", Kind::Action, "In use", "", "")
                .kept(Kept::Request("/api/downloads/clear"))
                .buttons(&["Clear episodes not kept"])
                .told(in_use_hint)
                .noted(|f| match f.cache {
                    Some(cache) if cache.away => {
                        note(Tone::Waiting, "The episodes drive isn't connected. Connect it before clearing.")
                    }
                    _ => Vec::new(),
                }),
            row(
                "orphaned-files",
                Kind::Action,
                "Orphaned files",
                "Files left by a crash or a delete outside Yoru.",
                "leftover clean up",
            )
            .kept(Kept::Request("/api/cache/orphans"))
            .buttons(&["Find"]),
        ],
    ),
    Group::new(
        Tab::Storage,
        "Where things go",
        "Folders Yoru reads and writes.",
        "folder path data cache location move downloads episodes saved drive disk",
        &[row("folders", Kind::Panel, "Where things go", "", "")
            .kept(Kept::Request("/api/setup/data-dir"))
            .buttons(&["Open", "Move", "Manage", "Add a folder", "Show config.toml"])
            .noted(folder_notes)],
    )
    .open(|f| once_known(f.setup)),
    Group::new(
        Tab::Devices,
        "Your other devices",
        "",
        "",
        &[row(
            "copy-setup",
            Kind::Action,
            "Copy setup between devices",
            "Release sites, AniList, settings and list, once. Each device then goes on by itself.",
            "transfer move sync import send new phone pc computer jimaku accounts torrents",
        )
        .kept(Kept::Request("/api/carry"))
        .buttons(&["Start"])
        .open(|f| needs(!f.elsewhere(), USES_THE_PC))
        .since(NEXT)],
    ),
    Group::new(
        Tab::Devices,
        "Watch on your phone or TV",
        "Devices on your network get in only with this link.",
        "devices pair qr access remote",
        &[
            row("allow-devices", Kind::Switch, "Allow other devices", "", "")
                .kept(Kept::Request("/api/access/network"))
                .default("false")
                .read(|f| f.reachable().to_string())
                .told(allow_hint)
                .open(|f| match f.access.is_some_and(|access| access.can_switch) {
                    true => Open::Yes,
                    false => Open::No("Set in config.toml, or on the computer Yoru runs on."),
                }),
            row("pairing-link", Kind::Panel, "Pairing link", "", "")
                .buttons(&["Copy"])
                .told(link_hint)
                .noted(link_notes)
                .open(|f| match f.access {
                    None => Open::No(NOT_READ_YET),
                    Some(access) if !access.reachable && access.can_switch => {
                        Open::No("Needs Allow other devices.")
                    }
                    _ => Open::Yes,
                }),
            row("pair-device", Kind::Action, "Pair a device", "", "pair code tv console remote link quick connect")
                .kept(Kept::Request("/api/pair"))
                .example("K7Q-2MX")
                .buttons(&["Pair"])
                .told(pair_hint)
                .open(pair_open)
                .since("2026.10.28"),
            row("proxy", Kind::Status, "Behind a proxy", "", "").buttons(&["Copy"]).told(proxy_hint).open(|f| {
                if f.behind_proxy() { Open::Yes } else { Open::No("No device comes through a proxy.") }
            }),
        ],
    ),
    Group::new(
        Tab::Devices,
        "Install",
        "",
        "app pwa home screen",
        &[
            row(
                "install-here",
                Kind::Action,
                "Install on this device",
                "Look in your browser's menu for Install, Add to Home screen or Add to Dock. If there is none, a \
                 bookmark works too.",
                "",
            )
            .buttons(&["Install Yoru"])
            .since("2026.10.25")
            .marked(Native::Gone("It already is the app.")),
            row(
                "https",
                Kind::Action,
                "Install as an app on a phone",
                "",
                "https duckdns certificate secure address",
            )
            .kept(Kept::Request("/api/access/https"))
            .example("myyoru.duckdns.org")
            .buttons(&["Save", "Change", "Check again", "Turn off"])
            .told(https_hint)
            .noted(https_notes)
            .open(|f| match f.host() && f.reachable() {
                true => Open::Yes,
                false => Open::No("Needs Allow other devices, on the computer Yoru runs on."),
            }),
        ],
    ),
    Group::new(
        Tab::Devices,
        "Security",
        "",
        "devices access approval firewall sign out",
        &[
            row("firewall", Kind::Panel, "Firewall", "", "")
                .kept(Kept::Request("/api/access/firewall"))
                .buttons(&["Allow through Windows Firewall", "Check again", "Open network settings"])
                .told(firewall_hint)
                .noted(|f| f.firewall.map(|firewall| command_note(&firewall.status)).unwrap_or_default())
                .open(firewall_open),
            row("approval", Kind::Choice, "Ask before letting a device in", "", "")
                .kept(Kept::Request("/api/access/approval"))
                .default("off")
                .fixed(&[("off", "Off"), ("once", "Once"), ("always", "Every time")])
                .read(|f| match approval(f) {
                    Approval::Other => "off".into(),
                    mode => mode.word().into(),
                })
                .told(approval_hint)
                .open(|f| once_known(f.devices)),
            row("known-devices", Kind::Panel, "Devices", "", "")
                .kept(Kept::Request("/api/access/devices"))
                .buttons(&["Accept", "Decline", "Remove"])
                .lined(device_lines)
                .open(|f| if device_lines(f).is_empty() { Open::No("No device yet.") } else { Open::Yes }),
            row("paired-devices", Kind::Action, "Paired devices", "Sign out every phone and TV that has the link.", "")
                .kept(Kept::Request("/api/access/rotate"))
                .buttons(&["Sign out all devices"]),
        ],
    )
    .away(
        "New devices, the secure address and the firewall are managed on the computer Yoru runs on, in its own window.",
        "devices access approval firewall sign out",
    )
    .open(|f| match f.elsewhere() || f.host() && (f.reachable() || f.behind_proxy()) {
        true => Open::Yes,
        false => Open::No("Other devices are not allowed in."),
    }),
    Group::new(
        Tab::Devices,
        "This device",
        "Streaming here, away from the computer Yoru runs on.",
        "mobile data cellular quality wifi saver",
        &[
            row(
                "on-mobile-data",
                Kind::Choice,
                "On mobile data",
                "Ask first shows the episode's size before it plays. Applies whenever this device is away from home.",
                "",
            )
            .kept(Kept::Device("yoru.mobileData"))
            .default("ask")
            .live(|_| mobile_choices(crate::here::alone()))
            .told(|_| {
                let known = "Ask first shows the episode's size before it plays.";
                let unsure = "Ask first shows the episode's size before it plays. Applies whenever this device is \
                              away from home.";
                text(crate::parts::on_phone(), known, unsure)
            })
            .since("2026.10.25")
            .marked(Native::OnlyAway("On its own computer Yoru never streams over a phone network.")),
            row(
                "streaming-quality",
                Kind::Choice,
                "Streaming quality",
                "Away from home, Auto lowers it when the connection can't keep up.",
                "",
            )
            .kept(Kept::Device("yoru.quality"))
            .default("auto")
            .fixed(&[
                ("auto", "Auto"),
                ("original", "Original"),
                ("1080", "1080p"),
                ("720", "720p"),
                ("480", "480p"),
            ])
            .since("2026.10.25")
            .marked(Native::OnlyAway("On its own computer Yoru plays the file itself.")),
        ],
    ),
    Group::new(
        Tab::Computer,
        "This computer",
        "How Yoru runs on the computer it's installed on.",
        "",
        &[
            choice(
                "window.mode",
                "fullscreen",
                &[("fullscreen", "Full screen"), ("maximized", "Maximised")],
                "Open Yoru",
                "",
                "window fullscreen maximized",
            )
            .told(|f| text(f.mac, "From the next start.", "From the next start. F11 switches either way."))
            .native("Works at once, as the app owns its window."),
            choice(
                "window.on_close",
                "exit",
                &[],
                "When the window closes",
                "",
                "close exit quit tray background minimize",
            )
            .live(|f| {
                let tray = f.startup.is_some_and(|startup| startup.tray);
                vec![
                    pick("exit", "Exit Yoru"),
                    pick("tray", if tray { "Keep running in the tray" } else { "Keep running" }),
                ]
            })
            .read(|f| text(f.word("window.on_close") == "tray", "tray", "exit"))
            .told(close_hint)
            .open(|f| once_known(f.startup)),
            row("start-at-sign-in", Kind::Switch, "", "", "startup sign in login boot autostart tray")
                .kept(Kept::Request("/api/app/startup"))
                .default("false")
                .titled(|f| match f.startup {
                    Some(startup) if !startup.tray => "Start Yoru when I sign in, in the background".into(),
                    _ => "Start Yoru when I sign in, in the tray".into(),
                })
                .read(|f| f.startup.is_some_and(|startup| startup.on).to_string())
                .told(startup_hint)
                .open(|f| if f.startup.is_some() { Open::Yes } else { Open::Off(NOT_READ_YET) }),
            row(
                "start-menu",
                Kind::Switch,
                "Yoru in the Start menu",
                "",
                "start menu shortcut search windows icon",
            )
            .kept(Kept::Request("/api/app/start-menu"))
            .default("false")
            .read(|f| f.startup.and_then(|s| s.start_menu.as_ref()).is_some_and(|menu| menu.on).to_string())
            .told(start_menu_hint)
            .open(|f| match f.startup.and_then(|startup| startup.start_menu.as_ref()) {
                Some(_) => Open::Yes,
                None => Open::No("Only where there is a Start menu."),
            })
            .since("2026.12.26"),
            switch(
                "power.awake_watching",
                true,
                "Stay awake while another device watches",
                "",
                "sleep awake power standby phone tv cast",
            )
            .told(|f| {
                awake_hint(
                    f,
                    "power.awake_watching",
                    "A phone, TV or cast keeps this computer awake while it plays. The screen still turns off.",
                    "This computer sleeps on its own schedule, even mid-episode on another device.",
                )
            }),
            switch(
                "power.awake_downloading",
                true,
                "Stay awake while downloading",
                "",
                "sleep awake power standby downloads overnight",
            )
            .told(|f| {
                awake_hint(
                    f,
                    "power.awake_downloading",
                    "This computer stays awake until downloads finish.",
                    "Downloads stop while this computer sleeps and carry on when it wakes.",
                )
            }),
        ],
    )
    .away("These are set on the computer Yoru runs on, in its own window.", "window startup awake")
    .open(|f| once_known(f.access)),
    Group::new(
        Tab::About,
        "Yoru",
        "",
        "",
        &[
            row("update", Kind::Action, "", "", "")
                .kept(Kept::Request("/api/update/check"))
                .buttons(&["Check now", "Download", "Try again", "Restart to update"])
                .titled(update_line)
                .told(update_hint)
                .open(|f| {
                    let no = f.built_from_source() && !f.updated_by_hand();
                    if no { Open::No("Built from source.") } else { Open::Yes }
                }),
            switch(
                "update.auto",
                true,
                "Update automatically",
                "",
                "auto update automatic install upgrade download restart",
            )
            .told(update_auto_hint)
            .read(|f| (f.on("update.auto") && !f.built_from_source()).to_string())
            .open(update_auto_open)
            .since("2026.11.12"),
            row(
                "setup-guide",
                Kind::Action,
                "Setup guide",
                "The first-run steps, to go through again.",
                "onboarding setup welcome first run guide",
            )
            .buttons(&["Open"])
            .open(|f| if f.elsewhere() { Open::No(HERE_ONLY) } else { Open::Yes }),
        ],
    )
    .titled(|f| match f.update {
        Some(update) if !update.fixed => format!("Yoru {}", update.current),
        _ => "Yoru".into(),
    })
    .told(|f| {
        let released = "Updates replace only the app. Downloads, settings and history stay.";
        text(f.built_from_source() && !f.updated_by_hand(), "Development build: updates aren't checked.", released)
    })
    .open(|f| once_known(f.update)),
    Group::new(
        Tab::About,
        "What's new",
        "",
        "",
        &[row("whats-new", Kind::Panel, "What's new", "", "")],
    )
    .titled(|f| match f.update {
        Some(update) if update.updated_from.is_empty() => format!("What's new in {}", update.current),
        Some(update) => format!("What's new since {}", update.updated_from),
        None => "What's new".into(),
    })
    .open(|f| match f.update {
        Some(update) if !update.fixed && update.whats_new.iter().any(|n| !n.notes.trim().is_empty()) => Open::Yes,
        _ => Open::No("No notes to show."),
    }),
    Group::new(
        Tab::About,
        "Log",
        "What Yoru did this run and the last one. Send it only to someone you trust; it names your shows, files, \
         accounts, devices and network addresses.",
        "logs debug report bug copy save send",
        &[row("log", Kind::Action, "Yoru's log", "", "")
            .kept(Kept::Request("/api/log"))
            .buttons(&["Copy log", "Save log", "Show in folder"])
            .native(FILE_WINDOW)],
    )
    .open(on_host),
    Group::new(
        Tab::About,
        "Programs Yoru uses",
        "",
        "ffmpeg mpv components install",
        &[
            row("programs", Kind::Panel, "Programs Yoru uses", "", "")
                .kept(Kept::Request("/api/setup/install"))
                .buttons(&["Install"])
                .lined(part_lines),
            row("converting", Kind::Status, "Converting", "", "encoder gpu hdr")
                .read(|f| f.setup.map_or(String::new(), |setup| encoder_name(&setup.encoder)))
                .told(converting_hint)
                .noted(converting_notes)
                .open(|f| match f.setup.is_some_and(|setup| !setup.encoder.is_empty()) {
                    true => Open::Yes,
                    false => Open::No("ffmpeg isn't installed."),
                }),
        ],
    )
    .told(|f| {
        let here = f.setup.is_some_and(|setup| !setup.config_path.is_empty());
        let on_demand = "Downloaded on demand. Installing one takes effect straight away.";
        text(here, on_demand, "Installed on the computer Yoru runs on.")
    })
    .open(|f| once_known(f.setup)),
    Group::new(
        Tab::About,
        "Background jobs",
        "Syncing, release checks and data mirrors.",
        "tasks schedule sync",
        &[row("jobs", Kind::Panel, "Background jobs", "", "")
            .kept(Kept::Request("/api/jobs"))
            .buttons(&["Run"])
            .lined(job_lines)],
    ),
    Group::new(
        Tab::About,
        "Data",
        "Where Yoru's anime information comes from. Yoru isn't affiliated with any of them.",
        "credits license sources",
        &[row("sources", Kind::Panel, "Data", "", "").lined(source_lines)],
    ),
];

fn name_source(facts: &Facts) -> String {
    let named = |id: &str| facts.account(id.into()).is_some_and(|a| a.connected && !a.user.is_empty());
    let chosen = facts.profile.map_or("", |profile| profile.name_from.word());
    let chosen = if chosen.is_empty() { "anilist" } else { chosen };
    if chosen == "own" {
        return chosen.into();
    }
    [chosen, "anilist", "mal"].into_iter().find(|id| named(id)).unwrap_or("own").into()
}

pub const HOST_ONLY: [&str; 6] = [
    "downloads.adapter",
    "discord.enabled",
    "discord.everywhere",
    "power.awake_watching",
    "power.awake_downloading",
    "update.auto",
];

pub struct Unlisted {
    pub kept: Kept,
    pub default: &'static str,
    pub choices: Pairs,
    pub place: &'static str,
}

const fn unlisted(kept: Kept, default: &'static str, choices: Pairs, place: &'static str) -> Unlisted {
    Unlisted { kept, default, choices, place }
}

const ON_OFF: Pairs = &[("false", "Off"), ("true", "On")];

pub const UNLISTED: [Unlisted; 18] = [
    unlisted(Kept::Server("display.accent"), "", &[], "The custom colour, under Theme."),
    unlisted(
        Kept::Server("cache.prefetch_count"),
        "1",
        &[("1", "Next episode"), ("2", "Next 2 episodes")],
        "Saved with Download ahead while watching.",
    ),
    unlisted(Kept::Server("subtitle.delay"), "", &[], "One show's delay, kept from the player's Audio & subtitles."),
    unlisted(Kept::Server("schedule.mine"), "false", ON_OFF, "Schedule: only shows on the list."),
    unlisted(Kept::Server("recent.mine"), "false", ON_OFF, "Recently released: only shows on the list."),
    unlisted(Kept::Server("autodownload.want"), "", &[], "One show's episode to download once it is out."),
    unlisted(Kept::Server("seadex.dismissed"), "", &[], "One show's better copy that was turned down."),
    unlisted(Kept::Server("settings.new_seen"), "", &[], "The version whose new settings were seen."),
    unlisted(Kept::Device("yoru.player.volume"), "1", &[], "The player's volume, 0 to 1."),
    unlisted(Kept::Device("yoru.player.muted"), "false", ON_OFF, "The player's mute."),
    unlisted(
        Kept::Device("yoru.player.rate"),
        "1",
        &[("0.75", "0.75×"), ("1", "1×"), ("1.25", "1.25×"), ("1.5", "1.5×"), ("2", "2×")],
        "The player's speed.",
    ),
    unlisted(
        Kept::Device("yoru.player.subScale"),
        "1",
        &[("0.75", "XS"), ("0.9", "S"), ("1", "M"), ("1.15", "L"), ("1.3", "XL"), ("1.5", "XXL")],
        "Subtitle size, in the player's Audio & subtitles.",
    ),
    unlisted(
        Kept::Device("yoru.anime4k"),
        "auto",
        &[("auto", "Auto"), ("off", "Off"), ("light", "Light"), ("balanced", "Balanced"), ("full", "Full")],
        "On this device, in the player's Sharper picture dialog.",
    ),
    unlisted(
        Kept::Device("yoru.smooth"),
        "auto",
        &[("auto", "Auto"), ("off", "Off"), ("on", "On")],
        "On this device, in the player's Smooth motion dialog.",
    ),
    unlisted(
        Kept::Device("yoru.mini.corner"),
        "br",
        &[("tl", "Top left"), ("tr", "Top right"), ("bl", "Bottom left"), ("br", "Bottom right")],
        "Where the mini player sits.",
    ),
    unlisted(Kept::Device("yoru.together.name"), "", &[], "The name used in friends' rooms, away from the host."),
    unlisted(
        Kept::Device("yoru.together.overlay"),
        "on",
        &[("off", "Off"), ("on", "On")],
        "Messages over the picture in a room.",
    ),
    unlisted(Kept::Device("yoru.whatsnew.seen"), "", &[], "The version whose What's new was closed."),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Essentials,
    Sources,
    Account,
    Watching,
    Storage,
    Computer,
}

impl Step {
    pub const ALL: [Self; 6] =
        [Self::Essentials, Self::Sources, Self::Account, Self::Watching, Self::Storage, Self::Computer];

    pub fn id(self) -> &'static str {
        self.words().0
    }

    pub fn title(self) -> &'static str {
        self.words().1
    }

    pub fn about(self) -> &'static str {
        self.words().2
    }

    pub fn heading(self) -> (&'static str, &'static str) {
        match self {
            Self::Essentials => (
                "Get the essentials",
                "Yoru is small because the big parts are fetched here. The first one is needed to play in Yoru; the rest \
                 are extras you can add now or later.",
            ),
            Self::Sources => (
                "Where episodes come from",
                "Yoru searches the torrent sites you add here and plays what it finds. It comes with none, so add at \
                 least one to be able to play anything.",
            ),
            Self::Account => (
                "Your list and your name",
                "Connect the site where you keep your anime list and Yoru brings it in and keeps it up to date as you \
                 watch. Or carry on without one: Yoru keeps a list of its own.",
            ),
            Self::Watching => {
                ("How you like to watch", "Yoru uses these for every show. Sound and skipping can differ per show.")
            }
            Self::Storage => (
                "Where things go",
                "Episodes stay after you watch them, so a rewatch starts at once. Say how much room they may take.",
            ),
            Self::Computer => (
                "Yoru on this computer",
                "Last step. Yoru has to be running for alerts, downloads and your other devices to work, so these \
                 decide how it stays around.",
            ),
        }
    }

    fn words(self) -> (&'static str, &'static str, &'static str) {
        match self {
            Self::Essentials => ("essentials", "Essentials", "What Yoru needs to play"),
            Self::Sources => ("sources", "Sources", "Where episodes come from"),
            Self::Account => ("account", "Account", "Your list and your name"),
            Self::Watching => ("watching", "Watching", "Sound, subtitles, quality"),
            Self::Storage => ("storage", "Storage", "Where things go"),
            Self::Computer => ("computer", "This computer", "Start-up, alerts, updates"),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ending {
    Ready,
    Loading,
    Missing,
}

impl Ending {
    pub fn words(self) -> (&'static str, &'static str) {
        match self {
            Self::Ready => ("You're all set", "Everything here can be changed later in Settings."),
            Self::Loading => (
                "Still downloading",
                "Episodes play once the player engine is in. You can leave this page; the download carries on.",
            ),
            Self::Missing => ("Almost there", "Nothing can play yet. Look at what's marked Fix below."),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StepNote {
    pub step: Step,
    pub done: bool,
    pub sub: String,
    pub value: String,
    pub detail: String,
    pub fix: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Guide {
    pub notes: [StepNote; 6],
    pub ending: Ending,
}

pub struct Pick {
    pub value: &'static str,
    pub title: &'static str,
    pub text: &'static str,
    short: &'static str,
}

const fn choose(value: &'static str, title: &'static str, text: &'static str, short: &'static str) -> Pick {
    Pick { value, title, text, short }
}

pub const SETUP_SOUND: [Pick; 3] = [
    choose("sub", "Japanese, English subtitles", "The original voices", "Japanese"),
    choose("dub", "English dub", "Yoru tells you when there is no dub", "English dub"),
    choose("either", "Either", "Whichever release is best", "Either sound"),
];

pub const SETUP_PICTURE: [Pick; 3] = [
    choose("best", "Best there is", "The best release, 1080p first", "best picture"),
    choose("720p", "Up to 720p", "Smaller files", "up to 720p"),
    choose("480p", "Up to 480p", "For a slow connection", "up to 480p"),
];

pub const SETUP_AFTER: [Pick; 3] = [
    choose("off", "Leave it until space is needed", "", "Stays until space is needed"),
    choose("keep2", "Delete it once two more are watched", "", "Deleted two episodes later"),
    choose("now", "Delete it right after watching", "", "Deleted once watched"),
];

pub struct Part {
    pub name: &'static str,
    pub title: &'static str,
    pub text: &'static str,
    pub ticked: bool,
    short: &'static str,
}

pub const PARTS: [Part; 5] = [
    Part {
        name: "ffmpeg",
        title: "Player engine",
        text: "Prepares every episode for the built-in player.",
        ticked: true,
        short: "Engine",
    },
    Part {
        name: "flyhigh",
        title: "Smooth motion",
        text: "Extra frames between the episode's own, made by your graphics card.",
        ticked: true,
        short: "Smooth motion",
    },
    Part {
        name: "cloudflared",
        title: "Host watch-together rooms",
        text: "Only for opening your own room so friends anywhere can join. Joining a friend's room needs nothing.",
        ticked: true,
        short: "Rooms",
    },
    Part {
        name: "mpv",
        title: "Desktop player",
        text: "mpv, a separate player window. Only if you prefer it to the built-in one.",
        ticked: false,
        short: "Desktop player",
    },
    Part {
        name: "anime4k",
        title: "Anime4K for the desktop player",
        text: "The built-in player already has its own.",
        ticked: false,
        short: "Anime4K for mpv",
    },
];

#[derive(Clone, Debug, PartialEq)]
pub struct PartRow {
    pub name: String,
    pub title: String,
    pub text: String,
    pub side: String,
    pub needed: bool,
    pub installed: bool,
    pub running: Option<f64>,
    pub can_tick: bool,
    pub gets: bool,
    pub by_hand: Option<(&'static str, String)>,
    pub errors: Vec<String>,
}

pub fn setup_parts(setup: &Setup, ticked: &[&str]) -> Vec<PartRow> {
    let here = |name: &str| setup.components.iter().any(|c| c.name == name && c.present);
    let row = |c: &Component| {
        let known = |name: &str| PARTS.iter().find(|part| part.name == name);
        let install = setup.progress.iter().find(|p| p.component == c.name);
        let ended = |i: &&Install| matches!(i.stage, InstallStage::Done | InstallStage::Failed);
        let running = install.filter(|i| !ended(i));
        let failed = install.filter(|i| i.stage == InstallStage::Failed);
        let locked = !c.needs.is_empty() && !here(&c.needs) && !ticked.contains(&c.needs.as_str());
        let can_tick = !c.present && running.is_none() && c.manual.is_empty() && !locked;
        let gets = can_tick && ticked.contains(&c.name.as_str());
        let needs = known(&c.needs).map_or(c.needs.as_str(), |part| part.title).to_lowercase();
        let again = if gets { "Continue tries again." } else { "Tick it to try again." };
        let failed = failed.map(|i| {
            let said = if i.error.is_empty() { "The download failed." } else { &i.error };
            format!("{said} {again}")
        });
        let problem = (!c.problem.is_empty()).then(|| c.problem.clone());
        let how = if c.name == "ffmpeg" { "restart Yoru" } else { "reload" };
        PartRow {
            name: c.name.clone(),
            title: known(&c.name).map_or(c.label.clone(), |part| part.title.into()),
            text: match known(&c.name) {
                _ if locked => format!("Needs the {needs}."),
                Some(part) => part.text.into(),
                None => c.purpose.clone(),
            },
            side: match running {
                _ if c.present => "Installed".into(),
                None => c.size.clone(),
                Some(i) if i.stage == InstallStage::Extracting => "Unpacking…".into(),
                Some(i) if i.total > 0 => format!("{} of {}", size(i.bytes as f64), size(i.total as f64)),
                Some(_) => "Starting".into(),
            },
            needed: c.name == "ffmpeg" && !c.present,
            installed: c.present,
            running: running.map(|i| if i.total > 0 { i.bytes as f64 / i.total as f64 } else { 0. }),
            can_tick,
            gets,
            by_hand: (!c.present && !c.manual.is_empty()).then(|| (how, c.manual.clone())),
            errors: failed.into_iter().chain(problem).collect(),
        }
    };
    in_order(setup).into_iter().map(row).collect()
}

fn in_order(setup: &Setup) -> Vec<&Component> {
    let known = PARTS.iter().filter_map(|part| setup.components.iter().find(|c| c.name == part.name));
    let other = |name: &str| name != "engine" && PARTS.iter().all(|part| part.name != name);
    known.chain(setup.components.iter().filter(|c| other(&c.name))).collect()
}

fn picked<'a>(picks: &'a [Pick], value: &str) -> &'a Pick {
    picks.iter().find(|pick| pick.value == value).unwrap_or(&picks[0])
}

fn many(count: usize, one: &str) -> String {
    format!("{count} {one}{}", if count == 1 { "" } else { "s" })
}

pub fn guide(facts: &Facts) -> Guide {
    let bare = Setup::default();
    let setup = facts.setup.unwrap_or(&bare);
    let passed = |step: Step| facts.kept_here("yoru.setup.passed").split(',').any(|id| id == step.id());
    let parts = in_order(setup);
    let stage = |name: &str| setup.progress.iter().find(|p| p.component == name).map(|p| p.stage);
    let ended = |stage| matches!(stage, InstallStage::Done | InstallStage::Failed);
    let moving = |name: &str| stage(name).is_some_and(|stage| !ended(stage));
    let names = |failed: bool| {
        let wanted = |c: &&&Component| match failed {
            true => !c.present && stage(&c.name) == Some(InstallStage::Failed),
            false => c.present,
        };
        let short =
            |c: &&Component| PARTS.iter().find(|p| p.name == c.name).map_or(c.label.clone(), |p| p.short.into());
        parts.iter().filter(wanted).map(short).collect::<Vec<_>>()
    };
    let (installed, failed) = (names(false), names(true));
    let loading = parts.iter().filter(|c| moving(&c.name)).count();
    let engine = parts.iter().any(|c| c.name == "ffmpeg" && c.present);
    let (sites, broken) = (setup.indexers.max(0) as usize, setup.bad_indexers.len());
    let accounts = facts.accounts.unwrap_or_default();
    let connected: Vec<&str> = accounts.iter().filter(|a| a.connected).map(|a| a.name.as_str()).collect();
    let trackers = connected.join(" and ");
    let sound = picked(&SETUP_SOUND, facts.word("audio.prefer"));
    let picture = picked(&SETUP_PICTURE, facts.word("quality.prefer"));
    let budget = short(facts.number("cache.budget_bytes") as f64 / GB, 2);
    let limited = budget != "0";
    let starts = facts.startup.is_some_and(|startup| startup.on);
    let starts = text(starts, "Starts when you sign in", "Starts when you open it");
    let shown = facts.profile.map_or("", |profile| &profile.shown);

    let note = |step: Step, done: bool, sub: Option<String>, value: String, detail: String| StepNote {
        step,
        done,
        sub: sub.unwrap_or_else(|| step.about().into()),
        value,
        detail,
        fix: None,
    };
    let essentials = StepNote {
        fix: match () {
            _ if !engine && loading == 0 => Some("The player engine isn't installed".into()),
            _ if !failed.is_empty() => Some(format!("{} didn't download", failed.join(", "))),
            _ => None,
        },
        ..note(
            Step::Essentials,
            engine,
            match loading {
                0 => engine.then(|| "Installed".into()),
                n => Some(format!("Downloading · {}", many(n, "item"))),
            },
            match loading {
                0 => format!("{} installed", installed.len()),
                n => format!("{} running", many(n, "download")),
            },
            if installed.is_empty() { "Nothing yet".into() } else { installed.join(", ") },
        )
    };
    let sources = StepNote {
        fix: match (sites, broken) {
            (0, _) => Some("Nothing can play without one".into()),
            (_, 0) => None,
            (_, n) => Some(format!("{} can't be used", many(n, "site"))),
        },
        ..note(
            Step::Sources,
            sites > 0,
            (sites > 0).then(|| many(sites, "site")),
            if sites > 0 { many(sites, "site") } else { "No sites yet".into() },
            text(sites > 0, "Searched for every episode", ""),
        )
    };
    let account = StepNote {
        fix: accounts.iter().any(|a| a.reconnect).then(|| "Needs you to sign in again".into()),
        ..note(
            Step::Account,
            !connected.is_empty(),
            (!connected.is_empty()).then(|| format!("{trackers} connected")),
            if trackers.is_empty() { "Yoru's own list".into() } else { trackers },
            match shown {
                "" => text(!connected.is_empty(), "Connected", "No account connected"),
                name => format!("You appear as {name}"),
            },
        )
    };
    let watching = note(
        Step::Watching,
        passed(Step::Watching),
        passed(Step::Watching).then(|| format!("{} · {}", sound.short, picture.short)),
        sound.title.into(),
        picture.title.into(),
    );
    let storage = note(
        Step::Storage,
        passed(Step::Storage),
        (passed(Step::Storage) && limited).then(|| format!("{budget} GB")),
        if limited { format!("Up to {budget} GB") } else { "No limit set".into() },
        picked(&SETUP_AFTER, facts.word("cache.autodelete")).short.into(),
    );
    let computer = note(
        Step::Computer,
        passed(Step::Computer),
        passed(Step::Computer).then(|| starts.clone()),
        starts,
        stays(facts),
    );
    let outside = match facts.word("playback.player") {
        "mpv" => parts.iter().any(|c| c.name == "mpv" && c.present),
        "vlc" => !setup.vlc.is_empty(),
        _ => false,
    };
    let ending = match () {
        _ if sites == 0 => Ending::Missing,
        _ if engine || outside => Ending::Ready,
        _ if moving("ffmpeg") => Ending::Loading,
        _ => Ending::Missing,
    };
    Guide { notes: [essentials, sources, account, watching, storage, computer], ending }
}

fn stays(facts: &Facts) -> String {
    let tray = facts.startup.is_none_or(|startup| startup.tray);
    let closes = text(tray, "stays in the tray", "keeps running");
    let extras = [
        (facts.word("window.on_close") == "tray", closes),
        (facts.on("notify.enabled"), "alerts".into()),
        (facts.on("update.auto"), "updates itself".into()),
    ];
    let extras: Vec<String> = extras.into_iter().filter(|(on, _)| *on).map(|(_, word)| word).collect();
    if extras.is_empty() { "Exits when closed".into() } else { capital(&extras.join(", ")) }
}

pub fn skips_by_itself(facts: &Facts) -> (bool, &'static str) {
    let (opening, ending) = (skip_mode(facts, "playback.autoskip_op"), skip_mode(facts, "playback.autoskip_ed"));
    let on = opening == "auto" && ending == "auto";
    let hint = match opening.as_str() {
        _ if opening != ending => "Openings and endings are set separately in Settings.",
        "auto" => "With an Undo each time.",
        "off" => "No Skip button shows either. Settings can bring it back.",
        _ => "A Skip button shows instead.",
    };
    (on, hint)
}

pub fn skipping_saves(on: bool) -> [(Kept, &'static str); 2] {
    let mode = if on { "auto" } else { "button" };
    ["playback.autoskip_op", "playback.autoskip_ed"].map(|key| (Kept::Server(key), mode))
}

pub fn sound_saves(sound: &str) -> [(Kept, &str); 2] {
    let alerts = if sound == "either" { "both" } else { sound };
    [(Kept::Server("audio.prefer"), sound), (Kept::Server("notify.releases"), alerts)]
}

const DATA_SAVER: &str = "480";
const STEP_RATES: [(&str, f64); 3] = [("1080", 6_128_000.), ("720", 3_128_000.), (DATA_SAVER, 1_328_000.)];
const SOUND_RATE: f64 = 128_000.;
const LINE_ROOM: f64 = 1.2;

pub fn step_rate(step: &str) -> f64 {
    STEP_RATES.iter().find(|(name, _)| *name == step).map_or(0., |(_, rate)| *rate)
}

pub fn step_bytes(step: &str, seconds: f64) -> f64 {
    step_rate(step) / 8. * seconds
}

pub fn lower_step(step: Option<&str>, height: i64, bitrate: f64, line: Option<f64>) -> Option<&'static str> {
    let below = match step {
        None | Some("original") => 0,
        Some(step) => STEP_RATES.iter().position(|(name, _)| *name == step)? + 1,
    };
    let same = |to: &str, rate: f64| {
        let tall = to.parse().is_ok_and(|to: i64| height <= to);
        height > 0 && bitrate > 0. && tall && bitrate <= (rate - SOUND_RATE) * 1.25
    };
    let mut smaller = STEP_RATES[below..].iter().filter(|(to, rate)| !same(to, *rate)).peekable();
    let first = *smaller.peek()?;
    let Some(line) = line else { return Some(first.0) };
    let least = STEP_RATES.last()?;
    Some(smaller.find(|(_, rate)| line >= rate * LINE_ROOM).unwrap_or(least).0)
}

pub fn higher_step(step: &str, height: i64, bitrate: f64, line: f64) -> Option<&'static str> {
    let fits = |rate: f64| rate > 0. && line >= rate * 1.5;
    if fits(bitrate) {
        return Some("original");
    }
    let now: i64 = step.parse().ok()?;
    let taller = |to: i64, below: i64| to > now && (height == 0 || height > below);
    [("1080", 1080, 720), ("720", 720, 480)]
        .into_iter()
        .find(|(name, to, below)| taller(*to, *below) && fits(step_rate(name)))
        .map(|(name, ..)| name)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sitting {
    Full,
    Saver,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AwayCard {
    Ask,
    WifiOnly,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Streaming {
    pub step: Option<String>,
    pub card: Option<AwayCard>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Net {
    pub alone: bool,
    pub away: bool,
    pub mobile: Option<bool>,
}

pub fn streaming(facts: &Facts, net: Net, sitting: Option<Sitting>, lowered: Option<&str>) -> Streaming {
    let read = |id: &str| Row::find(id).map(|row| row.value(facts)).unwrap_or_default();
    let (quality, on_mobile) = (read("streaming-quality"), read("on-mobile-data"));
    if net.alone {
        let card = match (net.mobile, sitting, on_mobile.as_str()) {
            (Some(true), None, "wifi") => Some(AwayCard::WifiOnly),
            (Some(true), None, "ask" | "saver") => Some(AwayCard::Ask),
            _ => None,
        };
        return Streaming { step: None, card };
    }
    let step = match quality.as_str() {
        "original" => None,
        "auto" => lowered.filter(|_| net.away).map(String::from),
        _ => Some(quality),
    };
    match (net.mobile.unwrap_or(net.away), sitting, on_mobile.as_str()) {
        (true, Some(Sitting::Saver), _) | (true, None, "saver") => {
            Streaming { step: Some(DATA_SAVER.into()), card: None }
        }
        (true, None, "ask") => Streaming { step, card: Some(AwayCard::Ask) },
        (true, None, "wifi") => Streaming { step, card: Some(AwayCard::WifiOnly) },
        _ => Streaming { step, card: None },
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Crossed {
    Nothing,
    Back,
    Stops,
    Goes { smaller: bool },
}

pub fn crossed(now: &Streaming, net: Net, stopped: bool, told: bool) -> Crossed {
    match now.card {
        None if stopped || told => Crossed::Back,
        Some(AwayCard::WifiOnly) if !stopped => Crossed::Stops,
        Some(AwayCard::Ask) if !told => {
            Crossed::Goes { smaller: !net.alone && now.step.as_deref() != Some(DATA_SAVER) }
        }
        _ => Crossed::Nothing,
    }
}

pub fn kept_answer(sitting: Sitting) -> &'static str {
    match sitting {
        Sitting::Full => "full",
        Sitting::Saver => "saver",
    }
}

pub struct AwayWords {
    pub title: &'static str,
    pub remembers: bool,
    pub text: String,
    pub buttons: Vec<(&'static str, Option<Sitting>)>,
}

pub fn away_words(card: AwayCard, net: Net, original: f64, seconds: f64) -> AwayWords {
    let known = net.mobile == Some(true);
    let title = if known { "You're on mobile data" } else { "You're away from home" };
    let unsure = if known { "" } else { "This device doesn't say whether it's on mobile data." };
    let saver = step_bytes(DATA_SAVER, seconds);
    let saves = !net.alone && (original <= 0. || saver < original * 0.8);
    let file = if original > 0. { format!("The file is about {}.", size(original)) } else { String::new() };
    let (parts, full, small, cancel) = match card {
        AwayCard::Ask => {
            let small =
                if saves { format!("Data saver plays it at 480p, about {}.", size(saver)) } else { String::new() };
            ([file, small], "Play", "Play with data saver", "Cancel")
        }
        AwayCard::WifiOnly => {
            let only = "You set episodes to play on Wi-Fi only.".to_string();
            ([only, file], "Play once anyway", "Play once with data saver", "Not now")
        }
    };
    let parts = parts.iter().map(String::as_str).chain([unsure]).filter(|part| !part.is_empty());
    let text = parts.collect::<Vec<_>>().join(" ");
    let mut buttons = vec![(full, Some(Sitting::Full))];
    if saves {
        buttons.insert(usize::from(card == AwayCard::Ask), (small, Some(Sitting::Saver)));
    }
    buttons.push((cancel, None));
    AwayWords { title, remembers: card == AwayCard::Ask, text, buttons }
}

pub fn restart_lines(fresh: Option<&Update>) -> Vec<String> {
    const UNKNOWN: &str = "Yoru couldn't check what is running, so anything playing stops";
    fresh.map_or_else(|| vec![UNKNOWN.into()], |update| update.busy.clone())
}

pub fn restart_words(update: &Update) -> (&'static str, String) {
    let version = if update.staged.is_empty() { newest(update) } else { &update.staged };
    ("Restart Yoru to update?", format!("Yoru {version} is ready and is back in a few seconds. Until then:"))
}

pub fn restarting_words(seconds: u64) -> (&'static str, &'static str) {
    if seconds < 90 {
        return ("Updating Yoru", "Back in a few seconds.");
    }
    ("Yoru hasn't come back", "Start Yoru again. It falls back to the previous version if the new one fails.")
}

pub const PAGE_PROBLEM: (&str, &str) = ("This page hit a problem", "Reloading usually fixes it.");
pub const NOT_FOUND: (&str, &str) = ("That page does not exist.", "The link may be old, or the show was removed.");
pub const SIGNED_OUT: (&str, &str) = ("Signed out", "The PC signed this device out. Pair it again to carry on.");
pub const SIGNED_OUT_PAGE: &str = "The PC signed this device out. Tap the red phone at the top to pair it again.";

pub fn unreachable_words(online: bool) -> &'static str {
    if online {
        return "Can't reach Yoru. Is it running on your PC? This page carries on by itself once it answers.";
    }
    "This computer is offline. Yoru carries on once it has a connection."
}

pub fn saved_copy_words(cause: &str, ago: &str) -> String {
    let rest = match cause {
        "certificate" => "Check the Wi-Fi sign-in and the clock on the computer running Yoru.",
        "dns" => "Check the internet connection of the computer running Yoru.",
        _ => "It updates by itself once AniList is back.",
    };
    format!("AniList isn't answering, so this is Yoru's saved copy from {ago}. {rest}")
}

pub fn whats_new(update: &Update, seen: &str) -> Option<(String, String)> {
    let told = update.whats_new.iter().any(|notes| !notes.notes.trim().is_empty());
    let first = seen == "new" || seen == update.current;
    let due = told && !first && !update.updated_from.is_empty() && !update.current.is_empty();
    due.then(|| (format!("Yoru {}", update.current), format!("Updated from {}", update.updated_from)))
}

pub fn health_again(failures: u32, hidden: bool) -> Duration {
    Duration::from_secs(match failures {
        _ if hidden => 60,
        0..20 => 3,
        _ => 15,
    })
}

pub fn toast_time(has_button: bool) -> Duration {
    Duration::from_secs(if has_button { 10 } else { 6 })
}

pub fn recheck_word(checking: bool, still_down: bool) -> &'static str {
    match (checking, still_down) {
        (true, _) => "Checking…",
        (_, true) => "Still down · Try again",
        _ => "Try now",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::server::settings::Range;
    use crate::server::system::{Latest, Notes};

    fn prefs(values: &[(&str, &str)]) -> Prefs {
        let kept = values.iter().map(|(key, value)| (key.to_string(), value.to_string())).collect();
        Prefs { effective: kept, ..Prefs::default() }
    }

    fn titles(sections: &[Section]) -> Vec<&str> {
        sections.iter().flat_map(|section| &section.items).map(|item| item.title.as_str()).collect()
    }

    #[test]
    fn a_failed_update_check_is_told_without_the_address() {
        let offline = "Get \"https://api.github.com/repos\": dial tcp: lookup api.github.com: no such host";
        assert_eq!(not_checked(offline, ""), "Couldn't check for updates. GitHub didn't answer.");
        let busy = not_checked("github: HTTP 503", " again");
        assert_eq!(busy, "Couldn't check for updates again: github: HTTP 503.");
    }

    #[test]
    fn the_running_version_is_always_told() {
        let line = |checked_at: &str, check_error: &str| {
            let (current, checked_at) = ("2027.01.01".into(), checked_at.into());
            let update = Update { current, checked_at, check_error: check_error.into(), ..Update::default() };
            update_line(&Facts { update: Some(&update), ..Facts::default() })
        };
        assert_eq!(line("", ""), "Yoru 2027.01.01 · Not checked yet");
        assert_eq!(line("2027-01-02T08:00:00Z", ""), "Yoru 2027.01.01 · Up to date");
        assert!(line("2027-01-02T08:00:00Z", "HTTP 503").starts_with("Yoru 2027.01.01 · Couldn't check"));
    }

    #[test]
    fn every_row_and_setting_has_one_place() {
        let mut ids: Vec<&str> = GROUPS.iter().flat_map(|group| group.rows).map(|row| row.id).collect();
        let count = ids.len();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), count);
        for key in HOST_ONLY {
            assert!(Row::find(key).is_some(), "{key}");
        }
        for setting in &UNLISTED {
            assert!(!GROUPS.iter().flat_map(|group| group.rows).any(|row| row.kept == setting.kept));
        }
    }

    #[test]
    fn a_default_is_one_of_the_choices() {
        let rows = GROUPS.iter().flat_map(|group| group.rows).filter(|row| row.kind == Kind::Choice);
        for row in rows {
            let choices = row.choices(&Facts::default());
            assert!(choices.iter().any(|choice| choice.value == row.default), "{}", row.id);
        }
    }

    #[test]
    fn searching_looks_in_one_row_at_a_time() {
        let prefs = prefs(&[("notify.enabled", "true")]);
        let facts = Facts { prefs: Some(&prefs), ..Facts::default() };
        assert_eq!(titles(&search("  OLED  ", &facts)), ["Pure black background"]);
        assert_eq!(search("sound", &facts)[0].group.tab, Tab::Playback);
        assert!(search("oled aniskip", &facts).is_empty());
        assert!(search("   ", &facts).is_empty());
    }

    #[test]
    fn some_rows_need_another() {
        let on = prefs(&[("cache.autodelete", "now"), ("cache.prefetch_next", "false")]);
        let facts = Facts { prefs: Some(&on), ..Facts::default() };
        let open = |id: &str| Row::find(id).unwrap().open_for(&facts);
        assert_eq!(open("cache.autodelete_downloads"), Open::Yes);
        assert_eq!(open("cache.prefetch_sequel"), Open::Off(NEEDS_AHEAD));
        assert!(matches!(open("discord.everywhere"), Open::No(_)));
        assert_eq!(open("playback.still_watching"), Open::Off(NEEDS_NEXT));
        for id in ["playback.anime4k_mode", "playback.smooth_rate", "playback.smooth_held"] {
            assert!(matches!(open(id), Open::Off(why) if why.starts_with("Needs S")), "{id}");
        }
    }

    #[test]
    fn a_setup_is_copied_only_where_yoru_itself_runs() {
        let open = |host| {
            let access = Access { host, ..Access::default() };
            Row::find("copy-setup").unwrap().open_for(&Facts { access: Some(&access), ..Facts::default() })
        };
        assert_eq!((open(true), open(false)), (Open::Yes, Open::Off(USES_THE_PC)));
        assert!(titles(&search("copy setup", &Facts::default())).contains(&"Copy setup between devices"));
    }

    #[test]
    fn a_choice_made_on_this_device_opens_its_rows_too() {
        let saved = prefs(&[("playback.smooth", "true")]);
        let device: BTreeMap<String, String> = [("yoru.anime4k".to_string(), "balanced".to_string())].into();
        let facts = Facts { prefs: Some(&saved), device: Some(&device), ..Facts::default() };
        for id in ["playback.anime4k_mode", "playback.smooth_rate", "playback.smooth_held"] {
            assert_eq!(Row::find(id).unwrap().open_for(&facts), Open::Yes, "{id}");
        }
    }

    #[test]
    fn converting_to_hdr_is_off_with_its_reason_until_it_can_work() {
        let (setup, off, on) = (Setup::default(), prefs(&[]), prefs(&[("playback.gpu_hdr", "true")]));
        let row = Row::find("playback.gpu_hdr").unwrap();
        let ready = GpuVideo { upscale: "nvidia".into(), rtx: true, hdr: true, ..GpuVideo::default() };
        let cases = [
            (GpuVideo { rtx: false, ..ready.clone() }, "Needs an NVIDIA RTX"),
            (GpuVideo { hdr: false, ..ready.clone() }, "HDR is off in Windows"),
            (GpuVideo { hdr_off: true, ..ready.clone() }, "RTX Video HDR is off"),
        ];
        for (card, why) in &cases {
            let facts = |prefs| Facts { prefs: Some(prefs), setup: Some(&setup), card: Some(card), ..Facts::default() };
            assert!(matches!(row.open_for(&facts(&off)), Open::Off(said) if said.starts_with(why)), "{why}");
            assert!(row.notes(&facts(&off)).is_empty(), "{why}");
            assert_eq!(row.open_for(&facts(&on)), Open::Yes, "{why}");
            assert!(row.notes(&facts(&on)).iter().all(|note| note.text.starts_with(why)), "{why}");
            assert_eq!((row.notes(&facts(&on)).len(), row.about(&facts(&on)).as_str()), (1, ""), "{why}");
        }
        let facts = Facts { prefs: Some(&off), setup: Some(&setup), card: Some(&ready), ..Facts::default() };
        assert_eq!(row.open_for(&facts), Open::Yes);
        assert!(!waits_for_the_card(&ready));
        assert_eq!(cases.each_ref().map(|(card, _)| waits_for_the_card(card)), [false, true, true]);
    }

    #[test]
    fn a_row_that_could_not_be_read_stays_to_say_so() {
        let access = Access { host: true, ..Access::default() };
        let waiting = Facts { access: Some(&access), ..Facts::default() };
        let failed = Facts { peers_failed: true, adapters_failed: true, ..waiting };
        let open = |id: &str, facts: &Facts| Row::find(id).unwrap().open_for(facts);
        assert_eq!(open("incoming-peers", &waiting), Open::No(NOT_READ_YET));
        assert_eq!(open("incoming-peers", &failed), Open::Yes);
        assert_eq!(open("downloads.adapter", &waiting), Open::No(NOT_READ_YET));
        assert_eq!(open("downloads.adapter", &failed), Open::Off(NOT_READ_YET));
    }

    #[test]
    fn an_amount_is_read_in_its_unit() {
        let mut prefs = prefs(&[("cache.budget_bytes", "5368709120")]);
        prefs.ranges.insert("cache.budget_bytes".into(), Range { min: 1 << 30, max: 100 << 30, off: false });
        let facts = Facts { prefs: Some(&prefs), ..Facts::default() };
        let amount = Row::find("cache.budget_bytes").unwrap().amount(&facts).unwrap();
        assert_eq!((amount.limits().as_str(), amount.start.as_str()), ("1 to 100 GB", "5"));
        assert_eq!(amount.value(" 7,5 ").as_deref(), Some("8053063680"));
        for odd in ["", "0", "101", "x", "NaN", "inf", "1,2,3"] {
            assert_eq!(amount.value(odd), None, "{odd}");
        }
    }

    #[test]
    fn one_row_can_save_two_settings() {
        let empty = prefs(&[("display.theme", "moon")]);
        let facts = Facts { prefs: Some(&empty), ..Facts::default() };
        let saves = |id: &str, value: &str| Row::find(id).unwrap().saves(value, &facts);
        let ahead =
            [(Kept::Server("cache.prefetch_count"), "2".into()), (Kept::Server("cache.prefetch_next"), "true".into())];
        assert_eq!(saves("cache.prefetch_next", "2"), ahead);
        assert_eq!(saves("cache.prefetch_next", "0"), [(Kept::Server("cache.prefetch_next"), "false".into())]);
        assert_eq!(saves("display.theme", "custom")[0], (Kept::Server("display.accent"), "#2c6fdc".into()));
    }

    #[test]
    fn lists_are_kept_as_json() {
        assert_eq!(list_saved(" SubsPlease, , Erai-raws "), r#"["SubsPlease","Erai-raws"]"#);
        assert_eq!(list_text(r#"["a","b"]"#), "a, b");
        assert_eq!(turn_language(r#"["en","es"]"#, "en"), r#"["es"]"#);
        assert_eq!(turn_home_row(r#"["season"]"#, "airing", false), r#"["airing","season"]"#);
    }

    #[test]
    fn one_answer_in_setup_saves_two_settings() {
        for pick in &SETUP_SOUND {
            for (kept, value) in sound_saves(pick.value).into_iter().chain(skipping_saves(pick.value == "sub")) {
                let Kept::Server(key) = kept else { panic!("{value}") };
                assert!(Row::find(key).unwrap().offers(&Facts::default(), value), "{key} {value}");
            }
        }
        assert_eq!(sound_saves("either")[1], (Kept::Server("notify.releases"), "both"));
    }

    #[test]
    fn setup_ends_by_what_can_play() {
        let mut setup = Setup { indexers: 1, ..Setup::default() };
        let ending = |setup: &Setup| guide(&Facts { setup: Some(setup), ..Facts::default() }).ending;
        assert_eq!(ending(&setup), Ending::Missing);
        setup.components = vec![Component { name: "ffmpeg".into(), ..Component::default() }];
        setup.progress =
            vec![Install { component: "ffmpeg".into(), stage: InstallStage::Downloading, ..Install::default() }];
        assert_eq!(ending(&setup), Ending::Loading);
        setup.components[0].present = true;
        assert_eq!(ending(&setup), Ending::Ready);
    }

    #[test]
    fn a_part_waits_for_the_one_it_needs() {
        let part =
            |name: &str, needs: &str| Component { name: name.into(), needs: needs.into(), ..Component::default() };
        let setup = Setup { components: vec![part("anime4k", "mpv"), part("mpv", "")], ..Setup::default() };
        let gets = |ticked: &[&str]| -> Vec<bool> { setup_parts(&setup, ticked).iter().map(|row| row.gets).collect() };
        assert_eq!(gets(&["anime4k"]), [false, false]);
        assert_eq!(gets(&["anime4k", "mpv"]), [true, true]);
        assert_eq!(setup_parts(&setup, &[])[1].text, "Needs the desktop player.");
    }

    #[test]
    fn yorus_own_player_leads_the_programs() {
        let part = |name: &str| Component { name: name.into(), size: "85 MB".into(), ..Component::default() };
        let components = ["engine", "ffmpeg", "player", "motion"].map(part).to_vec();
        let setup = Setup { components, ..Setup::default() };
        let lines = part_lines(&Facts { setup: Some(&setup), ..Facts::default() });
        assert_eq!(
            lines.iter().map(|line| line.id.as_str()).collect::<Vec<_>>(),
            ["player", "motion", "engine", "ffmpeg"]
        );
        assert_eq!((lines[0].about.as_str(), lines[1].about.as_str()), ("85 MB · needed to play", "85 MB · optional"));
    }

    #[test]
    fn a_program_says_its_version_and_the_one_that_is_out() {
        let part = |version: &str, latest: &str| Component {
            present: true,
            version: version.into(),
            latest: latest.into(),
            ..Component::default()
        };
        let components = vec![part("built in", ""), part("9.1", "9.1"), part("9.1", "9.2"), part("", "9.2")];
        let setup = Setup { components, ..Setup::default() };
        let lines = part_lines(&Facts { setup: Some(&setup), ..Facts::default() });
        let about: Vec<_> = lines.iter().map(|line| line.about.as_str()).collect();
        assert_eq!(about, ["Built in", "9.1", "9.1 · 9.2 is out", ""]);
    }

    #[test]
    fn an_odd_stamp_is_no_time() {
        assert_eq!(unix("2026-10-29T12:00:00.1234567+02:00"), Some(1_793_268_000));
        assert!(unix("0001-01-01T00:00:00Z").is_some_and(|at| at < 0));
        for odd in ["", "T", "2026-13-45T99:99:99Z", "9223372036854775807-01-01T00:00:00Z"] {
            assert_eq!(unix(odd), None, "{odd}");
        }
    }

    #[test]
    fn new_settings_stop_asking_once_they_are_seen() {
        let since = Since { current: "2027.01.01".into(), updated_from: "2026.10.30".into() };
        let unseen = |since: &Since, seen: &str| {
            let prefs = prefs(&[("settings.new_seen", seen)]);
            has_unseen(since, &Facts { prefs: Some(&prefs), ..Facts::default() })
        };
        assert!(unseen(&since, "") && unseen(&since, "2026.10.30") && unseen(&since, "2026.10.25"));
        assert!(!unseen(&since, "2027.01.01"));
        assert!(!unseen(&Since { updated_from: String::new(), ..since }, ""));
    }

    #[test]
    fn news_show_once_for_each_version() {
        let notes = Notes { notes: "- New".into(), ..Notes::default() };
        let newest = Latest { version: "3".into(), url: "link".into(), ..Latest::default() };
        let on_pc = Update { current: "2".into(), latest: Some(newest), available: true, ..Update::default() };
        assert_eq!(newer_phone_app(&on_pc, "3"), None);
        assert!(newer_phone_app(&on_pc, "2").is_some_and(|(version, link)| version == "3" && link.contains("/v3/")));
        let own = Update { by_link: true, ..on_pc };
        assert_eq!(newer_phone_app(&own, "2"), Some(("3".into(), "link".into())));
        assert_eq!(update_buttons(&own)[1], (UpdateStep::Fetch, "Get 3".into(), true));
        assert_eq!(newer_phone_app(&Update { available: false, ..own }, "2"), None);
        assert_eq!(newer_phone_app(&Update { current: "dev".into(), ..Update::default() }, "2"), None);
        let mut update = Update { current: "2".into(), updated_from: "1".into(), ..Update::default() };
        assert_eq!(whats_new(&update, ""), None);
        update.whats_new = vec![notes];
        assert_eq!(whats_new(&update, "1"), Some(("Yoru 2".into(), "Updated from 1".into())));
        assert!(whats_new(&update, "2").is_none() && whats_new(&update, "new").is_none());
    }

    #[test]
    fn away_from_home_the_device_decides() {
        let device = BTreeMap::from([("yoru.mobileData".to_string(), "saver".to_string())]);
        let facts = Facts { device: Some(&device), ..Facts::default() };
        let (away, home) = (Net { away: true, ..Net::default() }, Net::default());
        assert_eq!(streaming(&facts, away, None, None).step.as_deref(), Some("480"));
        assert_eq!(streaming(&facts, home, None, Some("720")), Streaming::default());
        assert_eq!(streaming(&Facts::default(), away, None, None).card, Some(AwayCard::Ask));
        let wifi = Net { mobile: Some(false), ..away };
        assert_eq!(streaming(&Facts::default(), wifi, None, Some("720")).card, None);
        assert_eq!(streaming(&Facts::default(), wifi, None, Some("720")).step.as_deref(), Some("720"));
        assert_eq!(lower_step(None, 1080, 2_000_000., None), Some("720"));
        assert_eq!(lower_step(Some("480"), 0, 0., None), None);
        assert_eq!(higher_step("480", 1080, 8_000_000., 5_000_000.), Some("720"));
    }

    #[test]
    fn a_phone_on_its_own_asks_only_on_mobile_data() {
        let net = |mobile| Net { alone: true, away: false, mobile };
        let card = |mobile, sitting| streaming(&Facts::default(), net(mobile), sitting, None).card;
        assert_eq!((card(None, None), card(Some(false), None)), (None, None));
        assert_eq!(card(Some(true), None), Some(AwayCard::Ask));
        assert_eq!(card(Some(true), Some(Sitting::Full)), None);
        let said = away_words(AwayCard::Ask, net(Some(true)), 1.5e9, 1440.);
        assert_eq!((said.title, said.buttons.len()), ("You're on mobile data", 2));
        assert!(said.text.starts_with("The file is about") && !said.text.contains("saver"), "{}", said.text);
        let away = away_words(AwayCard::Ask, Net { away: true, ..Net::default() }, 1.5e9, 1440.);
        assert_eq!((away.title, away.buttons.len()), ("You're away from home", 3));
        let wifi = away_words(AwayCard::WifiOnly, net(Some(true)), 1.5e9, 1440.);
        assert!(said.remembers && !wifi.remembers);
        let kept = [Sitting::Full, Sitting::Saver].map(kept_answer);
        assert_eq!(kept, ["full", "saver"]);
        assert_eq!(mobile_choices(false).iter().filter(|choice| kept.contains(&choice.value.as_str())).count(), 2);
    }

    #[test]
    fn leaving_the_wifi_in_the_middle_follows_the_setting() {
        let net = Net { alone: false, away: true, mobile: Some(true) };
        let on = |card, step: Option<&str>| Streaming { step: step.map(String::from), card };
        let wifi = on(Some(AwayCard::WifiOnly), None);
        assert_eq!(crossed(&wifi, net, false, false), Crossed::Stops);
        assert_eq!(crossed(&wifi, net, true, false), Crossed::Nothing);
        let ask = on(Some(AwayCard::Ask), None);
        assert_eq!(crossed(&ask, net, false, false), Crossed::Goes { smaller: true });
        assert_eq!(crossed(&ask, Net { alone: true, ..net }, false, false), Crossed::Goes { smaller: false });
        let small = on(Some(AwayCard::Ask), Some("480"));
        assert_eq!(crossed(&small, net, false, false), Crossed::Goes { smaller: false });
        assert_eq!(crossed(&ask, net, false, true), Crossed::Nothing);
        assert_eq!(crossed(&on(None, None), net, true, false), Crossed::Back);
        assert_eq!(crossed(&on(None, Some("480")), net, false, false), Crossed::Nothing);
    }

    #[test]
    fn a_slow_line_goes_straight_to_what_it_can_carry() {
        let from = |step, line| lower_step(step, 1080, 9_000_000., Some(line));
        assert_eq!(from(None, 8_000_000.), Some("1080"));
        assert_eq!(from(None, 5_000_000.), Some("720"));
        assert_eq!(from(None, 3_000_000.), Some("480"));
        assert_eq!(from(None, 0.), Some("480"));
        assert_eq!(from(Some("720"), 9_000_000.), Some("480"));
        assert_eq!(from(Some("480"), 0.), None);
    }
}
