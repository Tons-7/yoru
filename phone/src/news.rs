const OFF: i64 = 1_500;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct News {
    pub open: bool,
    pub playing: bool,
    pub waiting: bool,
    pub at: i64,
    pub length: i64,
    pub title: String,
}

#[derive(Debug, Default)]
pub struct Told {
    last: News,
    when: i64,
}

impl Told {
    pub fn worth(&mut self, news: &News, now: i64) -> bool {
        let last = &self.last;
        let passed = if last.playing && !last.waiting { now - self.when } else { 0 };
        let same = News { at: last.at, ..news.clone() } == *last;
        if same && (news.at - last.at - passed).abs() <= OFF {
            return false;
        }
        (self.last, self.when) = (news.clone(), now);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn playing(at: i64) -> News {
        News { open: true, playing: true, at, length: 1_440_000, ..News::default() }
    }

    #[test]
    fn a_film_that_just_goes_on_is_no_news() {
        let mut told = Told::default();
        assert!(told.worth(&playing(0), 0));
        assert!(!told.worth(&playing(1_000), 1_000) && !told.worth(&playing(60_900), 60_000));
    }

    #[test]
    fn a_pause_a_seek_and_the_end_are_news() {
        let mut told = Told::default();
        told.worth(&playing(0), 0);
        assert!(told.worth(&playing(300_000), 1_000));
        let paused = News { playing: false, ..playing(301_000) };
        assert!(told.worth(&paused, 2_000) && !told.worth(&paused, 900_000));
        assert!(told.worth(&News::default(), 901_000) && !told.worth(&News::default(), 902_000));
    }

    #[test]
    fn nothing_open_is_no_news_at_the_start() {
        assert!(!Told::default().worth(&News::default(), 5_000));
    }
}
