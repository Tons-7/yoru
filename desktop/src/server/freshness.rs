use std::time::Duration;

use super::downloads::{Downloads, Queue};
use super::episodes::Episodes;
use super::schedule::Notes;
use super::system::Update;

const SECOND: Duration = Duration::from_secs(1);
const MINUTE: Duration = Duration::from_secs(60);
const HOUR: Duration = Duration::from_secs(3600);

pub const USUAL: Duration = MINUTE;
pub const CONTINUE: Duration = Duration::from_secs(2 * 60);
pub const DISCOVER: Duration = Duration::from_secs(10 * 60);
pub const HOME_PICKS: Duration = Duration::from_secs(30 * 60);
pub const SCHEDULE: Duration = Duration::from_secs(5 * 60);
pub const CARD: Duration = Duration::from_secs(30 * 60);
pub const RECOMMEND: Duration = HOUR;
pub const ACCOUNTS: Duration = Duration::from_secs(5 * 60);
pub const CACHE: Duration = Duration::from_secs(30);
pub const HELD_RELEASES: Duration = MINUTE;
pub const BETTER_COPIES: Duration = Duration::from_secs(5 * 60);
pub const LIBRARY: Duration = Duration::from_secs(5 * 60);
pub const LIBRARY_COUNTS: Duration = Duration::from_secs(30);
pub const DEVICES: Duration = Duration::from_secs(4);
pub const ACCESS: Duration = Duration::from_secs(15);
pub const JOBS: Duration = Duration::from_secs(10);
pub const SCANNING: Duration = Duration::from_secs(2);
pub const PLAY_STAGE: Duration = SECOND;
pub const OUTSIDE_PLAYER: Duration = Duration::from_secs(5);
pub const PROGRESS: Duration = Duration::from_secs(10);
pub const PAIR_WAIT: Duration = Duration::from_secs(3);

const MISSING: Duration = Duration::from_secs(5 * 60);
const JUST_AIRED: Duration = Duration::from_secs(30);
const PENDING: Duration = Duration::from_secs(3);
const AFTER_AIRING: i64 = 15;
const CLOCK_DRIFT: i64 = 3 * 60;

const REFRESHING: [u64; 7] = [1500, 3000, 6000, 12_000, 20_000, 30_000, 45_000];
const AGAIN: [u64; 6] = [1, 2, 3, 5, 8, 15];

pub fn aired(partial: bool) -> Duration {
    if partial { MINUTE } else { SCHEDULE }
}

pub fn franchise(incomplete: bool) -> Duration {
    if incomplete { MINUTE } else { HOME_PICKS }
}

pub fn extra(staff_missing: bool) -> Duration {
    if staff_missing { DISCOVER } else { HOUR * 12 }
}

pub fn filters(partial: bool) -> Duration {
    if partial { MINUTE } else { HOUR * 24 }
}

pub fn until_airing(at: i64, now: i64) -> Duration {
    Duration::from_secs((at - now + AFTER_AIRING).clamp(AFTER_AIRING, 3600).unsigned_abs())
}

pub fn episodes(answer: &Episodes, now: i64) -> Option<Duration> {
    if answer.titles_pending || answer.derive_pending {
        return Some(PENDING);
    }
    if answer.airing_due {
        return Some(JUST_AIRED);
    }
    let ahead = answer.items.iter().filter_map(|e| e.air_date).filter(|&at| at > now - CLOCK_DRIFT).min();
    let airing = ahead.map(|at| until_airing(at, now));
    let missing = answer.items.iter().any(|e| e.missing).then_some(MISSING);
    airing.into_iter().chain(missing).min()
}

pub fn notes(notes: &Notes, hidden: bool) -> Duration {
    match (notes.checking, hidden) {
        (true, _) => PENDING,
        (_, true) => MINUTE,
        _ => Duration::from_secs(30),
    }
}

pub fn downloads(downloads: &Downloads, queue: &Queue, now: i64) -> Duration {
    Duration::from_secs(if downloads.busy() || queue.busy(now) { 5 } else { 15 })
}

pub fn update(update: &Update) -> Duration {
    let notes_missing = !update.updated_from.is_empty() && update.checked_at.is_empty() && update.whats_new.is_empty();
    if update.changing() {
        Duration::from_millis(500)
    } else if notes_missing {
        SECOND * 2
    } else {
        SECOND * 30
    }
}

pub fn refreshing(turn: usize) -> Duration {
    REFRESHING.get(turn).map_or(MISSING, |&ms| Duration::from_millis(ms))
}

pub fn again(failed: u32, hidden: bool) -> Duration {
    let last = AGAIN[AGAIN.len() - 1];
    let usual = AGAIN.get(failed as usize).copied().unwrap_or(last);
    Duration::from_secs(if hidden { usual.max(4 * last) } else { usual })
}

#[cfg(test)]
mod tests {
    use super::super::episodes::Episode;
    use super::*;

    fn airing(at: i64) -> Episodes {
        Episodes { items: vec![Episode { air_date: Some(at), ..Episode::default() }], ..Episodes::default() }
    }

    #[test]
    fn episodes_are_asked_for_again_just_after_airing() {
        assert_eq!(episodes(&airing(1100), 1000), Some(Duration::from_secs(115)));
        assert_eq!(episodes(&airing(990), 1000), Some(Duration::from_secs(15)));
        assert_eq!(episodes(&airing(90_000), 1000), Some(HOUR));
        assert_eq!(episodes(&airing(100), 1000), None);
        assert_eq!(episodes(&Episodes { titles_pending: true, ..airing(1100) }, 1000), Some(PENDING));
    }

    #[test]
    fn an_update_is_followed_closely_only_while_something_changes() {
        let told = |text: &str| update(&super::super::read(text.as_bytes()).unwrap());
        assert_eq!(told(r#"{"stage":"restarting"}"#), Duration::from_millis(500));
        assert_eq!(told(r#"{"stage":"idle","updatedFrom":"1"}"#), SECOND * 2);
        assert_eq!(told(r#"{"stage":"idle","updatedFrom":"1","checkedAt":"2026"}"#), SECOND * 30);
        assert_eq!(told(r#"{"stage":"idle","available":true,"checkedAt":"2026"}"#), SECOND * 30);
    }

    #[test]
    fn pauses_grow_and_stay_long() {
        let pauses: Vec<u64> = (0..8).map(|n| again(n, false).as_secs()).collect();
        assert_eq!(pauses, [1, 2, 3, 5, 8, 15, 15, 15]);
        assert_eq!(again(0, true), MINUTE);
        assert_eq!(refreshing(0), Duration::from_millis(1500));
        assert_eq!(refreshing(99), MISSING);
    }
}
