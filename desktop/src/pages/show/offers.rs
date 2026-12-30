use std::sync::Arc;

use crate::rules::activity::size;
use crate::rules::choosing::{Get, Supply};
use crate::rules::episodes::Stock;
use crate::server::downloads::Cache;
use crate::server::episodes::{Episode, Episodes};

pub struct Supplied {
    pub list: Option<Arc<Episodes>>,
    pub unreleased: bool,
    pub failed: bool,
    pub stock: Stock,
    pub episode_bytes: f64,
    pub drive: Option<Arc<Cache>>,
    pub progress: i64,
    pub now: i64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Offer {
    pub id: &'static str,
    pub words: String,
    pub size: String,
    pub numbers: Vec<i64>,
}

impl Supplied {
    pub fn episodes(&self) -> &[Episode] {
        self.list.as_ref().map_or(&[], |list| &list.items)
    }

    fn of(&self, episodes: &[Episode], no_filler: bool) -> Get {
        let supply = Supply {
            episodes,
            unreleased: self.unreleased,
            failed: self.failed,
            stock: &self.stock,
            episode_bytes: self.episode_bytes,
            drive: self.drive.as_deref(),
        };
        Get::of(supply, no_filler, self.now)
    }

    pub fn get(&self, no_filler: bool) -> Get {
        self.of(self.episodes(), no_filler)
    }

    pub fn everything(&self, no_filler: bool) -> Get {
        let unseen = |episode: &Episode| Episode { watched: false, ..episode.clone() };
        self.of(&self.episodes().iter().map(unseen).collect::<Vec<_>>(), no_filler)
    }

    pub fn only(&self, numbers: &[i64]) -> Get {
        let kept = self.episodes().iter().filter(|episode| numbers.contains(&episode.number));
        let wanted =
            |episode: &Episode| Episode { filler: String::new(), recap: false, watched: false, ..episode.clone() };
        self.of(&kept.map(wanted).collect::<Vec<_>>(), false)
    }

    fn unwatched(&self, no_filler: bool) -> Vec<i64> {
        let new = |number: &i64| self.episodes().iter().any(|episode| episode.number == *number && !episode.watched);
        self.get(no_filler).numbers.into_iter().filter(new).collect()
    }

    fn offer(&self, id: &'static str, words: String, numbers: &[i64]) -> Offer {
        let bytes = (numbers.len() as f64 * self.episode_bytes).round() as i64;
        Offer { id, words, size: size(bytes), numbers: numbers.to_vec() }
    }

    pub fn offers(&self, no_filler: bool) -> Vec<Offer> {
        let (unwatched, all) = (self.unwatched(no_filler), self.everything(no_filler).numbers);
        let ahead: Vec<i64> = unwatched.iter().copied().filter(|number| *number > self.progress).collect();
        let ahead = if ahead.is_empty() { &unwatched } else { &ahead };
        let mut offers = Vec::new();
        if let Some(next) = ahead.first() {
            offers.push(self.offer("next", "Next episode".into(), &[*next]));
        }
        for (id, count) in [("next-3", 3), ("next-12", 12)] {
            if ahead.len() > count {
                offers.push(self.offer(id, format!("Next {count}"), &ahead[..count]));
            }
        }
        if unwatched.len() > 1 {
            offers.push(self.offer("unwatched", format!("All unwatched ({})", unwatched.len()), &unwatched));
        }
        if all.len() > unwatched.len() {
            offers.push(self.offer("everything", format!("Everything out ({})", all.len()), &all));
        }
        offers
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GB: f64 = 1024. * 1024. * 1024.;

    fn supplied(count: i64, watched: i64) -> Supplied {
        let episode = |number| Episode {
            number,
            display: number,
            air_date: Some(1_600_000_000),
            watched: number <= watched,
            filler: if number % 5 == 0 { "filler".into() } else { String::new() },
            ..Episode::default()
        };
        Supplied {
            list: Some(Arc::new(Episodes { items: (1..=count).map(episode).collect(), ..Episodes::default() })),
            unreleased: false,
            failed: false,
            stock: Stock::default(),
            episode_bytes: GB,
            drive: None,
            progress: watched,
            now: 1_798_000_000_000,
        }
    }

    fn told(offers: &[Offer]) -> Vec<(&str, usize)> {
        offers.iter().map(|offer| (offer.words.as_str(), offer.numbers.len())).collect()
    }

    #[test]
    fn the_choices_go_from_one_to_all() {
        let offers = supplied(28, 1).offers(false);
        let wanted = [
            ("Next episode", 1),
            ("Next 3", 3),
            ("Next 12", 12),
            ("All unwatched (27)", 27),
            ("Everything out (28)", 28),
        ];
        assert_eq!(told(&offers), wanted);
        assert_eq!(offers[0].numbers, [2]);
        assert_eq!(offers[1].size, "3.0 GB");
    }

    #[test]
    fn choices_that_say_the_same_come_once() {
        assert_eq!(told(&supplied(3, 0).offers(false)), [("Next episode", 1), ("All unwatched (3)", 3)]);
        assert_eq!(told(&supplied(4, 3).offers(false)), [("Next episode", 1), ("Everything out (4)", 4)]);
        assert_eq!(told(&supplied(4, 4).offers(false)), [("Everything out (4)", 4)]);
        assert!(supplied(0, 0).offers(false).is_empty());
    }

    #[test]
    fn no_filler_is_left_out_of_every_choice() {
        let offers = supplied(12, 0).offers(true);
        assert!(offers.iter().all(|offer| offer.numbers.iter().all(|number| number % 5 != 0)));
        assert_eq!(told(&offers), [("Next episode", 1), ("Next 3", 3), ("All unwatched (10)", 10)]);
    }

    #[test]
    fn many_or_too_big_ones_ask_and_fillers_alone_do_not() {
        let supplied = supplied(40, 0);
        let first = |count: i64| (1..=count).collect::<Vec<_>>();
        assert!(!supplied.only(&first(12)).asks);
        assert!(supplied.only(&first(27)).asks);
        let drive = Cache { free_bytes: Some(2 * GB as i64), ..Cache::default() };
        let tight = Supplied { drive: Some(Arc::new(drive)), ..supplied };
        assert!(tight.only(&first(3)).asks);
        assert!(!tight.only(&first(1)).asks);
    }
}
