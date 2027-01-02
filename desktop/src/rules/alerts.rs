use std::collections::{BTreeMap, BTreeSet};

use super::library::status_label;
use super::schedule::Clock;
use crate::server::schedule::{AlertShow, Note, Notes, Notice};
use crate::server::shows::{Follow, ListStatus};
use crate::system::link::Link;

pub const PANEL_ROWS: usize = 8;
pub const PAGE: i64 = 100;
pub const MOST: i64 = 500;
pub const NEWEST_ONLY: &str = "These are the newest 500. Mark all read and Clear reach the older ones too.";
pub const PANEL_EMPTY: &str = "Nothing new yet. Press Alert on a show to hear when new episodes are out.";
pub const NO_SHOWS: &str = "None yet. Press Alert on a show to hear when new episodes are out.";
pub const WATCHING_TOO: &str = "Shows you mark Watching alert you too.";

const RUNS: usize = 4;
const LONGEST: usize = 10_000;

#[derive(Clone, Debug, PartialEq)]
pub struct Row<'a> {
    pub lead: &'a Note,
    pub ids: Vec<i64>,
    pub unread: Vec<i64>,
    latest: Vec<i64>,
    fresh: Vec<i64>,
}

fn show_of(note: &Note) -> Option<i64> {
    note.anime_id.filter(|id| *id != 0)
}

fn episodes_of(note: &Note) -> Vec<i64> {
    let Some(first) = note.episode.filter(|episode| *episode != 0) else { return Vec::new() };
    (first..=note.payload.through.max(first)).take(LONGEST).collect()
}

pub fn rows<'a>(notes: impl IntoIterator<Item = &'a Note>) -> Vec<Row<'a>> {
    let mut rows: Vec<Row> = Vec::new();
    let mut shows: BTreeMap<i64, usize> = BTreeMap::new();
    for note in notes {
        let show = show_of(note).filter(|_| note.kind == Notice::Release);
        let episodes = episodes_of(note);
        let unread = (!note.read).then_some(note.id);
        let fresh = if note.read { Vec::new() } else { episodes.clone() };
        if let Some(row) = show.and_then(|show| shows.get(&show)).and_then(|at| rows.get_mut(*at)) {
            row.ids.push(note.id);
            row.unread.extend(unread);
            row.fresh.extend(fresh);
            if episodes.last() > row.latest.last() {
                row.latest = episodes;
            }
            continue;
        }
        if let Some(show) = show {
            shows.insert(show, rows.len());
        }
        let unread = unread.into_iter().collect();
        rows.push(Row { lead: note, ids: vec![note.id], unread, latest: episodes, fresh });
    }
    rows
}

pub fn panel(mut rows: Vec<Row>) -> Vec<Row> {
    rows.sort_by_key(|row| row.unread.is_empty());
    rows.truncate(PANEL_ROWS);
    rows
}

pub fn by_day<'a>(notes: &[&'a Note], clock: &Clock) -> (Vec<Row<'a>>, Vec<Row<'a>>) {
    let midnight = clock.midnight(clock.today());
    let (today, earlier): (Vec<&Note>, Vec<&Note>) = notes.iter().partition(|note| note.created_at >= midnight);
    (rows(today), rows(earlier))
}

pub fn runs(sorted: &[i64]) -> String {
    let mut words: Vec<String> = Vec::new();
    for run in sorted.chunk_by(|a, b| *b == a + 1) {
        match run {
            [first, _, .., last] => words.push(format!("{first} to {last}")),
            _ => words.extend(run.iter().map(i64::to_string)),
        }
    }
    if words.len() > RUNS {
        return format!("{} episodes", sorted.len());
    }
    let last = words.pop().unwrap_or_default();
    if words.is_empty() { format!("Ep {last}") } else { format!("Ep {} and {last}", words.join(", ")) }
}

