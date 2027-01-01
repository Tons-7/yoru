use std::collections::{BTreeSet, HashSet};

use crate::rules::finding::says;
use crate::rules::library::{episode_span, grouped, play_label};
use crate::rules::schedule::{Clock, Following, history_days, history_row};
use crate::server::library::Watched;

pub const HEAD: f32 = 44.;
pub const SHOW: f32 = 104.;
pub const EPISODE: f32 = 56.;
pub const MORE: f32 = 104.;
pub const END: f32 = 32.;

pub type Key = (String, i64);

#[derive(Clone, Debug, PartialEq)]
pub struct Group {
    pub key: Key,
    pub latest: Watched,
    pub episodes: Vec<Watched>,
    pub open: bool,
    pub line: String,
    pub next: String,
    pub done: bool,
    pub play: Option<(i64, String)>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Line {
    Day(String),
    Show(Box<Group>),
    Episode { of: Key, own: Box<Watched>, last: bool },
    More,
    End,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Stop {
    Show(Key),
    Episode(Key, String),
}

impl Group {
    pub fn opens(&self) -> bool {
        self.episodes.len() > 1
    }
}

impl Line {
    pub fn tall(&self) -> f32 {
        match self {
            Self::Day(_) => HEAD,
            Self::Show(group) if group.open => SHOW - 8.,
            Self::Show(_) => SHOW,
            Self::Episode { last, .. } => EPISODE + if *last { 12. } else { 0. },
            Self::More => MORE,
            Self::End => END,
        }
    }

    pub fn key(&self) -> String {
        match self {
            Self::Day(words) => format!("day {words}"),
            Self::Show(group) => format!("show {} {}", group.key.0, group.key.1),
            Self::Episode { of, own, .. } => format!("episode {} {} {}", of.0, of.1, own.ep_key),
            Self::More => "more".into(),
            Self::End => "end".into(),
        }
    }

    pub fn stop(&self) -> Option<Stop> {
        match self {
            Self::Show(group) => Some(Stop::Show(group.key.clone())),
            Self::Episode { of, own, .. } => Some(Stop::Episode(of.clone(), own.ep_key.clone())),
            _ => None,
        }
    }
}

pub fn episodes_of(count: i64) -> String {
    format!("{} {}", grouped(count), if count == 1 { "episode" } else { "episodes" })
}

pub fn numbers(episodes: &[Watched]) -> String {
    let mut own: Vec<i64> = episodes.iter().map(|entry| entry.episode).collect();
    own.sort_unstable();
    own.dedup();
    let in_a_row = own.len() > 2 && own.windows(2).all(|pair| pair[1] == pair[0] + 1);
    if own.len() > 5 || in_a_row {
        return episode_span(&own);
    }
    let words: Vec<String> = own.iter().map(i64::to_string).collect();
    format!("Ep {}", words.join(", "))
}

pub fn matching<'a>(all: &'a [Watched], typed: &str, known: &HashSet<i64>) -> Vec<&'a Watched> {
    let typed = typed.trim();
    let fits = |entry: &&Watched| {
        typed.is_empty()
            || known.contains(&entry.anime_id)
            || says(typed, &entry.title)
            || says(typed, &entry.romaji)
            || entry.english.as_deref().is_some_and(|name| says(typed, name))
    };
    all.iter().filter(fits).collect()
}

pub fn without_doubles(pages: &[&[Watched]]) -> Vec<Watched> {
    let mut seen = HashSet::new();
    let all = pages.iter().flat_map(|page| page.iter());
    all.filter(|entry| seen.insert((entry.anime_id, entry.ep_key.clone()))).cloned().collect()
}

pub fn lay(entries: &[&Watched], open: &BTreeSet<Key>, clock: &Clock) -> Vec<Line> {
    let mut lines = Vec::new();
    for day in history_days(entries, clock) {
        lines.push(Line::Day(day.heading.clone()));
        for show in day.shows {
            let key = (day.heading.clone(), show.latest.anime_id);
            let row = history_row(show.latest, clock);
            let total = show.latest.episodes;
            let play = match &show.following {
                Some(Following::Play { episode, resume }) => {
                    Some((*episode, play_label(*episode, resume.is_some(), false)))
                }
                _ => None,
            };
            let episodes: Vec<Watched> = show.episodes.into_iter().cloned().collect();
            let line = format!("{} · {} · {}", numbers(&episodes), row.time, row.words);
            let is_open = episodes.len() > 1 && open.contains(&key);
            lines.push(Line::Show(Box::new(Group {
                key: key.clone(),
                latest: show.latest.clone(),
                open: is_open,
                line,
                done: matches!(show.following, Some(Following::Done)),
                next: show
                    .following
                    .filter(|next| match next {
                        Following::Play { resume: None, .. } => false,
                        Following::Play { episode, resume: Some(_) } => {
                            !(episodes.len() == 1 && episodes[0].episode == *episode)
                        }
                        _ => true,
                    })
                    .map(|next| next.text(total, clock))
                    .unwrap_or_default(),
                play,
                episodes: episodes.clone(),
            })));
            if is_open {
                let count = episodes.len();
                lines.extend(episodes.into_iter().enumerate().map(|(at, own)| Line::Episode {
                    of: key.clone(),
                    own: Box::new(own),
                    last: at + 1 == count,
                }));
            }
        }
    }
    lines
}

