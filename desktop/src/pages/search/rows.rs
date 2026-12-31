use gpui::{App, Entity, SharedString};

use super::deeds::{self, Deed};
use super::shelf::Shelf;
use crate::actions::{Action, Show, Thing, clock, offer};
use crate::pages::settings::{self, Entry, Ground};
use crate::rules::finding::{is_whole, says};
use crate::rules::keys::as_written_here;
use crate::rules::library::status_label;
use crate::rules::options::Kind;
use crate::rules::search::{Answers, BoxNote, Hit, Show as Told, TOO_SHORT, box_rows, long_enough, see_all_words};
use crate::server::browse::Card;
use crate::server::library::{Next, Shelved};
use crate::server::shows::ListStatus;
use crate::state::links::{Episodes, Meaning};
use crate::state::places::{Place, Tab};

const IN_ORDERS: usize = 4;
const MOST_DEEDS: usize = 2;
const MOST_MINE: usize = 8;
const ON_SCREEN: usize = 4;
const LETTERS_FOR_ORDERS: usize = 3;
const NOTHING: &str = "Nothing found. Try fewer or other words.";
const THESE: [Action; 7] = [
    Action::Play,
    Action::Download,
    Action::Watched,
    Action::UpNext,
    Action::Alert,
    Action::Favourite,
    Action::CopyLink,
];

#[derive(Clone, PartialEq)]
pub enum What {
    Play(Show, i64),
    Look(Show, String),
    Fetch(Show, Vec<i64>),
    Seen(Show, i64),
    Anime(Box<Show>),
    Use(Show, i64),
    Setting { id: &'static str, tab: Tab, on: Option<bool> },
    Choose { id: &'static str, value: String, on: bool },
    Do(Deed),
    Act(Action, Box<Show>),
    Recent(String),
    Link(Meaning),
    Folder(String),
    All,
}

#[derive(Clone, PartialEq)]
pub struct Row {
    pub key: String,
    pub words: SharedString,
    pub note: SharedString,
    pub icon: &'static str,
    pub keys: SharedString,
    pub what: What,
    pub old: bool,
}

#[derive(Clone, Default, PartialEq)]
pub struct Group {
    pub title: SharedString,
    pub rows: Vec<Row>,
    pub note: SharedString,
    pub again: bool,
    pub busy: bool,
    pub clears: bool,
}

pub struct Around<'a> {
    pub shelf: &'a Shelf,
    pub settings: &'a Entity<Ground>,
    pub here: Option<&'a Show>,
    pub next: Option<(Show, i64, bool)>,
    pub recent: &'a [String],
    pub cards: Option<&'a [Card]>,
    pub cards_old: bool,
    pub named: &'a [Card],
    pub see_all: &'a str,
    pub failed: bool,
    pub saved: Option<&'a [Shelved]>,
    pub saved_failed: bool,
    pub queue: &'a [Next],
}

impl Row {
    fn new(key: impl Into<String>, icon: &'static str, words: impl Into<SharedString>, what: What) -> Self {
        let (note, keys) = Default::default();
        Self { key: key.into(), words: words.into(), note, icon, keys, what, old: false }
    }

    fn note(self, note: impl Into<SharedString>) -> Self {
        Self { note: note.into(), ..self }
    }

    fn keys(self, keys: impl Into<SharedString>) -> Self {
        Self { keys: as_written_here(&keys.into()).into(), ..self }
    }

    pub fn tall(&self) -> bool {
        matches!(self.what, What::Anime(..))
    }

    pub fn marks_itself(&self) -> bool {
        if self.old {
            return false;
        }
        match &self.what {
            What::Play(..) | What::Look(..) | What::Anime(..) | What::Use(..) | What::Link(_) | What::Folder(_) => true,
            What::Do(deed) => deed.goes,
            _ => false,
        }
    }
}

impl Group {
    fn of(title: impl Into<SharedString>, rows: Vec<Row>) -> Self {
        Self { title: title.into(), rows, ..Self::default() }
    }

    fn says(note: impl Into<SharedString>) -> Self {
        Self { note: note.into(), ..Self::default() }
    }

