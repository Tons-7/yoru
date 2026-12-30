use std::sync::Arc;

use gpui::{App, Context};

use super::{Core, Follow, NEVER, OWN_FILE, SERVED, Said, clock, facts};
use crate::rules::watching::Progress;
use crate::server::episodes::Episodes;
use crate::server::stream::Loaded;
use crate::server::watch::Opened;
use crate::server::watching::Session;
use crate::state::saved::{self, Held};
use crate::video::preview;

fn session_of(held: &Held, start: f64) -> Session {
    let stored = &held.stored;
    Session {
        anime_id: stored.show,
        episode: stored.episode,
        title: stored.release.clone(),
        source: stored.source.clone(),
        info_hash: stored.info_hash.clone(),
        file_index: stored.file_index,
        start_at: start,
        size: stored.bytes,
        ..Session::default()
    }
}

impl Core {
    pub(super) fn find_held(&self, cx: &App) -> Option<Arc<Held>> {
        let place = self.place().filter(|place| place.room.is_none() && !self.room.on)?;
        saved::held((place.show, place.episode), cx).map(Arc::new)
    }

    pub(super) fn plays_alone(&self, cx: &App) -> bool {
        self.run.held.is_some() && saved::cut_off(cx)
    }

    pub(super) fn listed(&self, follow: &Follow, cx: &App) -> Option<Arc<Episodes>> {
        let held = self.run.held.as_ref().map(|held| held.list.clone());
        if self.plays_alone(cx) { held } else { follow.list.data(cx).or(held) }
    }

    pub(super) fn say_gap(&self, cx: &mut Context<Self>) {
        let alone = self.plays_alone(cx);
        let gap = self.run.held.as_ref().filter(|_| alone).and_then(|held| held.gap.clone());
        if let Some(words) = gap {
            cx.emit(Said::Notice(words.into()));
        }
    }

    pub(super) fn play_saved(&mut self, cx: &mut Context<Self>) -> bool {
        if self.run.held.is_some() {
            return false;
        }
        let Some(held) = self.find_held(cx) else { return false };
        self.play_held(held, cx);
        true
    }

    pub(super) fn play_held(&mut self, held: Arc<Held>, cx: &mut Context<Self>) {
        let from = self.run.from.take();
        let start = if self.run.settled { self.status.seconds } else { from.unwrap_or(held.start_at) };
        if self.run.settled {
            self.run.wants_play = self.status.playing;
        }
        self.run.held = Some(held.clone());
        let path = held.path.to_string_lossy().into_owned();
        let session = session_of(&held, start);
        let file = facts::file_of(&session);
        if self.file != file {
            (self.quality.sound, self.quality.titles, self.quality.fonts) = (None, None, None);
            let kept = self.kept_delay(&session.title, cx).filter(|kept| *kept != 0.);
            self.delay = kept.unwrap_or_default();
            self.run.delay_kept = kept.is_some();
            self.file = file;
        }
        self.scripts.retain(|own| !(SERVED..OWN_FILE).contains(&own.track));
        self.quality.inside.clear();
        (self.quality.asking, self.quality.tell) = (None, None);
        (self.run.asked, self.run.made, self.run.health) = (None, None, None);
        (self.run.settled, self.run.described) = (false, false);
        self.run.parts = preview::Arrived::Whole;
        self.run.loaded = Some(Loaded { complete: true, ranges: Vec::new() });
        (self.run.due.health, self.run.due.loaded, self.run.due.titles) = (NEVER, NEVER, NEVER);
        (self.run.due.reopen, self.run.due.again) = (NEVER, NEVER);
        self.run.progress = Progress::new(session.anime_id, session.episode, start, clock());
        self.run.opened = Some(Opened { url: path.clone(), path: path.clone(), complete: true, ..Opened::default() });
        self.run.session = Some(session);
        self.yoru_gone = false;
        self.show(path, start, cx);
        self.begin_titles(cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::saved::Stored;

    #[test]
    fn a_saved_copy_is_told_as_the_same_release() {
        let stored = Stored {
            show: 21,
            episode: 4,
            release: "Show 04".into(),
            info_hash: "abc".into(),
            file_index: 2,
            bytes: 900,
            ..Stored::default()
        };
        let held = Held {
            stored,
            path: "21-4-1.video".into(),
            start_at: 30.,
            gap: None,
            page: Arc::default(),
            list: Arc::default(),
            prefs: Arc::default(),
            skips: Arc::default(),
        };
        let session = session_of(&held, 45.);
        assert_eq!((session.anime_id, session.episode, session.size, session.start_at), (21, 4, 900, 45.));
        assert_eq!((session.info_hash.as_str(), session.file_index), ("abc", 2));
    }
}
