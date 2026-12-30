use std::collections::VecDeque;

const HIGHEST: f64 = 120.;
const FASTEST_SCREEN: f64 = 2000.;
const ANIME: f64 = 24000. / 1001.;
const MOST_TIMES: u32 = 8;
const LEAST_TIMES: f64 = 1.9;
const FIT: f64 = 0.002;
const LONGEST_SPAN: f64 = 0.25;
const SHORTEST_SPAN: f64 = 0.002;
const NEAR: f64 = 0.02;
const SOON: f64 = 0.005;
const LATE: f64 = 0.002;
const SPANS_AHEAD: usize = 3;
const VIDEO_RATES: [f64; 10] =
    [24000. / 1001., 24., 25., 30000. / 1001., 30., 48000. / 1001., 48., 50., 60000. / 1001., 60.];
const RATE_NEAR: f64 = 0.015;
const LEAST_RATE: f64 = 12.;
const GAPS: usize = 24;
const ENOUGH_GAPS: usize = 8;
const UNEVEN: f64 = 0.3;

pub const WINDOW: f64 = 2.;
const LATE_SHARE: f64 = 0.1;
const LEAST_MADE: u32 = 20;
const MOST_LOST: u32 = 2;
const BARE_SHARE: f64 = 0.25;
const SLOW_WINDOWS: u32 = 3;
const CLEAN_WINDOWS: u32 = 15;
const FIRST_WAIT: f64 = 300.;
const LONGEST_WAIT: f64 = 7200.;