impl Row<'_> {
    fn told(&self) -> BTreeSet<i64> {
        let told = if self.fresh.is_empty() { &self.latest } else { &self.fresh };
        if told.is_empty() { BTreeSet::from([1]) } else { told.iter().copied().collect() }
    }

    pub fn plays(&self) -> Option<(i64, i64)> {
        let show = show_of(self.lead).filter(|_| self.lead.kind == Notice::Release)?;
        Some((show, self.told().first().copied().unwrap_or(1)))
    }

    pub fn opens(&self) -> Option<Link> {
        match self.plays() {
            Some((show, episode)) => Some(Link::Watch { show, episode: u32::try_from(episode).ok()? }),
            None => opens(self.lead),
        }
    }

    fn news(&self) -> Option<String> {
        let note = self.lead;
        Some(match note.kind {
            _ if note.show.is_empty() => return None,
            Notice::Release if note.film => "The film is out".into(),
            Notice::Release => {
                let told: Vec<i64> = self.told().into_iter().collect();
                format!("{} {} out", runs(&told), if told.len() == 1 { "is" } else { "are" })
            }
            Notice::Delay => match note.episode.filter(|episode| *episode != 0)? {
                _ if note.film => "Delayed".into(),
                episode => format!("Episode {episode} delayed"),
            },
            _ => return None,
        })
    }

    pub fn title(&self) -> String {
        let show = &self.lead.show;
        match self.news() {
            Some(news) => format!("{show} · {news}"),
            None if self.lead.kind == Notice::Season && !show.is_empty() => format!("{show} is on AniList"),
            None => self.lead.title.clone(),
        }
    }

    pub fn parts(&self) -> (String, String) {
        match self.news().filter(|_| self.plays().is_some()) {
            Some(news) => (self.lead.show.clone(), news),
            None => (self.title(), String::new()),
        }
    }

    pub fn body(&self, clock: &Clock) -> String {
        if self.lead.kind == Notice::Release { String::new() } else { body(self.lead, clock) }
    }

    pub fn removed_words(&self) -> String {
        match self.lead.show.as_str() {
            "" => "Notification removed".into(),
            show => format!("Removed {show} from notifications"),
        }
    }

    pub fn not_removed_words(&self) -> String {
        match self.lead.show.as_str() {
            "" => "Couldn't remove the notification".into(),
            show => format!("Couldn't remove {show} from notifications"),
        }
    }
}

pub fn opens(note: &Note) -> Option<Link> {
    let show = show_of(note);
    match note.kind {
        Notice::Update => Some(Link::Page { name: "settings", query: "tab=About".into() }),
        Notice::Restore => Some(Link::Page { name: "settings", query: "tab=Library".into() }),
        Notice::Delay | Notice::Season => show.map(Link::Show),
        _ => {
            let episode = note.episode.filter(|episode| *episode != 0).unwrap_or(1);
            Some(Link::Watch { show: show?, episode: u32::try_from(episode).ok()? })
        }
    }
}

pub fn body(note: &Note, clock: &Clock) -> String {
    match note.payload.now_at {
        at if note.kind != Notice::Delay || at == 0 || note.body.is_empty() => note.body.clone(),
        at if at.saturating_mul(1000) > clock.now_millis => format!("Now {}", clock.day_and_time_inside(at)),
        at => format!("Moved to {}", clock.date(at).strftime("%b %-d")),
    }
}

pub fn kept<'a>(feed: &'a Notes, removed: &BTreeSet<i64>) -> (Vec<&'a Note>, i64) {
    let (gone, kept): (Vec<&Note>, Vec<&Note>) = feed.items.iter().partition(|note| removed.contains(&note.id));
    let unread = gone.iter().filter(|note| !note.read).count() as i64;
    (kept, (feed.unread - unread).max(0))
}

pub fn badge(unread: i64) -> String {
    match unread {
        ..=0 => String::new(),
        1..=9 => unread.to_string(),
        _ => "9+".into(),
    }
}

pub fn empty_hint(alerts_off: bool, next: bool) -> &'static str {
    match (alerts_off, next) {
        (true, _) => "Alerts are off for every show. New episodes land here once they're back on.",
        (_, true) => "New episodes of shows that alert you land here.",
        _ => "Press Alert on a show to hear when new episodes are out.",
    }
}