    fn there(&self) -> bool {
        !self.rows.is_empty() || !self.note.is_empty()
    }
}

fn show_of(hit: &Hit) -> Show {
    match hit.show {
        Told::Found(card) => Show { status: hit.status, ..Show::from(card) },
        Told::Mine(item) => Show::from(item),
    }
}

fn anime(hit: &Hit) -> Row {
    let show = show_of(hit);
    let cover = hit.cover().map(String::from).or(show.cover.clone());
    let facts = hit.facts();
    let mut words: Vec<&str> = facts.iter().map(|fact| fact.text.as_str()).collect();
    words.push(status_label(hit.status));
    words.retain(|word| !word.is_empty());
    let note = words.join(" · ");
    let (key, title) = (format!("show-{}", hit.id()), hit.title().to_string());
    Row::new(key, "film", title, What::Anime(Box::new(Show { cover, ..show }))).note(note)
}

fn fits(show: &Show, episodes: Episodes) -> bool {
    !show.film() && show.episodes.is_none_or(|total| episodes.last <= total)
}

fn out(show: &Show) -> i64 {
    show.aired(&clock()).or(show.episodes).unwrap_or(i64::MAX)
}

fn as_typed(Episodes { first, last }: Episodes) -> String {
    if first == last { first.to_string() } else { format!("{first}-{last}") }
}

fn named(show: &Show, episode: i64) -> Vec<Row> {
    let only = Episodes { first: episode, last: episode };
    if !fits(show, only) {
        return Vec::new();
    }
    let look = What::Look(show.clone(), as_typed(only));
    let mut rows = Vec::new();
    if episode <= out(show) {
        let play = What::Play(show.clone(), episode);
        rows.push(Row::new("play", "play", format!("Play episode {episode}"), play).note(show.title.clone()));
    }
    rows.push(Row::new("look", "arrow-right", format!("Go to episode {episode}"), look).note(show.title.clone()));
    rows
}

fn on_this_show(show: &Show, episodes: Episodes) -> Vec<Row> {
    let Episodes { first, last } = episodes;
    if !fits(show, episodes) {
        return Vec::new();
    }
    let there = last.min(out(show));
    let mut rows = if first == last {
        named(show, first).into_iter().map(|row| row.note("")).collect()
    } else {
        let look = What::Look(show.clone(), as_typed(episodes));
        vec![Row::new("look", "arrow-right", format!("Go to episodes {first} to {last}"), look)]
    };
    if first <= there {
        let words = if first == there {
            format!("Download episode {first}")
        } else {
            format!("Download episodes {first} to {there}")
        };
        rows.push(Row::new("fetch", "download", words, What::Fetch(show.clone(), (first..=there).collect())));
        let words = format!("Mark watched up to episode {there}");
        rows.push(Row::new("seen", "check", words, What::Seen(show.clone(), there)));
    }
    rows
}

fn setting(entry: Entry) -> Row {
    let value = match entry.kind {
        Kind::Choice | Kind::Number => format!(" · {}", entry.value_words()),
        _ => String::new(),
    };
    let usual = SharedString::from(format!("{}{value}", entry.tab.title()));
    let note = entry.fault.clone().unwrap_or(usual);
    let what = What::Setting { id: entry.id, tab: entry.tab, on: entry.turns().then(|| entry.on()) };
    Row::new(format!("set-{}", entry.id), "settings", entry.title, what).note(note)
}

fn choices(entry: &Entry, typed: &str) -> Vec<Row> {
    if entry.kind != Kind::Choice || entry.off.is_some() || says(typed, &entry.title) {
        return Vec::new();
    }
    let chosen = |value: &str, label: &str| Row {
        note: entry.fault.clone().unwrap_or_else(|| entry.tab.title().into()),
        ..Row::new(
            format!("set-{}-{value}", entry.id),
            "settings",
            format!("{}: {label}", entry.title),
            What::Choose { id: entry.id, value: value.into(), on: entry.value == value },
        )
    };
    let picked = entry.choices.iter().filter(|choice| says(typed, &format!("{} {}", choice.label, entry.title)));
    let whole = picked.filter(|choice| typed.split_whitespace().any(|word| says(word, &choice.label)));
    whole.map(|choice| chosen(&choice.value, &choice.label)).collect()
}

#[derive(Default)]
struct Orders {
    rows: Vec<Row>,
    named: bool,
}

fn orders(typed: &str, ground: &Around, cx: &App) -> Orders {
    if typed.chars().count() < LETTERS_FOR_ORDERS {
        return Orders::default();
    }
    let deeds = deeds::find(typed, cx);
    let deed = |deed: Deed| Row::new(deed.id, deed.icon, deed.words, What::Do(deed)).keys(deed.keys);
    let mut rows: Vec<Row> = deeds.into_iter().take(MOST_DEEDS).map(deed).collect();
    let mut found = settings::find(ground.settings, typed, cx);
    let all = settings::list(ground.settings, cx);
    let mut picked: Vec<Row> = all.iter().flat_map(|entry| choices(entry, typed)).collect();
    picked.truncate(IN_ORDERS - 1);
    found.sort_by_key(|entry| !says(typed, &entry.title));
    let titled = found.iter().take_while(|entry| says(typed, &entry.title)).count();
    let rest = found.split_off(titled);
    rows.extend(found.into_iter().map(setting));
    rows.extend(picked);
    let named = !rows.is_empty();
    rows.extend(rest.into_iter().map(setting));
    rows.truncate(IN_ORDERS);
    Orders { rows, named }
}

fn is_folder(text: &str) -> bool {
    let mut letters = text.chars();
    let drive = letters.next().is_some_and(|letter| letter.is_ascii_alphabetic())
        && letters.next() == Some(':')
        && matches!(letters.next(), Some('\\' | '/'));
    drive || text.starts_with("\\\\") || cfg!(not(windows)) && text.starts_with('/') && text.len() > 1
}

fn whole_card<'a>(cards: &'a [Card], name: &str) -> Option<&'a Card> {
    cards.iter().find(|card| {
        let english = card.english.as_deref().unwrap_or_default();
        is_whole(name, &[&card.title, &card.romaji, english])
    })
}

