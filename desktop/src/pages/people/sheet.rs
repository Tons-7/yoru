use crate::rules::library::{grouped, person_name};
use crate::server::people::{CharacterPage, Face, Person, Played, Shown};
use crate::state::places::Place;

pub const CAP: usize = 30;
const WORK_CAP: usize = 12;
const VOICE_CAP: usize = 8;
const NO_PICTURE: [&str; 3] = ["questionmark", "na_series", "na.gif"];

#[derive(Clone, Debug, PartialEq)]
pub enum Go {
    To(Place),
    Mal(i64),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shape {
    Roles,
    Shows,
    Faces,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Card {
    pub go: Option<Go>,
    pub name: String,
    pub image: Option<String>,
    pub badge: &'static str,
    pub under: String,
    pub more: String,
    pub show: Option<Go>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Section {
    pub id: &'static str,
    pub title: &'static str,
    pub shape: Shape,
    pub cap: usize,
    pub cards: Vec<Card>,
}

impl Section {
    pub fn limit(&self, across: usize) -> usize {
        self.cap.next_multiple_of(across.max(1))
    }

    pub fn shown(&self, open: bool, across: usize) -> usize {
        if open { self.cards.len() } else { self.cards.len().min(self.limit(across)) }
    }

    pub fn button(&self, open: bool, across: usize) -> Option<&'static str> {
        (self.cards.len() > self.limit(across)).then_some(if open { "Show fewer" } else { "Show all" })
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Sheet {
    pub name: String,
    pub native: String,
    pub image: Option<String>,
    pub facts: String,
    pub about: String,
    pub safe: Option<String>,
    pub sections: Vec<Section>,
}

fn spoilers(about: &str) -> (String, Option<String>) {
    let (mut full, mut safe, mut rest) = (String::new(), String::new(), about);
    while let Some(from) = rest.find("[Spoiler]") {
        let (before, inside) = (&rest[..from], &rest[from + "[Spoiler]".len()..]);
        let to = inside.find("[/Spoiler]").unwrap_or(inside.len());
        full.push_str(before);
        full.push_str(&inside[..to]);
        safe.push_str(before);
        rest = inside[to..].strip_prefix("[/Spoiler]").unwrap_or_default();
    }
    let hides = full.len() > safe.len();
    full.push_str(rest);
    safe.push_str(rest);
    (tight(&full), hides.then(|| tight(&safe)))
}

pub fn real_image(url: &str) -> Option<String> {
    let small = url.to_lowercase();
    (!url.is_empty() && !NO_PICTURE.iter().any(|none| small.contains(none))).then(|| url.to_string())
}

pub fn initials(name: &str) -> String {
    let words = name.split(|letter: char| letter.is_whitespace() || letter == ',').filter(|word| !word.is_empty());
    words.take(2).filter_map(|word| word.chars().next()).flat_map(char::to_uppercase).collect()
}

fn tight(about: &str) -> String {
    about
        .lines()
        .map(|line| line.trim_end().trim_end_matches(','))
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

fn role_word(position: &str) -> String {
    let small = position.to_lowercase();
    let song = |kind: &str| small.split_once("song performance").is_some_and(|(_, rest)| rest.contains(kind));
    let known = if song("(op)") {
        "Opening song"
    } else if song("(ed)") {
        "Ending song"
    } else if small.contains("insert song performance") || small.contains("inserted song performance") {
        "Insert song"
    } else if small.contains("theme song performance") {
        "Theme song"
    } else if small.contains("song lyrics") {
        "Song lyrics"
    } else if small.contains("song composition") {
        "Song composition"
    } else if small.contains("song arrangement") {
        "Song arrangement"
    } else {
        position.trim()
    };
    known.into()
}

fn role_words(positions: &[String]) -> String {
    let mut words: Vec<String> = Vec::new();
    for word in positions.iter().map(|position| role_word(position)) {
        if !words.contains(&word) {
            words.push(word);
        }
    }
    words.join(", ")
}

fn dotted(parts: impl IntoIterator<Item = String>) -> String {
    parts.into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>().join(" · ")
}

fn year(show: &Shown) -> String {
    if show.year > 0 { show.year.to_string() } else { String::new() }
}

fn counted(count: usize, one: &str, many: &str) -> String {
    match count {
        0 => String::new(),
        1 => format!("1 {one}"),
        _ => format!("{} {many}", grouped(count as i64)),
    }
}

fn liked(count: i64) -> String {
    let words = counted(usize::try_from(count).unwrap_or_default(), "favourite", "favourites");
    if words.is_empty() { words } else { format!("{words} on MyAnimeList") }
}

fn born(birthday: &str) -> String {
    let day = birthday.parse::<jiff::civil::Date>().ok();
    day.map(|day| format!("Born {}", day.strftime("%b %-d, %Y"))).unwrap_or_default()
}

fn way(show: &Shown) -> Go {
    if show.id != 0 { Go::To(Place::Show(show.id)) } else { Go::Mal(show.mal_id) }
}

fn listed(show: &Shown) -> &'static str {
    show.status.map_or("", Place::status_name)
}

fn role(played: &Played) -> Card {
    let Face { id, name, image, .. } = &played.character;
    let first = played.shows.first();
    let others = played.shows.len().saturating_sub(1);
    Card {
        go: (*id > 0).then_some(Go::To(Place::Character(*id))),
        name: person_name(name),
        image: real_image(image),
        badge: first.map_or("", listed),
        under: first.map(|show| show.title.clone()).unwrap_or_default(),
        more: if others == 0 { String::new() } else { format!("+{}", counted(others, "more show", "more shows")) },
        show: first.map(way),
    }
}

fn of_show(show: &Shown, under: String) -> Card {
    Card {
        go: Some(way(show)),
        name: show.title.clone(),
        image: real_image(&show.image),
        badge: listed(show),
        under,
        ..Card::default()
    }
}

fn kept(sections: Vec<Section>) -> Vec<Section> {
    sections.into_iter().filter(|section| !section.cards.is_empty()).collect()
}

pub fn person(told: &Person) -> Sheet {
    let mine = |played: &&Played| played.shows.iter().any(|show| show.status.is_some());
    let main = |played: &&Played| played.role == "Main";
    let roles = |id, title, wanted: &dyn Fn(&&Played) -> bool| Section {
        id,
        title,
        shape: Shape::Roles,
        cap: CAP,
        cards: told.characters.iter().filter(wanted).map(role).collect(),
    };
    let work =
        told.work.iter().map(|work| of_show(&work.show, dotted([year(&work.show), role_words(&work.positions)])));
    let (about, safe) = spoilers(&told.about);
    Sheet {
        name: person_name(&told.name),
        native: told.native.clone(),
        image: real_image(&told.image),
        facts: dotted([born(&told.birthday), counted(told.characters.len(), "role", "roles"), liked(told.favorites)]),
        about,
        safe,
        sections: kept(vec![
            roles("mine", "In your shows", &mine),
            roles("main", "Main roles", &|played| !mine(played) && main(played)),
            roles("supporting", "Supporting roles", &|played| !mine(played) && !main(played)),
            Section { id: "work", title: "Staff work", shape: Shape::Shows, cap: WORK_CAP, cards: work.collect() },
        ]),
    }
}

pub fn character(told: &CharacterPage) -> Sheet {
    let voices = told.voices.iter().map(|voice| Card {
        go: (voice.id > 0).then_some(Go::To(Place::Person(voice.id))),
        name: person_name(&voice.name),
        image: real_image(&voice.image),
        under: voice.language.clone(),
        ..Card::default()
    });
    let shows = told.appearances.iter().map(|one| {
        let supporting = if one.role == "Supporting" { one.role.clone() } else { String::new() };
        of_show(&one.show, dotted([year(&one.show), supporting]))
    });
    let (about, safe) = spoilers(&told.about);
    Sheet {
        name: person_name(&told.name),
        native: told.native.clone(),
        image: real_image(&told.image),
        facts: liked(told.favorites),
        about,
        safe,
        sections: kept(vec![
            Section { id: "voices", title: "Voiced by", shape: Shape::Faces, cap: VOICE_CAP, cards: voices.collect() },
            Section { id: "shows", title: "Appears in", shape: Shape::Shows, cap: CAP, cards: shows.collect() },
        ]),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::server::people::{Appearance, Work};
    use crate::server::shows::{ListStatus, Voice};

    fn show(id: i64, title: &str, status: Option<ListStatus>) -> Shown {
        Shown { mal_id: 100 + id, id, title: title.into(), year: 2020, status, ..Shown::default() }
    }

    fn played(id: i64, role: &str, shows: Vec<Shown>) -> Played {
        Played { character: Face { id, name: "Last, First".into(), ..Face::default() }, role: role.into(), shows }
    }

    #[test]
    fn roles_in_your_shows_come_first() {
        let told = Person {
            name: "Hanazawa, Kana".into(),
            birthday: "1989-02-25".into(),
            favorites: 1234,
            about: "One\n\n \nTwo".into(),
            characters: vec![
                played(1, "Main", vec![show(1, "A", None)]),
                played(2, "Supporting", vec![show(2, "B", None), show(3, "C", Some(ListStatus::Current))]),
                played(3, "Supporting", vec![show(0, "D", None)]),
            ],
            work: vec![Work { show: show(5, "E", None), positions: vec!["Script".into()] }],
            ..Person::default()
        };
        let sheet = person(&told);
        assert_eq!(sheet.name, "Kana Hanazawa");
        assert_eq!(sheet.facts, "Born Feb 25, 1989 · 3 roles · 1,234 favourites on MyAnimeList");
        assert_eq!(sheet.about, "One\nTwo");
        let titles: Vec<_> = sheet.sections.iter().map(|section| section.title).collect();
        assert_eq!(titles, ["In your shows", "Main roles", "Supporting roles", "Staff work"]);
        let mine = &sheet.sections[0].cards[0];
        assert_eq!((mine.name.as_str(), mine.under.as_str(), mine.more.as_str()), ("First Last", "B", "+1 more show"));
        assert_eq!(sheet.sections[2].cards[0].show, Some(Go::Mal(100)));
        assert_eq!(sheet.sections[3].cards[0].under, "2020 · Script");
    }

    #[test]
    fn spoilers_are_left_out_until_asked_for() {
        assert_eq!(spoilers("One\n\nTwo"), ("One\nTwo".into(), None));
        assert_eq!(spoilers("Age: 15,\n[Spoiler]19[/Spoiler]").1.as_deref(), Some("Age: 15"));
        let (full, safe) = spoilers("One\n[Spoiler]Dies\n[/Spoiler]\nTwo [Spoiler]again");
        assert_eq!((full.as_str(), safe.as_deref()), ("One\nDies\nTwo again", Some("One\nTwo")));
    }

    #[test]
    fn songs_get_plain_words_once() {
        let positions =
            ["Theme Song Performance (OP1)", "Theme Song Performance (OP)", "Song Performance (ed) ", " Key "];
        let positions = positions.map(String::from);
        assert_eq!(role_words(&positions), "Theme song, Opening song, Ending song, Key");
        assert_eq!(role_word("Inserted Song Performance"), "Insert song");
    }

    #[test]
    fn a_character_names_voices_and_shows() {
        let told = CharacterPage {
            name: "Frieren".into(),
            favorites: 1,
            voices: vec![Voice {
                id: 0,
                name: "Tanezaki, Atsumi".into(),
                language: "Japanese".into(),
                ..Voice::default()
            }],
            appearances: vec![Appearance { role: "Supporting".into(), show: show(1, "A", None) }],
            ..CharacterPage::default()
        };
        let sheet = character(&told);
        assert_eq!(sheet.facts, "1 favourite on MyAnimeList");
        assert_eq!(sheet.sections[0].cards[0].go, None);
        assert_eq!(sheet.sections[1].cards[0].under, "2020 · Supporting");
        assert!(character(&CharacterPage::default()).sections.is_empty());
    }

    #[test]
    fn a_stand_in_picture_becomes_letters() {
        assert_eq!(real_image("https://x/images/questionmark_23.gif"), None);
        assert_eq!(real_image(""), None);
        assert!(real_image("https://x/1.jpg").is_some());
        assert_eq!(initials("Kana Hanazawa Long"), "KH");
        assert_eq!(initials("édith,"), "É");
        assert_eq!(initials(""), "");
    }

    #[test]
    fn a_long_section_is_cut() {
        let cards = vec![Card::default(); 31];
        let section = Section { id: "a", title: "A", shape: Shape::Shows, cap: CAP, cards };
        assert_eq!((section.shown(false, 6), section.shown(true, 6)), (30, 31));
        assert_eq!(section.button(false, 6), Some("Show all"));
        assert_eq!(section.button(true, 6), Some("Show fewer"));
        assert_eq!(Section { cap: 31, ..section }.button(false, 1), None);
    }

    #[test]
    fn a_cut_section_ends_with_a_whole_line() {
        let cards = vec![Card::default(); 14];
        let section = Section { id: "a", title: "A", shape: Shape::Faces, cap: VOICE_CAP, cards };
        assert_eq!([1, 3, 4, 6].map(|across| section.shown(false, across)), [8, 9, 8, 12]);
        assert_eq!((section.shown(false, 7), section.button(false, 7)), (14, None));
    }
}