pub fn write_open(open: &BTreeSet<Key>) -> String {
    let mut text = String::new();
    for (day, id) in open {
        let part = format!("{id}@{day}|");
        if text.len() + part.len() > 200 {
            break;
        }
        text.push_str(&part);
    }
    text
}

pub fn read_open(text: &str) -> BTreeSet<Key> {
    let parts = text.split('|').filter_map(|part| part.split_once('@'));
    parts.filter_map(|(id, day)| Some((day.to_string(), id.parse().ok()?))).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_800_000_000;

    fn clock() -> Clock {
        Clock { now_millis: NOW * 1000, zone: jiff::tz::TimeZone::UTC, hour24: true }
    }

    fn seen(id: i64, episode: i64, ago: i64) -> Watched {
        Watched {
            anime_id: id,
            title: format!("Show {id}"),
            ep_key: episode.to_string(),
            episode,
            progress: 3,
            episodes: Some(12),
            finished: true,
            play_count: 1,
            last_played: NOW - ago,
            ..Watched::default()
        }
    }

    #[test]
    fn one_line_for_each_show_and_day_that_opens() {
        let all = [seen(1, 3, 60), seen(1, 2, 120), seen(2, 7, 180), seen(1, 1, 90_000)];
        let own: Vec<&Watched> = all.iter().collect();
        let lines = lay(&own, &BTreeSet::new(), &clock());
        let kinds: Vec<_> = lines.iter().map(|line| matches!(line, Line::Day(_))).collect();
        assert_eq!(kinds, [true, false, false, true, false]);
        let Line::Show(first) = &lines[1] else { panic!() };
        assert_eq!((first.episodes.len(), first.opens(), first.next.as_str()), (2, true, ""));
        assert_eq!(first.play, Some((4, "Play Ep 4".into())));
        assert!(first.line.starts_with("Ep 2, 3 · "));
        let Line::Show(earlier) = &lines[4] else { panic!() };
        assert_eq!((earlier.next.as_str(), &earlier.play), ("", &None));
        let open = BTreeSet::from([first.key.clone()]);
        let opened = lay(&own, &open, &clock());
        assert_eq!(opened.len(), 7);
        assert!(matches!(&opened[3], Line::Episode { last: true, own, .. } if own.episode == 2));
        assert_eq!(read_open(&write_open(&open)), open);
    }

    #[test]
    fn one_episode_alone_has_nothing_to_open() {
        let all = [seen(1, 3, 60)];
        let own: Vec<&Watched> = all.iter().collect();
        let lines = lay(&own, &BTreeSet::new(), &clock());
        let Line::Show(group) = &lines[1] else { panic!() };
        assert!(!group.opens());
        let opened = lay(&own, &BTreeSet::from([group.key.clone()]), &clock());
        assert_eq!((opened.len(), &opened), (2, &lines));
    }

    #[test]
    fn many_episodes_are_named_as_a_run() {
        let said = |own: &[i64]| numbers(&own.iter().map(|number| seen(1, *number, 0)).collect::<Vec<_>>());
        assert_eq!(said(&[13, 11, 12, 12]), "Episodes 11–13");
        assert_eq!((said(&[4]), said(&[5, 4])), ("Ep 4".into(), "Ep 4, 5".into()));
        assert_eq!((said(&[1, 2, 7]), said(&[1, 2, 3, 4, 5, 6])), ("Ep 1, 2, 7".into(), "Episodes 1–6".into()));
    }

    #[test]
    fn a_show_is_found_by_its_other_names_too() {
        let all = [Watched { romaji: "Sousou no Frieren".into(), ..seen(1, 1, 0) }, seen(2, 1, 0)];
        let ids = |typed: &str, known: &[i64]| {
            let known = known.iter().copied().collect();
            matching(&all, typed, &known).into_iter().map(|own| own.anime_id).collect::<Vec<_>>()
        };
        assert_eq!((ids("", &[]), ids("frier", &[]), ids("zz", &[2])), (vec![1, 2], vec![1], vec![2]));
    }

    #[test]
    fn an_entry_that_moved_to_the_next_page_is_shown_once() {
        let (one, two) = ([seen(1, 1, 0), seen(1, 2, 0)], [seen(1, 2, 0), seen(1, 3, 0)]);
        assert_eq!(without_doubles(&[&one, &two]).len(), 3);
    }
}