fn meant_card<'a>(cards: &'a [Card], named: &'a [Card], name: &str) -> Option<&'a Card> {
    whole_card(cards, name).or_else(|| whole_card(named, name)).or(named.first())
}

pub fn name_to_ask(typed: &str, cards: &[Card], own: impl Fn(&str) -> bool) -> Option<String> {
    let (name, _) = Episodes::after_name(typed)?;
    let known = || whole_card(cards, &name).or_else(|| whole_card(cards, typed)).is_some() || own(&name);
    (long_enough(&name) && (cards.is_empty() || !known())).then_some(name)
}

pub fn nothing_typed(ground: &Around, cx: &App) -> Vec<Group> {
    let mut groups = Vec::new();
    if let Some((show, episode, film)) = &ground.next {
        let words = if *film { show.title.clone() } else { format!("{} Ep {episode}", show.title) };
        let row = Row::new("next", "play", format!("Play next: {words}"), What::Play(show.clone(), *episode));
        groups.push(Group::of("", vec![row]));
    }
    let recent =
        ground.recent.iter().map(|text| Row::new(text.as_str(), "clock", text.clone(), What::Recent(text.clone())));
    let recent: Vec<Row> = recent.map(|row| Row { key: format!("recent-{}", row.key), ..row }).collect();
    groups.push(Group { clears: true, ..Group::of("Recent", recent) });
    if let Some(show) = ground.here {
        groups.push(Group::of(show.title.clone(), on_screen(show, cx)));
    }
    groups.retain(Group::there);
    groups
}

fn on_screen(show: &Show, cx: &App) -> Vec<Row> {
    let thing = Thing::from(show.clone());
    let offers = THESE.iter().filter_map(|&action| Some((action, offer(action, &thing, cx)?)));
    let row = |(action, offer): (Action, crate::actions::Offer)| {
        let line = crate::actions::line_of(action);
        let on = if offer.ticked == Some(true) { "On".to_string() } else { offer.note };
        Row::new(format!("act-{}", line.id), line.icon, offer.words, What::Act(action, Box::new(show.clone()))).note(on)
    };
    offers.filter(|(_, offer)| offer.works()).take(ON_SCREEN).map(row).collect()
}

pub fn meant(text: &str, meaning: &Meaning) -> Option<Vec<Group>> {
    let link = |words: &str| {
        let sign = match meaning {
            Meaning::Room(_) => "tower-control",
            Meaning::Magnet(_) => "package",
            _ => "link",
        };
        let note = if let Meaning::Magnet(magnet) = meaning { magnet.name.clone() } else { String::new() };
        vec![Group::of("", vec![Row::new("link", sign, words.to_string(), What::Link(meaning.clone())).note(note)])]
    };
    match meaning {
        Meaning::Place(_) | Meaning::Show(..) | Meaning::Room(_) | Meaning::Magnet(_) => Some(link(meaning.offer())),
        Meaning::BadMagnet | Meaning::Torrent | Meaning::Unknown => Some(vec![Group::says(meaning.problem())]),
        Meaning::Nothing | Meaning::Search(_) if is_folder(text) => {
            let row = Row::new("folder", "folder", "Add this folder to your library", What::Folder(text.into()));
            Some(vec![Group::of("", vec![row.note(text.to_string())])])
        }
        Meaning::Nothing | Meaning::Search(_) => None,
    }
}