pub fn next_alert<'a>(shows: &'a [AlertShow], silenced: &BTreeSet<i64>, clock: &Clock) -> Option<&'a AlertShow> {
    let ahead = |show: &&AlertShow| show.next_airing_at.saturating_mul(1000) > clock.now_millis;
    shows.iter().filter(ahead).find(|show| show.next_airing_at != 0 && !silenced.contains(&show.anime_id))
}

pub fn next_alert_title(show: &AlertShow) -> String {
    if show.next_episode == 0 { show.title.clone() } else { format!("{} · Ep {}", show.title, show.next_episode) }
}

pub fn next_alert_words(show: &AlertShow, clock: &Clock) -> String {
    format!("Airs {}. The alert comes once it's out.", clock.day_and_time_inside(show.next_airing_at))
}

pub fn shows_title(shows: &[AlertShow], silenced: &BTreeSet<i64>, alerts_off: bool) -> String {
    let over = |show: &AlertShow| matches!(show.status.as_str(), "FINISHED" | "CANCELLED");
    let count = shows.iter().filter(|show| !silenced.contains(&show.anime_id) && !over(show)).count();
    let title = if alerts_off { "Shows that alert you once alerts are back on" } else { "Shows that alert you" };
    if count > 0 { format!("{title} · {count}") } else { title.into() }
}

pub fn show_words(show: &AlertShow, clock: &Clock) -> String {
    let words = when_words(show, clock);
    if show.because == "watching" { words + " · Watching" } else { words }
}

pub fn when_words(show: &AlertShow, clock: &Clock) -> String {
    let (episode, at) = (show.next_episode, show.next_airing_at);
    match show.status.as_str() {
        _ if at.saturating_mul(1000) > clock.now_millis => format!("Ep {episode} · {}", clock.day_and_time(at)),
        "FINISHED" => "Finished airing".into(),
        "CANCELLED" => "Cancelled".into(),
        _ if at != 0 && episode != 0 => format!("Ep {episode} aired {}", clock.day_and_time_inside(at)),
        "NOT_YET_RELEASED" => clock.starts(&show.start_date).unwrap_or_else(|| "No date yet".into()),
        _ => "No date yet".into(),
    }
}

pub fn why_no_alerts(name: &str, follow: &Follow) -> Option<String> {
    let status = match follow.because.as_str() {
        _ if follow.on => return None,
        "dropped" => ListStatus::Dropped,
        "completed" => ListStatus::Completed,
        _ => return None,
    };
    Some(format!("{name} is marked {}, so it gets no alerts.", status_label(Some(status))))
}

pub fn switched_words(title: &str, asked: bool, follow: &Follow) -> String {
    match (follow.on == asked, asked) {
        (true, true) => format!("Alerts on for {title}. You'll hear when something new is out."),
        (true, false) => format!("Alerts off for {title}."),
        _ => why_no_alerts(title, follow)
            .unwrap_or_else(|| format!("Alerts for {title} are still {}.", if follow.on { "on" } else { "off" })),
    }
}

pub fn not_switched_words(title: &str, asked: bool, error: &str) -> String {
    format!("Couldn't turn {} the alert for {title}: {error}", if asked { "on" } else { "off" })
}

#[cfg(test)]
mod tests {
    use jiff::tz::TimeZone;

    use super::*;
    use crate::server::schedule::Payload;

    const NOW: i64 = 1_798_545_600;

    fn clock() -> Clock {
        Clock { now_millis: NOW * 1000, zone: TimeZone::UTC, hour24: false }
    }

    fn release(id: i64, show: i64, episode: i64, read: bool) -> Note {
        let (anime_id, episode) = (Some(show), Some(episode));
        let name = String::from("Frieren");
        Note { id, kind: Notice::Release, anime_id, episode, read, show: name, created_at: NOW, ..Note::default() }
    }

