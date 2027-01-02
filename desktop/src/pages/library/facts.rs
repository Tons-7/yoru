use std::collections::HashMap;
use std::time::Duration;

use serde::Deserialize;

use crate::server::fault::Trouble;
use crate::server::library::Shelf;
use crate::server::live::Topic;
use crate::server::{Answer, Client, Items, Reply, freshness};
use crate::state::fetching::{Ask, Moment};

const HOUR: Duration = Duration::from_secs(3600);

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct InOrder(pub Shelf);

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Extras;

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Extra {
    pub id: i64,
    pub season: Option<String>,
    pub season_year: Option<i64>,
    pub genres: Vec<String>,
    pub added: i64,
    #[serde(rename = "onPc")]
    pub on_pc: i64,
}

fn plain<T>(value: T) -> Answer<T> {
    Answer { value, saved: None, refreshing: false, live: false }
}

impl Ask for InOrder {
    type Got = Vec<i64>;

    fn load(&self, yoru: &Client) -> Reply<Answer<Self::Got>> {
        yoru.whole_library(&self.0).map(|shows| plain(shows.into_iter().map(|show| show.id).collect()))
    }

    fn topic(&self) -> Option<Topic> {
        Some(Topic::Library)
    }

    fn again(&self, _: Option<&Self::Got>, _: &Moment) -> Option<Duration> {
        Some(freshness::LIBRARY)
    }

    fn rest(&self) -> Duration {
        HOUR
    }
}

impl Ask for Extras {
    type Got = HashMap<i64, Extra>;

    fn load(&self, yoru: &Client) -> Reply<Answer<Self::Got>> {
        match yoru.get::<Items<Extra>>("/api/library/all") {
            Err(fault) if fault.trouble == Trouble::Missing => Ok(plain(HashMap::new())),
            told => told.map(|page| plain(page.items.into_iter().map(|own| (own.id, own)).collect())),
        }
    }

    fn topic(&self) -> Option<Topic> {
        Some(Topic::Library)
    }

    fn again(&self, _: Option<&Self::Got>, _: &Moment) -> Option<Duration> {
        Some(freshness::LIBRARY)
    }

    fn rest(&self) -> Duration {
        HOUR
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_the_server_says_beside_a_show_is_read() {
        let told = r#"{"items":[{"id":5,"season":"FALL","seasonYear":2023,"genres":["Drama"],"onPc":3,"added":17},
            {"id":6,"season":null,"genres":[]}]}"#;
        let page: Items<Extra> = serde_json::from_str(told).unwrap();
        let first = &page.items[0];
        assert_eq!((first.season.as_deref(), first.season_year, first.on_pc), (Some("FALL"), Some(2023), 3));
        assert_eq!((first.added, first.genres.as_slice()), (17, ["Drama".to_string()].as_slice()));
        assert_eq!((page.items[1].on_pc, page.items[1].season.is_none()), (0, true));
    }
}