pub fn found(typed: &str, ground: &Around, cx: &App) -> Vec<Group> {
    if !long_enough(typed) {
        return one_letter(typed, ground);
    }
    let mut mine = ground.shelf.find(typed, MOST_MINE);
    let titled = !mine.is_empty();
    let number = Episodes::after_name(typed);
    let here = ground.here.zip(Episodes::read(typed));
    let mut first = here.map(|(show, episodes)| on_this_show(show, episodes)).unwrap_or_default();
    let title = ground.here.filter(|_| !first.is_empty()).map(|show| show.title.clone());
    let (mut far, mut named_first) = (Vec::new(), true);
    if first.is_empty()
        && let Some((name, episode)) = &number
    {
        let own = ground.shelf.find(name, MOST_MINE);
        if let Some(show) = own.first() {
            first = named(&Show::from(show), *episode);
            named_first = !titled;
        } else if let Some(card) = meant_card(ground.cards.unwrap_or_default(), ground.named, name) {
            let rows = named(&Show::from(card), *episode);
            let only_by_name = ground.cards.is_some_and(|cards| !cards.is_empty() && std::ptr::eq(cards, ground.named));
            if only_by_name {
                first = rows;
            } else {
                far = rows;
            }
        }
        if !titled {
            mine = own;
        }
    }
    let rest = shows(typed, ground, mine, far, orders(typed, ground, cx));
    let more = !nothing(&rest);
    let mut groups = vec![Group::of(title.unwrap_or_default(), first)];
    groups.extend(rest);
    if !named_first {
        groups.swap(0, 1);
    }
    if more {
        groups.push(Group::of("", vec![Row::new("all", "search", see_all_words(ground.see_all), What::All)]));
    }
    groups.retain(Group::there);
    groups
}

fn nothing(groups: &[Group]) -> bool {
    groups.iter().any(|group| group.note == NOTHING)
}

pub fn only_a_setting(groups: &[Group]) -> Option<What> {
    let mut rows = groups.iter().flat_map(|group| &group.rows);
    let first = rows.next().map(|row| &row.what).filter(|what| matches!(what, What::Setting { .. }))?;
    let shows = groups.iter().any(|group| group.busy || group.again) || rows.any(|row| row.tall());
    (!shows).then(|| first.clone())
}

fn one_letter(typed: &str, ground: &Around) -> Vec<Group> {
    let mut rows = Vec::new();
    if let Some((show, episodes)) = ground.here.zip(Episodes::read(typed)) {
        rows.push(Group::of(show.title.clone(), on_this_show(show, episodes)));
    }
    let mine = ground.shelf.find(typed, MOST_MINE);
    let hits = mine.iter().map(|item| Hit { show: Told::Mine(item), status: item.status });
    rows.push(Group::of("In your library", hits.map(|hit| anime(&hit)).collect()));
    rows.retain(Group::there);
    if rows.is_empty() { vec![Group::says(TOO_SHORT)] } else { rows }
}

fn shows(typed: &str, ground: &Around, mut mine: Vec<Shelved>, mut far: Vec<Row>, orders: Orders) -> Vec<Group> {
    let known: Vec<i64> = mine.iter().map(|item| item.id).collect();
    let saved = ground.saved.unwrap_or_default().iter().filter(|item| !known.contains(&item.id)).cloned();
    if ground.failed {
        mine.extend(saved);
    }
    let answers = Answers {
        all: ground.cards,
        all_failed: ground.failed,
        all_old: ground.cards_old,
        mine: (!ground.failed || ground.saved.is_some() || ground.saved_failed).then_some(mine.as_slice()),
        mine_failed: ground.saved_failed,
        mine_old: false,
    };
    let rows = box_rows(&answers);
    far.extend(rows.all.iter().map(|hit| Row { old: ground.cards_old, ..anime(hit) }));
    let note = rows.note.filter(|note| *note != BoxNote::Nothing || orders.rows.is_empty());
    let words = match note {
        Some(BoxNote::Nothing) => NOTHING.into(),
        Some(note) => note.text(typed).into(),
        None => SharedString::default(),
    };
    let mut groups = vec![
        Group::of("In your library", rows.library.iter().map(anime).collect()),
        Group::of("Settings and actions", orders.rows),
        Group {
            note: words,
            again: note.is_some_and(BoxNote::can_try_again),
            busy: note == Some(BoxNote::Searching),
            ..Group::of(if rows.all_heading { "All anime" } else { "" }, far)
        },
    ];
    if !orders.named {
        groups.swap(1, 2);
    }
    groups
}