    #[test]
    fn joins_the_releases_of_one_show() {
        let notes = [release(1, 7, 5, false), release(2, 8, 1, true), release(3, 7, 4, false), release(4, 7, 3, true)];
        let rows = rows(&notes);
        assert_eq!(rows.len(), 2);
        assert_eq!((rows[0].ids.clone(), rows[0].unread.clone()), (vec![1, 3, 4], vec![1, 3]));
        assert_eq!(rows[0].title(), "Frieren · Ep 4 and 5 are out");
        assert_eq!(rows[0].opens(), Some(Link::Watch { show: 7, episode: 4 }));
        assert_eq!(rows[1].title(), "Frieren · Ep 1 is out");
    }

    #[test]
    fn shortens_long_runs() {
        assert_eq!(runs(&[1, 2, 3, 5]), "Ep 1 to 3 and 5");
        assert_eq!(runs(&[1, 3, 5, 7, 9]), "5 episodes");
        assert_eq!(runs(&[4]), "Ep 4");
    }

    #[test]
    fn unread_rows_come_first() {
        let notes: Vec<Note> = (1..=12).map(|id| release(id, id, 1, id < 12)).collect();
        let rows = panel(rows(&notes));
        assert_eq!((rows.len(), rows[0].ids[0], rows[1].ids[0]), (PANEL_ROWS, 12, 1));
    }

    #[test]
    fn splits_today_from_earlier() {
        let mut notes = [release(1, 7, 2, true), release(2, 7, 1, true)];
        notes[1].created_at = NOW - 86_400;
        let (today, earlier) = by_day(&notes.each_ref(), &clock());
        assert_eq!((today.len(), earlier.len()), (1, 1));
    }

    #[test]
    fn opens_the_right_place() {
        let of = |kind| Note { kind, episode: Some(3), ..release(1, 7, 3, false) };
        assert_eq!(opens(&of(Notice::Delay)), Some(Link::Show(7)));
        assert_eq!(opens(&of(Notice::Update)), Some(Link::Page { name: "settings", query: "tab=About".into() }));
        assert_eq!(opens(&of(Notice::Restore)), Some(Link::Page { name: "settings", query: "tab=Library".into() }));
        assert_eq!(opens(&Note { anime_id: None, ..of(Notice::Release) }), None);
        assert_eq!(opens(&Note { episode: Some(i64::MAX), ..of(Notice::Release) }), None);
    }

    #[test]
    fn says_where_a_delay_moved() {
        let to = |now_at| Note {
            kind: Notice::Delay,
            body: "Moved".into(),
            payload: Payload { now_at, ..Payload::default() },
            ..release(1, 7, 3, false)
        };
        assert_eq!(body(&to(0), &clock()), "Moved");
        assert!(body(&to(NOW + 60), &clock()).starts_with("Now today "));
        assert!(body(&to(NOW - 60), &clock()).starts_with("Moved to Dec "));
    }

    #[test]
    fn counts_what_is_left() {
        let items = vec![release(1, 7, 1, false), release(2, 7, 2, false), release(3, 8, 1, true)];
        let feed = Notes { items, unread: 12, ..Notes::default() };
        let (left, unread) = kept(&feed, &BTreeSet::from([1, 3]));
        assert_eq!((left.len(), unread), (1, 11));
        assert_eq!([badge(0), badge(9), badge(10)], ["", "9", "9+"]);
        assert_eq!(rows(left)[0].removed_words(), "Removed Frieren from notifications");
    }

    #[test]
    fn says_if_the_switch_took() {
        let follow = |on, because: &str| Follow { on, because: because.into(), ..Follow::default() };
        assert_eq!(switched_words("X", false, &follow(false, "")), "Alerts off for X.");
        assert_eq!(switched_words("X", false, &follow(true, "watching")), "Alerts for X are still on.");
        let dropped = switched_words("X", true, &follow(false, "dropped"));
        assert_eq!(dropped, "X is marked Dropped, so it gets no alerts.");
    }
}
