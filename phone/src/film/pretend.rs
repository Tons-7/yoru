use std::time::Instant;

use super::State;

const LENGTH: f64 = 24. * 60.;
const LOADING: f64 = 0.6;
const JUMPING: f64 = 0.25;

pub struct Pretend {
    title: String,
    from: f64,
    since: Instant,
    ready_in: f64,
    playing: bool,
}

fn name_of(source: &str) -> String {
    let name = source.rsplit(['/', '\\']).next().unwrap_or(source);
    name.rsplit_once('.').map_or(name, |(name, _)| name).to_string()
}

impl Pretend {
    pub fn open(source: &str, now: Instant) -> Self {
        Self { title: name_of(source), from: 0., since: now, ready_in: LOADING, playing: true }
    }

    fn passed(&self, now: Instant) -> f64 {
        now.saturating_duration_since(self.since).as_secs_f64()
    }

    fn at(&self, now: Instant) -> f64 {
        let ran = if self.playing { (self.passed(now) - self.ready_in).max(0.) } else { 0. };
        (self.from + ran).min(LENGTH)
    }

    fn restart(&mut self, from: f64, ready_in: f64, now: Instant) {
        (self.from, self.since, self.ready_in) = (from.clamp(0., LENGTH), now, ready_in);
    }

    pub fn play(&mut self, on: bool, now: Instant) {
        let at = self.at(now);
        let left = (self.ready_in - self.passed(now)).max(0.);
        let over = at >= LENGTH;
        self.restart(if on && over { 0. } else { at }, left, now);
        self.playing = on;
    }

    pub fn seek(&mut self, ms: i64, now: Instant) {
        self.restart(ms as f64 / 1000., JUMPING, now);
    }

    pub fn state(&self, now: Instant) -> State {
        let at = self.at(now);
        State {
            open: true,
            playing: self.playing && at < LENGTH,
            waiting: self.passed(now) < self.ready_in,
            at_ms: (at * 1000.) as i64,
            length_ms: (LENGTH * 1000.) as i64,
            title: self.title.clone(),
            ..State::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn it_plays_pauses_and_jumps_like_a_film() {
        let start = Instant::now();
        let after = |seconds: f64| start + Duration::from_secs_f64(seconds);
        let mut film = Pretend::open("/sdcard/Show - 01.mkv", start);
        assert_eq!(film.state(start).title, "Show - 01");
        assert!(film.state(start).waiting && film.state(start).playing);
        assert_eq!(film.state(after(10.6)).at_ms, 10_000);
        film.play(false, after(10.6));
        assert_eq!(film.state(after(50.)).at_ms, 10_000);
        assert!(!film.state(after(50.)).playing);
        film.seek(60_000, after(50.));
        assert!(film.state(after(50.1)).waiting && !film.state(after(50.3)).waiting);
        assert_eq!(film.state(after(80.)).at_ms, 60_000);
        film.play(true, after(80.));
        assert_eq!(film.state(after(85.)).at_ms, 65_000);
        film.seek(i64::MAX, after(85.));
        assert_eq!(film.state(after(86.)).at_ms, 1_440_000);
        assert!(!film.state(after(86.)).playing);
        film.play(true, after(87.));
        assert_eq!(film.state(after(90.)).at_ms, 3_000);
        film.seek(-5, after(90.));
        assert_eq!(film.state(after(90.)).at_ms, 0);
    }
}