fn use_it(show: &Show, episode: i64) -> Row {
    let words = if show.film() { "Use it for this film".into() } else { format!("Use it for episode {episode}") };
    Row::new(format!("use-{}-{episode}", show.id), "package", words, What::Use(show.clone(), episode))
        .note(show.title.clone())
}

fn takes(show: &Show, only: Episodes) -> bool {
    if show.film() { only.first == 1 } else { fits(show, only) }
}

fn use_next(show: &Show) -> Row {
    use_it(show, show.play(&clock()).map_or(1, |(episode, _)| episode))
}

fn for_next(row: Row) -> Row {
    match &row.what {
        What::Anime(show) => Row { old: row.old, ..use_next(show) },
        _ => row,
    }
}

pub fn for_magnet(typed: &str, ground: &Around) -> Vec<Group> {
    if typed.is_empty() {
        let here = ground.here.map(use_next);
        let queue = ground.queue.iter().take(IN_ORDERS).map(|next| use_it(&Show::from(next), next.episode));
        let mut rows: Vec<Row> = here.into_iter().collect();
        for row in queue {
            if rows.iter().all(|known| known.key != row.key) {
                rows.push(row);
            }
        }
        return vec![Group { note: "Type the show and the episode, like Frieren 12.".into(), ..Group::of("", rows) }];
    }
    let mut first = Vec::new();
    let mut mine = ground.shelf.find(typed, MOST_MINE);
    if let Some((name, episode)) = Episodes::after_name(typed) {
        let only = Episodes { first: episode, last: episode };
        let own = ground.shelf.find(&name, IN_ORDERS);
        let own = own.iter().map(Show::from);
        let far = whole_card(ground.cards.unwrap_or_default(), &name).map(Show::from);
        first = own.chain(far).filter(|show| takes(show, only)).map(|show| use_it(&show, episode)).collect();
        first.dedup_by(|one, other| one.key == other.key);
    }
    mine.retain(|item| item.status != Some(ListStatus::Other));
    let known: Vec<String> = first.iter().map(|row: &Row| row.key.clone()).collect();
    let mut groups = vec![Group::of("", first)];
    for group in shows(typed, ground, mine, Vec::new(), Orders::default()) {
        let rows = group.rows.into_iter().map(for_next).filter(|row| !known.contains(&row.key)).collect();
        groups.push(Group { rows, ..group });
    }
    groups.retain(Group::there);
    groups
}

