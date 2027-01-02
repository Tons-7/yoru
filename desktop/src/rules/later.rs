use jiff::ToSpan;
use jiff::civil::Date;

use super::alerts::runs;
use super::library::count_of;
use super::schedule::Clock;

pub const NIGHT: i64 = 2 * 60;
pub const EVENING: i64 = 23 * 60;
const STEP: i64 = 30;
const WHOLE_DAY: i64 = 24 * 60;
const FARTHEST: i64 = 360;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pick {
    pub day: Date,
    pub minute: i64,
}

pub fn last_day(clock: &Clock) -> Date {
    clock.today().saturating_add(FARTHEST.days())
}

pub fn times(clock: &Clock, day: Date) -> Vec<i64> {
    let ahead = |minute: &i64| clock.moment(day, *minute) > clock.now();
    (0..WHOLE_DAY / STEP).map(|at| at * STEP).filter(ahead).collect()
}

pub fn can_pick(clock: &Clock, day: Date) -> bool {
    day >= clock.today() && day <= last_day(clock) && !times(clock, day).is_empty()
}

impl Pick {
    pub fn first(clock: &Clock) -> Self {
        Self { day: clock.today().saturating_add(1.day()), minute: NIGHT }
    }

    pub fn of(clock: &Clock, unix: i64) -> Self {
        let pick = Self { day: clock.date(unix), minute: clock.minute(unix) };
        if unix > clock.now() { pick } else { Self::first(clock) }
    }

    pub fn tonight(clock: &Clock) -> Option<Self> {
        let pick = Self { day: clock.today(), minute: EVENING };
        (pick.at(clock) > clock.now()).then_some(pick)
    }

    pub fn at(self, clock: &Clock) -> i64 {
        clock.moment(self.day, self.minute)
    }

    pub fn on(self, day: Date, clock: &Clock) -> Self {
        let day = day.clamp(clock.today(), last_day(clock));
        let day = if can_pick(clock, day) { day } else { clock.today().saturating_add(1.day()) };
        let minute = if clock.moment(day, self.minute) > clock.now() {
            self.minute
        } else {
            times(clock, day).first().copied().unwrap_or(NIGHT)
        };
        Self { day, minute }
    }

    pub fn moved(self, days: i64, clock: &Clock) -> Self {
        self.on(self.day.saturating_add(days.days()), clock)
    }
}

pub fn month_of(day: Date) -> Date {
    day.first_of_month()
}

pub fn next_month(month: Date, by: i64) -> Date {
    month.saturating_add(by.months()).first_of_month()
}

pub fn weeks(month: Date) -> Vec<[Option<Date>; 7]> {
    let first = month.first_of_month();
    let before = first.weekday().to_monday_zero_offset() as usize;
    let days = first.days_in_month() as usize;
    let day =
        |at: usize| (at >= before && at < before + days).then(|| first.saturating_add(((at - before) as i64).days()));
    (0..(before + days).div_ceil(7)).map(|week| std::array::from_fn(|at| day(week * 7 + at))).collect()
}

pub fn episodes_words(numbers: &[i64], film: bool) -> String {
    if film {
        return "Film".into();
    }
    let all = runs(numbers);
    let Some(which) = all.strip_prefix("Ep ") else { return all };
    format!("{} {which}", if numbers.len() == 1 { "Episode" } else { "Episodes" })
}

pub fn how_many(count: usize, film: bool) -> String {
    if film { "the film".into() } else { count_of(count as i64, "episode") }
}

#[cfg(test)]
mod tests {
    use jiff::Timestamp;
    use jiff::civil::date;
    use jiff::tz::TimeZone;

    use super::*;

    fn clock(now: &str) -> Clock {
        let now = now.parse::<Timestamp>().unwrap().as_millisecond();
        Clock { now_millis: now, zone: TimeZone::get("Europe/Berlin").unwrap(), hour24: true }
    }

    #[test]
    fn a_plan_starts_in_the_night_and_never_in_the_past() {
        let clock = clock("2027-01-01T21:10:00Z");
        let first = Pick::first(&clock);
        assert_eq!((first.day, first.minute), (date(2027, 1, 2), NIGHT));
        assert_eq!(clock.planned(first.at(&clock)), "tomorrow at 02:00");
        let today = first.on(date(2027, 1, 1), &clock);
        assert_eq!((today.day, today.minute), (date(2027, 1, 1), 22 * 60 + 30));
        assert_eq!(first.on(date(2026, 12, 1), &clock).day, date(2027, 1, 1));
        assert_eq!(first.moved(4000, &clock).day, last_day(&clock));
        assert_eq!(Pick::tonight(&clock).map(|pick| clock.planned(pick.at(&clock))).as_deref(), Some("today at 23:00"));
        assert_eq!(Pick::of(&clock, 5), first);
        let far = first.on(date(2027, 1, 29), &clock);
        assert_eq!(clock.planned(far.at(&clock)), "Fri, Jan 29 at 02:00");
        assert_eq!(Pick::of(&clock, far.at(&clock)), far);
        assert_eq!(clock.planned_on(far.at(&clock)), "on Fri, Jan 29 at 02:00");
        assert_eq!(clock.planned_on(first.at(&clock)), "tomorrow at 02:00");
    }

    #[test]
    fn the_last_minutes_of_a_day_offer_the_next_one() {
        let clock = clock("2027-01-01T22:45:00Z");
        assert!(!can_pick(&clock, date(2027, 1, 1)) && Pick::tonight(&clock).is_none());
        assert_eq!(Pick::first(&clock).on(date(2027, 1, 1), &clock).day, date(2027, 1, 2));
    }

    #[test]
    fn a_change_of_the_clocks_keeps_the_time_of_day() {
        let clock = clock("2027-03-20T12:00:00Z");
        for day in [27, 28, 29] {
            let pick = Pick { day: date(2027, 3, day), minute: 8 * 60 };
            assert_eq!(clock.time(pick.at(&clock)), "08:00");
        }
    }

    #[test]
    fn months_are_whole_weeks_from_monday() {
        let january = weeks(date(2027, 1, 14));
        assert_eq!((january.len(), january[0][4], january[4][6]), (5, Some(date(2027, 1, 1)), Some(date(2027, 1, 31))));
        assert_eq!(january[0][3], None);
        let all: usize = weeks(date(2028, 2, 1)).iter().flatten().flatten().count();
        assert_eq!(all, 29);
        assert_eq!(next_month(date(2027, 1, 1), -1), date(2026, 12, 1));
        assert_eq!(next_month(date(2027, 12, 1), 1), date(2028, 1, 1));
    }

    #[test]
    fn what_is_planned_is_said_shortly() {
        assert_eq!(episodes_words(&[1, 2, 3, 7], false), "Episodes 1 to 3 and 7");
        assert_eq!(episodes_words(&[9], false), "Episode 9");
        assert_eq!(episodes_words(&[1, 3, 5, 7, 9, 11, 13, 15], false), "8 episodes");
        assert_eq!((episodes_words(&[1], true), how_many(1, true)), ("Film".into(), "the film".into()));
        assert_eq!(how_many(12, false), "12 episodes");
    }
}
