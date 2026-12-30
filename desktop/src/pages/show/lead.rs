use crate::rules::schedule::Clock;
use crate::rules::show::{Lead, NextSeason, Watching};
use crate::server::episodes::Episode;
use crate::server::shows::Season;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Again {
    pub label: &'static str,
    pub yes: &'static str,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Play {
    pub show: i64,
    pub episode: i64,
    pub label: String,
    pub done: Option<f64>,
    pub hint: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub enum Main {
    #[default]
    Unsure,
    Play(Play),
    Next(Play, Again),
    Again(Again),
    Wait {
        label: String,
        note: &'static str,
        unseen: bool,
    },
}

impl Main {
    pub fn play(&self) -> Option<&Play> {
        match self {
            Self::Play(play) | Self::Next(play, _) => Some(play),
            _ => None,
        }
    }

    pub fn again(&self) -> Option<Again> {
        match self {
            Self::Next(_, again) | Self::Again(again) => Some(*again),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub enum Part<'a, T> {
    Coming,
    In(&'a [T]),
}

pub struct Told<'a> {
    pub id: i64,
    pub watching: Watching<'a>,
    pub seasons: Part<'a, Season>,
    pub following: Part<'a, Episode>,
}

impl Told<'_> {
    pub fn main(&self, clock: &Clock) -> Main {
        let watching = &self.watching;
        if watching.needs_settings() {
            return Main::Unsure;
        }
        match watching.lead(clock) {
            Lead::Play { episode, label, done } => {
                Main::Play(Play { show: self.id, episode, label, done, hint: String::new() })
            }
            Lead::Wait { label, note } => {
                let unreleased = watching.page.facts.status == "NOT_YET_RELEASED";
                Main::Wait { label, note, unseen: unreleased && watching.page.progress == 0 }
            }
            Lead::Rewatch { label, yes } => self.over(Again { label, yes }, clock),
        }
    }

    fn over(&self, again: Again, clock: &Clock) -> Main {
        let Part::In(seasons) = self.seasons else { return Main::Unsure };
        let Some(next) = NextSeason::after(self.id, seasons) else { return Main::Again(again) };
        let episodes = match self.following {
            Part::In(episodes) => episodes,
            Part::Coming if next.needs_episodes => return Main::Unsure,
            Part::Coming => &[],
        };
        if !next.plays(episodes, clock.now_millis) {
            return Main::Again(again);
        }
        let season = next.season;
        let names = [Some(&season.title), season.english.as_ref(), Some(&season.romaji)];
        let hint = names.into_iter().flatten().find(|name| !name.is_empty()).cloned().unwrap_or_default();
        let play = Play { show: season.id, episode: next.episode, label: next.label(), done: None, hint };
        Main::Next(play, again)
    }
}

#[cfg(test)]
mod tests {
    use jiff::tz::TimeZone;

    use super::*;
    use crate::server::shows::{ListStatus, Page};

    fn clock() -> Clock {
        Clock { now_millis: 1_798_000_000_000, zone: TimeZone::UTC, hour24: true }
    }

    fn page(status: &str, progress: i64, listed: Option<ListStatus>) -> Page {
        let mut page = Page { id: 1, progress, list_status: listed, ..Page::default() };
        page.facts.status = status.into();
        page.facts.episodes = Some(12);
        page
    }

    fn season(id: i64, status: &str, progress: i64) -> Season {
        Season {
            id,
            ordinal: id,
            title: format!("Season {id}"),
            status: Some(status.into()),
            episodes: Some(12),
            progress,
            ..Season::default()
        }
    }

    fn main(page: &Page, seasons: Part<Season>, following: Part<Episode>) -> Main {
        let watching = Watching { page, episodes: &[], skips_filler: Some(false) };
        Told { id: 1, watching, seasons, following }.main(&clock())
    }

    #[test]
    fn a_finished_show_waits_for_its_seasons() {
        let page = page("FINISHED", 12, Some(ListStatus::Completed));
        assert_eq!(main(&page, Part::Coming, Part::Coming), Main::Unsure);
        let Main::Again(again) = main(&page, Part::In(&[]), Part::Coming) else { panic!() };
        assert_eq!((again.label, again.yes), ("Rewatch from Ep 1", "Restart from Ep 1"));
    }

    #[test]
    fn the_next_season_comes_first_and_the_rewatch_second() {
        let page = page("FINISHED", 12, Some(ListStatus::Completed));
        let seasons = [season(1, "FINISHED", 12), season(2, "FINISHED", 0)];
        let main = main(&page, Part::In(&seasons), Part::Coming);
        let play = main.play().unwrap();
        assert_eq!((play.show, play.episode, play.label.as_str()), (2, 1, "Play next season"));
        assert_eq!(play.hint, "Season 2");
        assert!(main.again().is_some());
    }

    #[test]
    fn an_airing_season_is_offered_only_with_an_episode_that_is_out() {
        let page = page("FINISHED", 12, Some(ListStatus::Completed));
        let seasons = [season(1, "FINISHED", 12), season(2, "RELEASING", 3)];
        assert_eq!(main(&page, Part::In(&seasons), Part::Coming), Main::Unsure);
        assert!(matches!(main(&page, Part::In(&seasons), Part::In(&[])), Main::Again(_)));
        let out = [Episode { number: 4, air_date: Some(1_700_000_000), ..Episode::default() }];
        let main = main(&page, Part::In(&seasons), Part::In(&out));
        assert_eq!(main.play().unwrap().label, "Play next season · Ep 4");
    }

    #[test]
    fn a_show_that_is_not_out_offers_the_alert() {
        let Main::Wait { label, unseen, .. } = main(&page("NOT_YET_RELEASED", 0, None), Part::Coming, Part::Coming)
        else {
            panic!()
        };
        assert_eq!((label.as_str(), unseen), ("Not out yet", true));
    }

    #[test]
    fn a_new_show_plays_its_first_episode() {
        let main = main(&page("FINISHED", 0, None), Part::Coming, Part::Coming);
        let play = main.play().unwrap();
        assert_eq!((play.show, play.episode, play.label.as_str()), (1, 1, "Play Ep 1"));
        assert_eq!(main.again(), None);
    }
}