pub fn show_here(place: &Place) -> Option<i64> {
    match place {
        Place::Show(id) => Some(*id),
        Place::Watch(watch) => Some(watch.show),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn show(episodes: Option<i64>, next: i64) -> Show {
        let airing = Some(if next > 0 { "RELEASING" } else { "FINISHED" }.to_string());
        let at = if next > 0 { clock().now_millis / 1000 + 9000 } else { 0 };
        let format = Some("TV".to_string());
        Show {
            id: 7,
            title: "A".into(),
            format,
            episodes,
            next_episode: next,
            next_airing_at: at,
            airing,
            ..Show::default()
        }
    }

    fn words(rows: Vec<Row>) -> Vec<String> {
        rows.into_iter().map(|row| row.words.to_string()).collect()
    }

    #[test]
    fn a_number_after_a_name_plays_or_shows_the_episode() {
        assert_eq!(words(named(&show(Some(28), 0), 12)), ["Play episode 12", "Go to episode 12"]);
        assert_eq!(words(named(&show(Some(28), 11), 12)), ["Go to episode 12"]);
        assert!(named(&show(Some(28), 0), 29).is_empty());
        let film = Show { format: Some("MOVIE".into()), episodes: Some(1), ..show(None, 0) };
        assert!(named(&film, 1).is_empty());
    }

    #[test]
    fn a_number_after_an_unknown_show_finds_the_show_by_its_name() {
        let card = |id, title: &str| Card { id, title: title.into(), ..Card::default() };
        let named = [card(1, "Bocchi the Rock!"), card(2, "Bocchi")];
        assert_eq!(meant_card(&[], &named, "bocchi").map(|card| card.id), Some(2));
        assert_eq!(meant_card(&[], &named, "bocchi the").map(|card| card.id), Some(1));
        assert_eq!(meant_card(&[card(3, "Bocchi the")], &named, "bocchi the").map(|card| card.id), Some(3));
        let ask = |typed: &str, cards: &[Card]| name_to_ask(typed, cards, |_| false);
        assert_eq!(ask("bocchi 4", &[]).as_deref(), Some("bocchi"));
        assert_eq!(ask("bocchi 4", &[card(4, "Other")]).as_deref(), Some("bocchi"));
        assert_eq!(ask("bocchi 4", &named), None);
        assert_eq!(ask("mob psycho 100", &[card(5, "Mob Psycho 100")]), None);
        assert_eq!(ask("mob psycho", &[]), None);
        assert_eq!(name_to_ask("bocchi 4", &[card(4, "Other")], |_| true), None);
    }

    #[test]
    fn a_magnet_stays_with_the_show_or_film_picked() {
        let only = |episode| Episodes { first: episode, last: episode };
        let film = Show { format: Some("MOVIE".into()), episodes: Some(1), ..show(None, 0) };
        assert!(takes(&film, only(1)) && !takes(&film, only(2)));
        assert!(takes(&show(Some(28), 0), only(28)) && !takes(&show(Some(28), 0), only(29)));
        let row = |show: Show| Row { old: true, ..Row::new("show-7", "film", "A", What::Anime(Box::new(show))) };
        let picked = for_next(row(film));
        assert!(matches!(&picked.what, What::Use(_, 1)) && picked.words == "Use it for this film");
        assert!(picked.old && !picked.marks_itself());
        assert!(matches!(for_next(row(show(Some(28), 0))).what, What::Use(..)));
    }

    #[test]
    fn a_range_stops_at_what_is_out() {
        let range = Episodes { first: 9, last: 14 };
        let rows = on_this_show(&show(Some(28), 12), range);
        let Some(What::Fetch(_, numbers)) = rows.get(1).map(|row| row.what.clone()) else { panic!("no download row") };
        assert_eq!(numbers, [9, 10, 11]);
        assert_eq!(
            words(rows),
            ["Go to episodes 9 to 14", "Download episodes 9 to 11", "Mark watched up to episode 11"]
        );
        assert_eq!(words(on_this_show(&show(Some(28), 5), range)), ["Go to episodes 9 to 14"]);
    }

    #[test]
    fn all_results_are_not_offered_when_there_are_none() {
        assert!(nothing(&[Group::default(), Group::says(NOTHING)]));
        assert!(!nothing(&[]) && !nothing(&[Group::says("Searching all anime…")]));
    }

    #[test]
    fn enter_opens_a_setting_when_no_show_is_found() {
        let what = What::Setting { id: "playback.gpu_hdr", tab: Tab::Playback, on: Some(false) };
        let setting =
            || Group::of("Settings and actions", vec![Row::new("set", "settings", "Convert to HDR", what.clone())]);
        let all = || Group::of("", vec![Row::new("all", "search", "See all results", What::All)]);
        let film =
            || Group::of("All anime", vec![Row::new("a", "play", "A film", What::Anime(Box::new(show(None, 0))))]);
        let searching = || Group { busy: true, ..Group::says("Searching all anime…") };
        assert!(only_a_setting(&[setting(), all()]) == Some(what.clone()));
        assert!(only_a_setting(&[setting(), film(), all()]).is_none());
        assert!(only_a_setting(&[setting(), searching(), all()]).is_none());
        assert!(only_a_setting(&[film(), setting(), all()]).is_none());
        assert!(only_a_setting(&[all()]).is_none());
    }

    #[test]
    fn folders_are_known_by_how_they_begin() {
        assert!(is_folder("D:\\Anime") && is_folder("d:/x") && is_folder("\\\\nas\\anime"));
        assert!(!is_folder("Re:Zero") && !is_folder("a") && !is_folder(""));
    }

    #[test]
    fn links_say_what_they_do_and_what_is_wrong() {
        let read = |text: &str| meant(text, &Meaning::read(text, &[])).unwrap_or_default();
        assert_eq!(read("https://anilist.co/anime/21")[0].rows[0].words, "Open this AniList link");
        assert_eq!(read("https://example.com/x")[0].note, "Yoru can't open this link.");
        assert!(meant("frieren", &Meaning::read("frieren", &[])).is_none());
    }
}
