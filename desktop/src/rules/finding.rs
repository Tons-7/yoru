use std::cmp::Reverse;

use crate::server::library::Shelved;
use crate::server::shows::ListStatus;

const LONG_FOR_INSIDE: usize = 3;
const LONG_FOR_INITIALS: usize = 3;
const LONG_FOR_SLIP: usize = 4;
const LONG_FOR_FIRST_SLIP: usize = 5;
const MARKS: [char; 6] = ['\'', '’', '‘', '`', '´', '"'];

const PLAIN: [(&str, &str); 24] = [
    ("àáâãäåāăą", "a"),
    ("çćĉċč", "c"),
    ("ďđð", "d"),
    ("èéêëēĕėęě", "e"),
    ("ĝğġģ", "g"),
    ("ĥħ", "h"),
    ("ìíîïĩīĭįı", "i"),
    ("ĵ", "j"),
    ("ķ", "k"),
    ("ĺļľŀł", "l"),
    ("ñńņňŋ", "n"),
    ("òóôõöøōŏő", "o"),
    ("ŕŗř", "r"),
    ("śŝşšș", "s"),
    ("ţťŧț", "t"),
    ("ùúûüũūŭůűų", "u"),
    ("ŵ", "w"),
    ("ýÿŷ", "y"),
    ("źżž", "z"),
    ("æ", "ae"),
    ("œ", "oe"),
    ("ß", "ss"),
    ("ё", "е"),
    ("й", "и"),
];

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Name {
    tight: String,
    words: Vec<String>,
    initials: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Fit {
    Whole,
    Begins,
    Words,
    Inside,
    Initials,
    Near,
    Slip,
}

#[derive(Clone, Debug, PartialEq)]
struct Known {
    names: Vec<Name>,
    main: usize,
    interest: u8,
    last: Reverse<i64>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Finder {
    known: Vec<Known>,
}

fn plain(letter: char, out: &mut String) {
    match letter {
        '\u{300}'..='\u{36f}' | '\u{3099}' | '\u{309a}' => {}
        '\u{ff01}'..='\u{ff5e}' => {
            let narrow = char::from_u32(u32::from(letter) - 0xfee0).unwrap_or(' ');
            plain(narrow.to_ascii_lowercase(), out);
        }
        '\u{30a1}'..='\u{30f6}' => out.extend(char::from_u32(u32::from(letter) - 0x60)),
        '×' => out.push('x'),
        letter if MARKS.contains(&letter) => {}
        letter if letter.is_ascii_alphanumeric() => out.push(letter),
        letter if !letter.is_alphanumeric() => out.push(' '),
        letter => match PLAIN.iter().find(|(from, _)| from.contains(letter)) {
            Some((_, to)) => out.push_str(to),
            None => out.push(letter),
        },
    }
}

pub fn simple(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for letter in text.chars().flat_map(char::to_lowercase) {
        plain(letter, &mut out);
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn eastern(text: &str) -> bool {
    text.chars()
        .any(|letter| matches!(letter, '\u{3040}'..='\u{30ff}' | '\u{3400}'..='\u{9fff}' | '\u{ac00}'..='\u{d7af}'))
}

impl Name {
    fn of(text: &str) -> Option<Self> {
        let words: Vec<String> = simple(text).split(' ').filter(|word| !word.is_empty()).map(String::from).collect();
        let initials = words.iter().filter_map(|word| word.chars().next()).collect();
        (!words.is_empty()).then(|| Self { tight: words.concat(), words, initials })
    }

    fn fit(&self, typed: &Self) -> Option<Fit> {
        let long = typed.tight.chars().count();
        if self.tight == typed.tight {
            return Some(Fit::Whole);
        }
        if self.tight.starts_with(&typed.tight) {
            return Some(Fit::Begins);
        }
        let begins = |word: &String| self.words.iter().any(|own| own.starts_with(word.as_str()));
        if typed.words.iter().all(begins) {
            return Some(Fit::Words);
        }
        let inside = |word: &String| begins(word) || holds(&self.tight, word);
        if typed.words.iter().all(inside) || holds(&self.tight, &typed.tight) {
            return Some(Fit::Inside);
        }
        if typed.words.len() == 1 && long >= LONG_FOR_INITIALS && self.initials.starts_with(&typed.tight) {
            return Some(Fit::Initials);
        }
        if nearly(&typed.tight, &self.tight) && self.tight.chars().count() <= long + 1 {
            return Some(Fit::Near);
        }
        let slips = |word: &String| begins(word) || self.words.iter().any(|own| nearly(word, own));
        (typed.words.iter().all(slips) || nearly(&typed.tight, &self.tight)).then_some(Fit::Slip)
    }
}

fn holds(text: &str, part: &str) -> bool {
    (part.chars().count() >= LONG_FOR_INSIDE || eastern(part)) && text.contains(part)
}

fn nearly(typed: &str, word: &str) -> bool {
    let (typed, word): (Vec<char>, Vec<char>) = (typed.chars().collect(), word.chars().collect());
    let same = typed.iter().zip(&word).take_while(|(one, other)| one == other).count();
    let least = if same == 0 { LONG_FOR_FIRST_SLIP } else { LONG_FOR_SLIP };
    if typed.len() < least || word.len() + 1 < typed.len() {
        return false;
    }
    let (typed, word) = (&typed[same..], &word[same..]);
    let swapped = typed.len() > 1 && word.len() > 1 && typed[0] == word[1] && typed[1] == word[0];
    typed.is_empty()
        || word.starts_with(&typed[1..])
        || word.get(1..).is_some_and(|rest| rest.starts_with(&typed[1..]) || rest.starts_with(typed))
        || swapped && word[2..].starts_with(&typed[2..])
}

fn interest(status: Option<ListStatus>) -> u8 {
    match status {
        Some(ListStatus::Current | ListStatus::Repeating) => 0,
        Some(ListStatus::Paused | ListStatus::Planning) => 1,
        Some(ListStatus::Dropped) => 3,
        _ => 2,
    }
}

impl Known {
    fn of(show: &Shelved) -> Self {
        let main = [Some(&show.title), Some(&show.romaji), show.english.as_ref(), show.native.as_ref()];
        let mut names: Vec<Name> = Vec::new();
        let add = |text: &str, names: &mut Vec<Name>| {
            names.extend(Name::of(text).filter(|name| !names.contains(name)));
        };
        main.into_iter().flatten().for_each(|text| add(text, &mut names));
        let count = names.len();
        show.synonyms.iter().for_each(|text| add(text, &mut names));
        let last = show.resume.as_ref().map_or(0, |resume| resume.last_played);
        Self { names, main: count, interest: interest(show.status), last: Reverse(last) }
    }

    fn fit(&self, typed: &Name) -> Option<(Fit, usize)> {
        let fits = self.names.iter().filter_map(|name| Some((name.fit(typed)?, name.tight.len())));
        fits.min()
    }

    fn starts_with(&self, letter: &str) -> bool {
        self.names[..self.main].iter().any(|name| name.tight.starts_with(letter))
    }
}

impl Finder {
    pub fn of(shows: &[Shelved]) -> Self {
        Self { known: shows.iter().map(Known::of).collect() }
    }

    pub fn find(&self, typed: &str, most: usize) -> Vec<(usize, Fit)> {
        let Some(typed) = Name::of(typed) else {
            return Vec::new();
        };
        if typed.tight.chars().count() == 1 && !eastern(&typed.tight) {
            return self.starting(&typed.tight, most);
        }
        let fits = |(at, known): (usize, &Known)| {
            let (fit, length) = known.fit(&typed)?;
            Some(((fit, known.interest, known.last, length, at), at))
        };
        let mut found: Vec<_> = self.known.iter().enumerate().filter_map(fits).collect();
        found.sort_unstable();
        let sure = found.first().is_some_and(|((fit, ..), _)| *fit < Fit::Near);
        let kept = found.into_iter().filter(|((fit, ..), _)| !sure || *fit < Fit::Near);
        kept.take(most).map(|((fit, ..), at)| (at, fit)).collect()
    }

    fn starting(&self, letter: &str, most: usize) -> Vec<(usize, Fit)> {
        let starts = self.known.iter().enumerate().filter(|(_, known)| known.starts_with(letter));
        let mut found: Vec<_> = starts.map(|(at, known)| (known.interest, known.last, at)).collect();
        found.sort_unstable();
        found.into_iter().take(most).map(|(.., at)| (at, Fit::Begins)).collect()
    }
}

pub fn is_whole(typed: &str, names: &[&str]) -> bool {
    let Some(typed) = Name::of(typed) else {
        return false;
    };
    names.iter().filter_map(|name| Name::of(name)).any(|name| name.tight == typed.tight)
}

pub fn says(typed: &str, words: &str) -> bool {
    let (Some(typed), Some(own)) = (Name::of(typed), Name::of(words)) else {
        return false;
    };
    typed.words.iter().all(|word| own.words.iter().any(|known| known.starts_with(word.as_str())))
}

pub fn begins(typed: &str, words: &str) -> bool {
    let typed = simple(typed);
    !typed.is_empty() && simple(words).starts_with(&typed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::server::shows::Resume;

    fn show(id: i64, title: &str, romaji: &str, native: &str, status: ListStatus) -> Shelved {
        Shelved {
            id,
            title: title.into(),
            romaji: romaji.into(),
            native: Some(native.into()),
            status: Some(status),
            ..Shelved::default()
        }
    }

    fn shelf() -> Vec<Shelved> {
        let planned = ListStatus::Planning;
        vec![
            show(1, "Frieren: Beyond Journey's End", "Sousou no Frieren", "葬送のフリーレン", ListStatus::Completed),
            show(2, "Attack on Titan", "Shingeki no Kyojin", "進撃の巨人", ListStatus::Completed),
            show(3, "Steins;Gate", "Steins;Gate", "シュタインズ・ゲート", planned),
            show(4, "Pokémon", "Pocket Monsters", "ポケットモンスター", planned),
            show(5, "Hunter x Hunter (2011)", "HUNTER×HUNTER", "ハンター×ハンター", ListStatus::Current),
            show(6, "Ace of Diamond", "Diamond no Ace", "ダイヤのA", planned),
            show(7, "Sailor Moon", "Bishoujo Senshi", "Сейлор Мун", planned),
            show(8, "Frieren Mini", "Marumaru no Mahou", "", ListStatus::Current),
        ]
    }

    fn found(typed: &str) -> Vec<i64> {
        let shows = shelf();
        Finder::of(&shows).find(typed, 9).into_iter().map(|(at, _)| shows[at].id).collect()
    }

    #[test]
    fn any_way_of_writing_a_name_finds_it() {
        for (typed, id) in [
            ("titan", 2),
            ("ATTACK TITAN", 2),
            ("aot", 2),
            ("shingeki", 2),
            ("steinsgate", 3),
            ("steins gate", 3),
            ("pokemon", 4),
            ("Pokémon", 4),
            ("ぽけっと", 4),
            ("hunterxhunter", 5),
            ("Ｈｕｎｔｅｒ", 5),
            ("journeys end", 1),
            ("フリーレン", 1),
            ("巨人", 2),
            ("巨", 2),
            ("сейлор", 7),
            ("СЕЙЛОР мун", 7),
        ] {
            assert_eq!(found(typed).first(), Some(&id), "{typed}");
        }
    }

    #[test]
    fn half_kana_that_no_name_has_find_nothing_wrong() {
        assert!(found("ぴかちゅう").is_empty() && found("  ").is_empty() && found("!?").is_empty());
    }

    #[test]
    fn one_wrong_letter_is_forgiven_and_two_are_not() {
        for typed in ["friern", "frierren", "freiren", "frirren", "grieren", "frieten"] {
            let mut ids = found(typed);
            ids.sort_unstable();
            assert_eq!(ids, [1, 8], "{typed}");
        }
        for typed in ["fraeran", "frxxren", "abc", "frz"] {
            assert!(found(typed).is_empty(), "{typed}: {:?}", found(typed));
        }
    }

    #[test]
    fn a_slip_in_a_whole_name_still_means_that_show_first() {
        let mut shows = shelf();
        shows.push(show(9, "Attack on Titan Final Season", "Shingeki no Kyojin: The Final", "", ListStatus::Current));
        let find = |typed: &str| {
            let found = Finder::of(&shows).find(typed, 3).into_iter();
            found.map(|(at, _)| shows[at].id).collect::<Vec<_>>()
        };
        assert_eq!(find("atack on titan"), [2, 9]);
        assert_eq!(find("attack on tita"), [9, 2]);
    }

    #[test]
    fn a_slip_never_stands_beside_a_sure_match() {
        assert_eq!(found("steins"), [3]);
        assert_eq!(found("frieren"), [8, 1]);
    }

    #[test]
    fn one_letter_lists_what_starts_with_it() {
        assert_eq!(found("a"), [6, 2]);
        assert_eq!(found("h"), [5]);
    }

    #[test]
    fn what_you_watch_comes_first_and_the_latest_of_it() {
        let mut shows = shelf();
        shows.iter_mut().for_each(|show| show.title = format!("Same {}", show.id));
        shows[2].status = Some(ListStatus::Current);
        shows[2].resume = Some(Resume { last_played: 9, ..Resume::default() });
        let first: Vec<_> = Finder::of(&shows).find("same", 3).into_iter().map(|(at, _)| shows[at].id).collect();
        assert_eq!(first, [3, 5, 8]);
    }

    #[test]
    fn a_whole_name_is_a_whole_name() {
        assert!(is_whole("steins gate", &["Steins;Gate"]) && !is_whole("steins", &["Steins;Gate"]));
        assert!(says("pause down", "Pause all downloads") && !says("pause up", "Pause all downloads"));
        assert!(begins("Go to d", "Go to Downloads") && !begins("", "Go to Downloads"));
    }

    #[test]
    fn five_thousand_shows_answer_within_a_frame() {
        let shows: Vec<Shelved> = (0..5000)
            .map(|at| {
                let base = &shelf()[at % 8];
                Shelved { title: format!("{} {at}", base.title), synonyms: vec![format!("Other {at}")], ..base.clone() }
            })
            .collect();
        let finder = Finder::of(&shows);
        let round = || {
            let start = std::time::Instant::now();
            for typed in ["f", "fr", "frieren", "frierne", "attack titan", "フリーレン", "nothing here"] {
                finder.find(typed, 8);
            }
            start.elapsed() / 7
        };
        let each = (0..3).map(|_| round()).min().unwrap();
        println!("each search of 5000 shows took {each:?}");
        let most = match (std::env::var_os("CI").is_some(), cfg!(debug_assertions)) {
            (true, _) => 1000,
            (false, true) => 120,
            (false, false) => 12,
        };
        assert!(each.as_millis() < most, "{each:?}");
    }
}