const PRECISE_ABOVE: u32 = 1280;
const PLAIN_LINES: f64 = 1920. * 1080.;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Rate {
    #[default]
    Auto,
    Highest,
    Middle,
    Lowest,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Here {
    #[default]
    Auto,
    Off,
    On,
}

impl Here {
    pub fn runs(self, shared: bool) -> bool {
        match self {
            Self::Auto => shared,
            Self::Off => false,
            Self::On => true,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Pace {
    Times(u32, f64),
    Grid(f64),
}

impl Pace {
    pub fn fps(self) -> f64 {
        match self {
            Self::Times(_, fps) | Self::Grid(fps) => fps,
        }
    }

    pub fn adds(self) -> bool {
        !matches!(self, Self::Times(0 | 1, _))
    }
}

fn believed(source: f64) -> f64 {
    if source.is_finite() && source > 0. { source } else { ANIME }
}

pub fn paces(screen: f64, source: f64) -> Vec<Pace> {
    let source = believed(source);
    if !(screen > 0. && screen <= FASTEST_SCREEN) {
        let fits = |times: &u32| *times as f64 * source <= HIGHEST + 0.5;
        let mut all: Vec<_> =
            (2..=MOST_TIMES).rev().filter(fits).map(|times| Pace::Times(times, times as f64 * source)).collect();
        if all.is_empty() {
            all.push(Pace::Times(1, source));
        }
        return all;
    }
    let mut all = Vec::new();
    let mut part = (screen / (HIGHEST + 0.5)).ceil().max(1.);
    while screen / part >= source * LEAST_TIMES {
        let fps = screen / part;
        let times = (fps / source).round();
        let fits = times >= 2. && (times * source * part - screen).abs() <= screen * FIT;
        if !fits {
            all.push(Pace::Grid(fps));
        } else if times <= MOST_TIMES as f64 {
            all.push(Pace::Times(times as u32, times * source));
        }
        part += 1.;
    }
    if all.is_empty() {
        all.push(Pace::Times(1, source));
    }
    all
}

pub fn pace(rate: Rate, screen: f64, source: f64, down: usize) -> Pace {
    let all = paces(screen, source);
    let last = all.len() - 1;
    all[match rate {
        Rate::Auto => down.min(last),
        Rate::Highest => 0,
        Rate::Middle => all.len() / 2,
        Rate::Lowest => last,
    }]
}

pub fn can_drop(rate: Rate, screen: f64, source: f64, down: usize) -> bool {
    rate == Rate::Auto && pace(rate, screen, source, down + 1).fps() < pace(rate, screen, source, down).fps()
}

pub fn room_for(pace: Pace, source: f64, retimed: bool) -> usize {
    let each = match pace {
        Pace::Times(times, _) => times as usize - (times > 0 && !retimed) as usize,
        Pace::Grid(fps) => ((fps / believed(source)).ceil() as usize).min(MOST_TIMES as usize),
    };
    each * SPANS_AHEAD + 1
}

pub fn card_room(size: (u32, u32), pictures: usize) -> u64 {
    let pixels = size.0 as f64 * size.1 as f64;
    let own = 110. + 200. * (pixels / PLAIN_LINES);
    (own * 1048576. + pixels * 4. * pictures as f64) as u64
}

pub fn wants_precise(size: (u32, u32)) -> bool {
    size.0.max(size.1) > PRECISE_ABOVE
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Kind {
    #[default]
    Moving,
    #[cfg_attr(any(feature = "cross", not(windows)), allow(dead_code))]
    Cut,
    Held,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Span {
    pub start: f64,
    pub end: f64,
    pub kind: Kind,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Part {
    Own,
    Made(f32),
}

pub fn moments(span: Span, pace: Pace, speed: f64) -> Vec<(f64, Part)> {
    let long = span.end - span.start;
    if !long.is_finite() || long <= 0. {
        return Vec::new();
    }
    let still = span.kind != Kind::Moving || !(SHORTEST_SPAN..=LONGEST_SPAN).contains(&long) || !pace.adds();
    let step = speed / pace.fps();
    match pace {
        Pace::Times(..) => {
            let times = if still { 1 } else { (long / step).round().clamp(1., MOST_TIMES as f64) as u32 };
            let at = |part: u32| span.start + long * part as f64 / times as f64;
            let part = |part: u32| if part == 0 { Part::Own } else { Part::Made(part as f32 / times as f32) };
            (0..times).map(|one| (at(one), part(one))).collect()
        }
        Pace::Grid(_) => {
            let place = |at: f64| (at / step - NEAR).ceil();
            let (first, next) = (place(span.start), place(span.end));
            let inside = (0..MOST_TIMES).map(|one| first + one as f64).take_while(|at| *at < next).map(|at| at * step);
            let part = |at: f64| {
                let share = (at - span.start) / long;
                if still || share <= NEAR { Part::Own } else { Part::Made(share as f32) }
            };
            inside.take(if still { 1 } else { MOST_TIMES as usize }).map(|at| (at, part(at))).collect()
        }
    }
}

#[derive(Debug, Default)]
pub struct Rhythm {
    last: Option<f64>,
    gaps: VecDeque<f64>,
    known: f64,
}

fn named(rate: f64) -> f64 {
    let off = |known: &f64| (known - rate).abs() / known;
    let near = VIDEO_RATES.into_iter().min_by(|one, two| off(one).total_cmp(&off(two)));
    near.filter(|known| off(known) < RATE_NEAR).unwrap_or(rate)
}

impl Rhythm {
    pub fn jumped(&mut self) {
        self.last = None;
    }

    pub fn note(&mut self, at: f64, lasts: f64) {
        if self.known == 0. && lasts > 0. && 1. / lasts >= LEAST_RATE {
            self.known = named(1. / lasts);
        }
        let gap = self.last.replace(at).map(|last| at - last);
        let Some(gap) = gap.filter(|gap| (SHORTEST_SPAN..=LONGEST_SPAN).contains(gap)) else {
            return;
        };
        self.gaps.push_back(gap);
        if self.gaps.len() > GAPS {
            self.gaps.pop_front();
        }
        if self.gaps.len() >= ENOUGH_GAPS {
            self.settle();
        }
    }

    fn settle(&mut self) {
        let mut sorted: Vec<f64> = self.gaps.iter().copied().collect();
        sorted.sort_by(f64::total_cmp);
        let middle = sorted[sorted.len() / 2];
        let even: Vec<f64> = sorted.into_iter().filter(|gap| (gap - middle).abs() <= middle * UNEVEN).collect();
        let rate = even.len() as f64 / even.iter().sum::<f64>();
        if even.len() * 2 > self.gaps.len() && rate >= LEAST_RATE {
            self.known = named(rate);
        }
    }

    pub fn rate(&self) -> f64 {
        believed(self.known)
    }

    pub fn known(&self) -> Option<f64> {
        (self.known > 0.).then_some(self.known)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Entry<P> {
    pub at: f64,
    pub value: u64,
    pub made: bool,
    pub picture: P,
}

#[derive(Debug, PartialEq)]
pub enum Due<P> {
    Show(Entry<P>),
    Keep,
    Plain,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Passed {
    pub late: u32,
    pub skipped: u32,
}

#[derive(Debug)]
pub struct Line<P> {
    entries: VecDeque<Entry<P>>,
    spans: VecDeque<(f64, f64)>,
}

impl<P> Default for Line<P> {
    fn default() -> Self {
        Self { entries: VecDeque::new(), spans: VecDeque::new() }
    }
}

impl<P> Line<P> {
    pub fn clear(&mut self) {
        *self = Self::default();
    }

    pub fn reach(&mut self, span: Span, first: Option<f64>) {
        match (self.spans.back_mut(), first) {
            (Some(last), _) if span.start <= last.1 + SHORTEST_SPAN => last.1 = last.1.max(span.end),
            (_, Some(first)) => self.spans.push_back((first, span.end)),
            _ => {}
        }
    }

    pub fn add(&mut self, entry: Entry<P>) {
        self.entries.push_back(entry);
    }

    pub fn covers(&self, now: f64, speed: f64) -> bool {
        let soon = now + SOON * speed;
        self.spans.iter().any(|(from, to)| *from <= soon && soon < *to)
    }

    pub fn wait(&self, now: f64, speed: f64) -> Option<f64> {
        let next = self.entries.front()?.at;
        Some(((next - now) / speed - SOON).max(0.))
    }

    pub fn take(&mut self, now: f64, speed: f64, reached: u64) -> (Due<P>, Passed) {
        let (soon, gone) = (now + SOON * speed, now - LATE * speed);
        while self.spans.front().is_some_and(|(_, to)| *to <= gone) && self.spans.len() > 1 {
            self.spans.pop_front();
        }
        let end = self.spans.front().map_or(f64::INFINITY, |(_, to)| *to);
        let (mut best, mut passed) = (None, Passed::default());
        while let Some(front) = self.entries.front() {
            if front.at > soon || (best.is_some() && front.at > gone) {
                break;
            }
            let ready = front.value <= reached;
            let over = self.entries.get(1).map_or(end, |next| next.at) <= gone;
            if !ready && !over {
                break;
            }
            let entry = self.entries.pop_front();
            if !ready {
                passed.late += 1;
            } else if best.is_some() {
                passed.skipped += 1;
            }
            if ready {
                best = entry;
            }
        }
        match best {
            _ if !self.covers(now, speed) => {
                passed.skipped += best.is_some() as u32;
                (Due::Plain, passed)
            }
            Some(entry) => (Due::Show(entry), passed),
            None => (Due::Keep, passed),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Window {
    pub asked: f64,
    pub bare: f64,
    pub made: u32,
    pub late: u32,
    pub lost: u32,
}

impl Window {
    pub fn is_slow(&self) -> bool {
        let owed = self.made + self.late;
        let late = owed >= LEAST_MADE && self.late as f64 > owed as f64 * LATE_SHARE;
        late || self.lost >= MOST_LOST || self.bare > self.asked * BARE_SHARE
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
    PreciseOff,
    RateDown,
    SharperDown,
    Stop,
    RateUp,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Can {
    pub precise: bool,
    pub rate: bool,
    pub sharper: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Care {
    slow: u32,
    clean: u32,
    pub down: usize,
}

impl Care {
    pub fn judge(&mut self, window: &Window, can: Can) -> Option<Change> {
        if !window.is_slow() {
            self.slow = 0;
            self.clean += 1;
            if self.down == 0 || self.clean < CLEAN_WINDOWS {
                return None;
            }
            self.clean = 0;
            self.down -= 1;
            return Some(Change::RateUp);
        }
        self.clean = 0;
        self.slow += 1;
        if self.slow < SLOW_WINDOWS {
            return None;
        }
        self.slow = 0;
        if can.precise {
            return Some(Change::PreciseOff);
        }
        if can.rate {
            self.down += 1;
            return Some(Change::RateDown);
        }
        Some(if can.sharper { Change::SharperDown } else { Change::Stop })
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rest {
    until: f64,
    wait: f64,
}

impl Rest {
    pub fn start(&mut self, now: f64) {
        self.wait = if self.wait == 0. { FIRST_WAIT } else { (self.wait * 2.).min(LONGEST_WAIT) };
        self.until = now + self.wait;
    }

    pub fn over(&self, now: f64) -> bool {
        now >= self.until
    }
}

pub fn number(value: f64) -> String {
    let text = format!("{value:.3}");
    text.trim_end_matches('0').trim_end_matches('.').to_string()
}

pub fn choices(screen: f64, source: f64) -> Vec<(Rate, String)> {
    let mut found: Vec<(Rate, String)> = Vec::new();
    for rate in [Rate::Highest, Rate::Middle, Rate::Lowest] {
        let label = format!("{:.0}", pace(rate, screen, source, 0).fps());
        if found.iter().all(|(_, known)| *known != label) {
            found.push((rate, label));
        }
    }
    found.push((Rate::Auto, "Auto".into()));
    found.reverse();
    found
}

pub fn chosen(rate: Rate, screen: f64, source: f64) -> Rate {
    if rate == Rate::Auto {
        return rate;
    }
    let fps = pace(rate, screen, source, 0).fps().round();
    let same = |known: &Rate| pace(*known, screen, source, 0).fps().round() == fps;
    [Rate::Highest, Rate::Middle, Rate::Lowest].into_iter().find(same).unwrap_or(rate)
}

pub fn hint(rate: Rate, screen: f64, source: f64, running: Option<f64>) -> String {
    let pace = pace(rate, screen, source, 0);
    let fps = pace.fps().round();
    if !pace.adds() {
        return "This screen can't show more frames than the episode has.".into();
    }
    if rate != Rate::Auto {
        let times = number((fps / believed(source) * 10.).round() / 10.);
        return format!("{fps} fps, {times}× the episode's frame rate.");
    }
    match running.map(f64::round).filter(|running| *running < fps) {
        Some(running) => format!("{running} fps for now, so {} keeps up.", here!()),
        None => format!("{fps} fps, the best fit for this screen."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const STEP: f64 = 1001. / 24000.;

    fn fps(screen: f64, source: f64) -> Vec<f64> {
        paces(screen, source).iter().map(|pace| (pace.fps() * 10.).round() / 10.).collect()
    }

    fn span(start: f64, end: f64) -> Span {
        Span { start, end, kind: Kind::Moving }
    }

    fn line(pace: Pace, spans: usize) -> Line<usize> {
        let mut line = Line::default();
        for at in 0..spans {
            let span = span(at as f64 * STEP, (at + 1) as f64 * STEP);
            let moments = moments(span, pace, 1.);
            line.reach(span, moments.first().map(|(at, _)| *at));
            for (at, part) in moments {
                line.add(Entry { at, value: 0, made: part != Part::Own, picture: 0 });
            }
        }
        line
    }

    #[test]
    fn a_grid_that_misses_the_source_frames_leaves_no_hole() {
        for phase in 0..40 {
            let mut line = line(Pace::Grid(60.), 48);
            let (mut shown, mut plain) = (0, 0);
            for refresh in 1..118 {
                match line.take(refresh as f64 / 60. + phase as f64 * 0.0004, 1., 0).0 {
                    Due::Show(_) => shown += 1,
                    Due::Plain => plain += 1,
                    Due::Keep => {}
                }
            }
            assert!(plain == 0 && shown >= 116, "{phase}: {shown} shown, {plain} plain");
        }
    }

    #[test]
    fn a_line_starts_with_its_first_picture() {
        let mut line = Line::<u32>::default();
        line.reach(span(1., 1.04), None);
        assert!(!line.covers(1.01, 1.));
        line.reach(span(1.04, 1.08), Some(1.05));
        assert!(!line.covers(1.04, 1.) && line.covers(1.046, 1.));
    }

    #[test]
    fn plain_playback_fills_a_hole_in_the_line() {
        let mut line = Line::default();
        for (from, to) in [(0., 0.04), (0.04, 0.08), (0.2, 0.24)] {
            line.reach(span(from, to), Some(from));
            line.add(Entry { at: from, value: 0, made: false, picture: 0 });
        }
        let covered = |line: &Line<i32>, now: f64| line.covers(now, 1.);
        assert!(covered(&line, 0.05) && !covered(&line, 0.1) && covered(&line, 0.21));
        assert!(matches!(line.take(0.04, 1., 0).0, Due::Show(_)));
        assert_eq!(line.take(0.1, 1., 0).0, Due::Plain);
        assert!(matches!(line.take(0.2, 1., 0).0, Due::Show(_)));
    }

    #[test]
    fn pictures_that_came_after_their_time_are_never_shown() {
        let mut line = line(Pace::Times(5, 5. * ANIME), 1);
        let (due, passed) = line.take(STEP * 1.5, 1., 0);
        assert_eq!((due, passed.skipped), (Due::Plain, 5));
    }

    #[test]
    fn rates_are_even_parts_of_the_screen() {
        assert_eq!(paces(120., ANIME)[0], Pace::Times(5, 5. * ANIME));
        assert_eq!(fps(120., ANIME), [119.9, 60.]);
        assert_eq!(paces(240., ANIME)[0], Pace::Times(5, 5. * ANIME));
        assert_eq!(fps(240., ANIME), [119.9, 80., 60., 48.]);
        assert_eq!(paces(144., ANIME)[0], Pace::Times(3, 3. * ANIME));
        assert_eq!(paces(60., ANIME), [Pace::Grid(60.)]);
        assert_eq!(paces(165., ANIME)[0], Pace::Grid(82.5));
        assert_eq!(paces(119.88, ANIME)[0], Pace::Times(5, 5. * ANIME));
    }

    #[test]
    fn no_rate_is_over_the_limit_or_too_close_to_the_episode() {
        for screen in [48., 50., 59.94, 60., 72., 75., 90., 100., 120., 144., 165., 240., 280., 360., 480., 540.] {
            for source in [ANIME, 24., 25., 29.97, 30., 50., 59.94, 60.] {
                for pace in paces(screen, source) {
                    assert!(pace.fps() <= HIGHEST + 0.5, "{screen} {source} {pace:?}");
                    assert!(!pace.adds() || pace.fps() >= source * LEAST_TIMES, "{screen} {source} {pace:?}");
                    assert!(room_for(pace, source, true) <= 25);
                }
            }
        }
    }

    #[test]
    fn an_unknown_screen_gets_whole_multiples() {
        assert_eq!(fps(0., ANIME), [119.9, 95.9, 71.9, 48.]);
        assert_eq!(paces(f64::NAN, 60.), [Pace::Times(2, 120.)]);
        assert_eq!(paces(0., 100.), [Pace::Times(1, 100.)]);
        assert_eq!(paces(4294967295., ANIME), paces(0., ANIME));
    }

    #[test]
    fn a_fast_episode_on_a_slow_screen_gains_nothing() {
        let pace = pace(Rate::Auto, 60., 59.94, 0);
        assert!(!pace.adds());
        assert_eq!(hint(Rate::Auto, 60., 59.94, None), "This screen can't show more frames than the episode has.");
        assert_eq!(moments(span(0., 1. / 60.), pace, 1.), [(0., Part::Own)]);
    }

    #[test]
    fn choices_pick_the_ends_and_the_middle() {
        assert_eq!(pace(Rate::Highest, 240., ANIME, 9).fps(), 5. * ANIME);
        assert_eq!(pace(Rate::Lowest, 240., ANIME, 0).fps(), 2. * ANIME);
        assert_eq!(pace(Rate::Middle, 240., ANIME, 0).fps(), 60.);
        assert_eq!(pace(Rate::Auto, 240., ANIME, 1).fps(), 80.);
        assert_eq!(pace(Rate::Auto, 240., ANIME, 50).fps(), 2. * ANIME);
    }

    #[test]
    fn only_auto_steps_down_and_only_while_a_slower_rate_is_left() {
        assert!(can_drop(Rate::Auto, 120., ANIME, 0));
        assert!(!can_drop(Rate::Auto, 120., ANIME, 2));
        assert!(!can_drop(Rate::Highest, 120., ANIME, 0));
        assert!(!can_drop(Rate::Auto, 60., ANIME, 0));
    }

    #[test]
    fn double_speed_needs_fewer_pictures_between() {
        assert_eq!(pace(Rate::Auto, 120., ANIME * 2., 0), Pace::Grid(120.));
        assert_eq!(room_for(Pace::Times(5, 120.), ANIME, false), 13);
        assert_eq!(room_for(Pace::Times(5, 120.), ANIME, true), 16);
        assert_eq!(room_for(Pace::Grid(120.), ANIME * 2., false), 10);
        assert_eq!(room_for(Pace::Times(1, 24.), 24., false), 1);
    }

    #[test]
    fn a_multiple_splits_a_span_evenly() {
        let got = moments(span(10., 10.05), Pace::Times(5, 100.), 1.);
        assert_eq!(got.len(), 5);
        assert_eq!(got[0], (10., Part::Own));
        assert_eq!(got[2].1, Part::Made(0.4));
        assert!((got[4].0 - 10.04).abs() < 1e-9);
    }

    #[test]
    fn rounded_file_times_still_give_the_same_number() {
        for (start, end) in [(1.001, 1.043), (1.043, 1.084), (1.084, 1.126)] {
            assert_eq!(moments(span(start, end), Pace::Times(5, 5. * ANIME), 1.).len(), 5);
        }
    }

    #[test]
    fn a_shorter_span_gets_fewer_pictures() {
        assert_eq!(moments(span(0., 1. / 60.), Pace::Times(5, 120.), 1.).len(), 2);
        assert_eq!(moments(span(0., 1. / 12.), Pace::Times(5, 120.), 1.).len(), 8);
    }

    #[test]
    fn nothing_is_drawn_across_a_cut_a_hold_or_a_gap() {
        for kind in [Kind::Cut, Kind::Held] {
            let still = Span { start: 5., end: 5. + STEP, kind };
            assert_eq!(moments(still, Pace::Times(5, 120.), 1.), [(5., Part::Own)]);
            let grid = moments(still, Pace::Grid(60.), 1.);
            assert!(grid.len() == 1 && grid[0].1 == Part::Own && grid[0].0 >= 5. && grid[0].0 < 5.017);
        }
        assert_eq!(moments(span(5., 6.), Pace::Times(5, 120.), 1.), [(5., Part::Own)]);
        assert!(moments(span(5., 5.), Pace::Times(5, 120.), 1.).is_empty());
        assert!(moments(span(5., 4.), Pace::Grid(60.), 1.).is_empty());
        assert!(moments(span(f64::NAN, 4.), Pace::Grid(60.), 1.).is_empty());
    }

    #[test]
    fn a_screen_that_does_not_fit_gets_one_picture_for_each_refresh() {
        let mut all = Vec::new();
        for at in 0..240 {
            all.extend(moments(span(at as f64 * STEP, (at + 1) as f64 * STEP), Pace::Grid(60.), 1.));
        }
        assert!((all.len() as i64 - (240. * STEP * 60.).round() as i64).abs() <= 1, "{}", all.len());
        for two in all.windows(2) {
            assert!((two[1].0 - two[0].0 - 1. / 60.).abs() < 1e-6, "{two:?}");
        }
        assert!(all.iter().all(|(_, part)| !matches!(part, Part::Made(t) if *t <= 0. || *t >= 1.)));
    }

    #[test]
    fn times_in_whole_milliseconds_leave_no_hole_in_the_grid() {
        let at = |frame: usize| (frame as f64 * STEP * 1000.).round() / 1000.;
        for screen in [60., 75., 82.5, 120.] {
            let spans = (0..2400).map(|frame| span(at(frame), at(frame + 1)));
            let all: Vec<f64> =
                spans.flat_map(|span| moments(span, Pace::Grid(screen), 1.)).map(|(at, _)| at * screen).collect();
            for two in all.windows(2) {
                assert!((two[1] - two[0] - 1.).abs() < 1e-6, "{screen}: {two:?}");
            }
        }
    }

    #[test]
    fn speed_stretches_the_grid() {
        let got = moments(span(0., STEP), Pace::Grid(120.), 2.);
        assert_eq!(got.len(), 3);
        assert!((got[1].0 - 2. / 120.).abs() < 1e-9);
        assert_eq!(moments(span(0., STEP), Pace::Times(5, 5. * ANIME * 0.5), 0.5).len(), 5);
    }

    #[test]
    fn the_rate_of_the_episode_is_measured_and_named() {
        let mut rhythm = Rhythm::default();
        assert_eq!(rhythm.known(), None);
        rhythm.note(0., 0.041708);
        assert_eq!(rhythm.rate(), ANIME);
        for at in 1..40 {
            rhythm.note((at as f64 * STEP * 1000.).round() / 1000., 0.);
        }
        assert_eq!(rhythm.rate(), ANIME);
        rhythm.jumped();
        rhythm.note(900., 0.);
        for at in 1..40 {
            rhythm.note(900. + at as f64 / 60., 0.);
        }
        assert_eq!(rhythm.rate(), 60.);
    }

    #[test]
    fn a_silly_rate_is_not_believed() {
        let mut rhythm = Rhythm::default();
        rhythm.note(0., 0.04);
        for at in 1..40 {
            rhythm.note(at as f64 * 0.2, 0.);
        }
        assert_eq!(rhythm.rate(), 25.);
        let mut silent = Rhythm::default();
        for at in [0., 0., -5., f64::NAN, 1e9] {
            silent.note(at, 0.);
        }
        assert_eq!((silent.known(), silent.rate()), (None, ANIME));
    }

    #[test]
    fn a_steady_screen_shows_every_picture_once() {
        let mut line = line(Pace::Times(5, 5. * ANIME), 240);
        let (mut shown, mut lost) = (0, Passed::default());
        for refresh in 0..1200 {
            let wobble = (refresh * 7 % 5) as f64 * 0.0004;
            let (due, passed) = line.take(refresh as f64 / 120. + wobble, 1., 0);
            shown += matches!(due, Due::Show(_)) as u32;
            lost.skipped += passed.skipped;
        }
        assert!(shown >= 1198, "{shown}");
        assert_eq!(lost, Passed::default());
    }

    #[test]
    fn every_fitting_and_unfitting_screen_stays_even() {
        for screen in [60., 75., 100., 120., 144., 165., 240., 360.] {
            let pace = pace(Rate::Auto, screen, ANIME, 0);
            let mut line = line(pace, 480);
            let (mut shown, mut skipped, mut longest, mut last) = (0, 0, 0., 0.);
            let refreshes = (19. * screen) as u32;
            for refresh in 0..refreshes {
                let now = refresh as f64 / screen + 0.0013;
                let (due, passed) = line.take(now, 1., 0);
                skipped += passed.skipped;
                if matches!(due, Due::Show(_)) {
                    shown += 1;
                    longest = f64::max(longest, now - last);
                    last = now;
                }
            }
            let wanted = 19. * pace.fps();
            assert!((shown as f64 - wanted).abs() <= 3., "{screen}: {shown} of {wanted}");
            assert!(skipped <= 1, "{screen}: {skipped}");
            assert!(longest <= 2.01 / pace.fps() + 1. / screen, "{screen}: {longest}");
        }
    }

    #[test]
    fn a_painter_that_was_held_up_catches_up_at_once() {
        let mut line = line(Pace::Times(5, 5. * ANIME), 24);
        line.take(0., 1., 0);
        let (due, passed) = line.take(0.5, 1., 0);
        let Due::Show(entry) = due else { panic!("nothing to show") };
        assert!((entry.at - 0.5).abs() < 0.01);
        assert!(passed.skipped > 50 && passed.late == 0);
    }

    #[test]
    fn an_unfinished_picture_is_waited_for_and_then_left_out() {
        let mut line = Line::default();
        for (at, value) in [(0., 0), (0.008, 1), (0.016, 2), (0.025, 0)] {
            line.add(Entry { at, value, made: value > 0, picture: value });
        }
        line.reach(span(0., 0.05), Some(0.));
        assert!(matches!(line.take(0., 1., 0).0, Due::Show(_)));
        assert_eq!(line.take(0.008, 1., 0), (Due::Keep, Passed::default()));
        assert!(matches!(line.take(0.009, 1., 1).0, Due::Show(Entry { value: 1, .. })));
        assert_eq!(line.take(0.016, 1., 1), (Due::Keep, Passed::default()));
        let (due, passed) = line.take(0.028, 1., 1);
        assert!(matches!(due, Due::Show(Entry { value: 0, .. })));
        assert_eq!(passed, Passed { late: 1, skipped: 0 });
    }

    #[test]
    fn plain_playback_takes_over_where_the_line_ends() {
        let mut line = line(Pace::Times(2, 48.), 2);
        assert_eq!(line.take(-1., 1., 0).0, Due::Plain);
        while let Due::Show(_) = line.take(2. * STEP - 0.0051, 1., 0).0 {}
        assert_eq!(line.take(2. * STEP - 0.0051, 1., 0).0, Due::Keep);
        assert_eq!(line.take(2. * STEP - 0.004, 1., 0).0, Due::Plain);
        line.clear();
        assert_eq!((line.wait(0., 1.), line.take(0.01, 1., 0).0), (None, Due::Plain));
    }

    #[test]
    fn a_line_whose_last_picture_never_came_ends_too() {
        let mut line = Line::default();
        line.add(Entry { at: 0., value: 9, made: true, picture: 0 });
        line.reach(span(0., 0.04), Some(0.));
        assert_eq!(line.take(0.01, 1., 0).0, Due::Keep);
        assert_eq!(line.take(0.05, 1., 0), (Due::Plain, Passed { late: 1, skipped: 0 }));
    }

    #[test]
    fn the_wait_follows_the_speed() {
        let mut line = Line::default();
        assert_eq!(line.wait(0., 1.), None);
        line.add(Entry { at: 0.105, value: 0, made: false, picture: 0 });
        line.reach(span(0., 0.2), Some(0.));
        assert!((line.wait(0., 1.).unwrap() - 0.1).abs() < 1e-9);
        assert!((line.wait(0., 2.).unwrap() - 0.0475).abs() < 1e-9);
        assert_eq!(line.wait(1., 1.), Some(0.));
    }

    fn slow() -> Window {
        Window { asked: 2., bare: 0., made: 100, late: 50, lost: 0 }
    }

    fn clean() -> Window {
        Window { asked: 2., bare: 0.1, made: 190, late: 4, lost: 1 }
    }

    #[test]
    fn a_window_is_slow_for_each_reason_alone() {
        assert!(slow().is_slow() && !clean().is_slow());
        assert!(Window { lost: 2, ..clean() }.is_slow());
        assert!(Window { bare: 0.6, ..clean() }.is_slow());
        assert!(!Window { asked: 2., made: 5, late: 5, ..Window::default() }.is_slow());
        assert!(!Window::default().is_slow());
    }

    #[test]
    fn a_slow_card_gives_up_one_thing_after_another() {
        let mut care = Care::default();
        let mut next = |can: Can| {
            assert_eq!([care.judge(&slow(), can), care.judge(&slow(), can)], [None, None]);
            (care.judge(&slow(), can), care.down)
        };
        let all = Can { precise: true, rate: true, sharper: true };
        assert_eq!(next(all), (Some(Change::PreciseOff), 0));
        assert_eq!(next(Can { precise: false, ..all }), (Some(Change::RateDown), 1));
        assert_eq!(next(Can { sharper: true, ..Can::default() }), (Some(Change::SharperDown), 1));
        assert_eq!(next(Can::default()), (Some(Change::Stop), 1));
    }

    #[test]
    fn one_good_window_starts_the_count_anew() {
        let mut care = Care::default();
        let can = Can { rate: true, ..Can::default() };
        for _ in 0..10 {
            assert_eq!(care.judge(&slow(), can), None);
            assert_eq!(care.judge(&slow(), can), None);
            assert_eq!(care.judge(&clean(), can), None);
        }
    }

    #[test]
    fn the_rate_comes_back_after_half_a_minute() {
        let mut care = Care { down: 2, ..Care::default() };
        for _ in 0..2 {
            for _ in 1..CLEAN_WINDOWS {
                assert_eq!(care.judge(&clean(), Can::default()), None);
            }
            assert_eq!(care.judge(&clean(), Can::default()), Some(Change::RateUp));
        }
        assert_eq!(care.down, 0);
        for _ in 0..40 {
            assert_eq!(care.judge(&clean(), Can::default()), None);
        }
    }

    #[test]
    fn precise_motion_is_tried_again_less_and_less_often() {
        let mut rest = Rest::default();
        assert!(rest.over(0.));
        rest.start(0.);
        assert!(!rest.over(299.) && rest.over(300.));
        rest.start(300.);
        assert!(!rest.over(899.) && rest.over(900.));
        for _ in 0..20 {
            rest.start(0.);
        }
        assert!(!rest.over(7199.) && rest.over(7200.));
    }

    #[test]
    fn the_memory_guess_lies_above_what_was_measured() {
        let mb = |size, pictures| card_room(size, pictures) / 1048576;
        assert!((458..560).contains(&mb((1920, 1080), 19)), "{}", mb((1920, 1080), 19));
        assert!((221..320).contains(&mb((1280, 720), 19)), "{}", mb((1280, 720), 19));
        assert!(mb((3840, 2160), 19) > 1400);
    }

    #[test]
    fn precise_motion_is_for_large_pictures() {
        assert!(wants_precise((1920, 1080)) && wants_precise((1920, 800)));
        assert!(!wants_precise((1280, 720)) && !wants_precise((960, 720)));
    }

    #[test]
    fn texts_name_real_numbers() {
        assert_eq!(hint(Rate::Auto, 120., ANIME, None), "120 fps, the best fit for this screen.");
        assert_eq!(hint(Rate::Auto, 120., ANIME, Some(60.)), concat!("60 fps for now, so ", here!(), " keeps up."));
        assert_eq!(hint(Rate::Lowest, 240., ANIME, None), "48 fps, 2× the episode's frame rate.");
        assert_eq!(hint(Rate::Highest, 60., ANIME, None), "60 fps, 2.5× the episode's frame rate.");
    }

    #[test]
    fn choices_with_the_same_number_are_one() {
        let labels = |screen| choices(screen, ANIME).into_iter().map(|(_, label)| label).collect::<Vec<_>>();
        assert_eq!(labels(240.), ["Auto", "48", "60", "120"]);
        assert_eq!(labels(120.), ["Auto", "60", "120"]);
        assert_eq!(labels(60.), ["Auto", "60"]);
        assert_eq!(chosen(Rate::Lowest, 60., ANIME), Rate::Highest);
        assert_eq!(chosen(Rate::Lowest, 120., ANIME), Rate::Middle);
        assert_eq!(chosen(Rate::Lowest, 240., ANIME), Rate::Lowest);
        assert_eq!(chosen(Rate::Auto, 60., ANIME), Rate::Auto);
    }

    #[test]
    fn this_pc_can_overrule_the_shared_setting() {
        assert!(Here::Auto.runs(true) && !Here::Auto.runs(false));
        assert!(Here::On.runs(false) && !Here::Off.runs(true));
    }
}
