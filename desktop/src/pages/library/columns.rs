use crate::rules::library::{DEFAULT_SORT, sorts_upward};

pub const GAP: f32 = 12.;
const TITLE_LEAST: f32 = 240.;
const WIDEST: f32 = 480.;
const STEP: f32 = 24.;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Col {
    Title,
    Progress,
    Score,
    Status,
    Watched,
    Format,
    Season,
    Year,
    Added,
    Genres,
    Pc,
}

struct About {
    col: Col,
    key: &'static str,
    name: &'static str,
    sort: &'static str,
    width: f32,
    least: f32,
}

const fn about(col: Col, key: &'static str, name: &'static str, sort: &'static str, width: f32, least: f32) -> About {
    About { col, key, name, sort, width, least }
}

const ALL: [About; 11] = [
    about(Col::Title, "title", "Title", "title", 0., TITLE_LEAST),
    about(Col::Progress, "progress", "Progress", "progress", 224., 200.),
    about(Col::Score, "score", "Score", "score", 72., 64.),
    about(Col::Status, "status", "Status", "status", 128., 96.),
    about(Col::Watched, "watched", "Last watched", DEFAULT_SORT, 120., 96.),
    about(Col::Format, "format", "Format", "format", 88., 72.),
    about(Col::Season, "season", "Season", "season", 88., 80.),
    about(Col::Year, "year", "Year", "year", 64., 60.),
    about(Col::Added, "added", "Added", "added", 112., 88.),
    about(Col::Genres, "genres", "Genres", "genres", 200., 96.),
    about(Col::Pc, "pc", "On the PC", "pc", 96., 88.),
];

const USUAL: [Col; 4] = [Col::Progress, Col::Score, Col::Status, Col::Watched];
const WIDE: [Col; 6] = [Col::Progress, Col::Score, Col::Status, Col::Watched, Col::Format, Col::Season];
const NARROW: [Col; 2] = [Col::Progress, Col::Score];

impl Col {
    fn about(self) -> &'static About {
        ALL.iter().find(|own| own.col == self).unwrap_or(&ALL[0])
    }

    pub fn key(self) -> &'static str {
        self.about().key
    }

    pub fn name(self) -> &'static str {
        if self == Self::Pc { crate::here::on_the_pc() } else { self.about().name }
    }

    pub fn sort(self) -> &'static str {
        self.about().sort
    }

    pub fn upward(self, back: bool) -> bool {
        let up = sorts_upward(self.sort()) || matches!(self, Self::Format | Self::Genres);
        up != back
    }

    pub fn needs_extras(self) -> bool {
        matches!(self, Self::Season | Self::Added | Self::Genres | Self::Pc)
    }

    pub fn others() -> impl Iterator<Item = Self> {
        ALL.iter().skip(1).map(|own| own.col)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Columns(pub Vec<(Col, f32)>);

impl Default for Columns {
    fn default() -> Self {
        Self(USUAL.into_iter().map(|col| (col, col.about().width)).collect())
    }
}

impl Columns {
    pub fn read(text: &str) -> Self {
        let mut own: Vec<(Col, f32)> = Vec::new();
        for part in text.split(',') {
            let (key, width) = part.split_once(':').unwrap_or((part, ""));
            let Some(col) = Col::others().find(|col| col.key() == key) else { continue };
            if own.iter().any(|(there, _)| *there == col) {
                continue;
            }
            let width = width.parse().ok().filter(|width: &f32| width.is_finite());
            own.push((col, width.unwrap_or(col.about().width).clamp(col.about().least, WIDEST)));
        }
        if text.is_empty() { Self::default() } else { Self(own) }
    }

    pub fn wide() -> Self {
        Self(WIDE.into_iter().map(|col| (col, col.about().width)).collect())
    }

    pub fn write(&self) -> String {
        let parts: Vec<String> = self.0.iter().map(|(col, width)| format!("{}:{}", col.key(), width.round())).collect();
        if parts.is_empty() { "none".into() } else { parts.join(",") }
    }

    pub fn has(&self, col: Col) -> bool {
        self.0.iter().any(|(own, _)| *own == col)
    }

    pub fn width(&self, col: Col) -> f32 {
        self.0.iter().find(|(own, _)| *own == col).map_or(col.about().width, |(_, width)| *width)
    }

    pub fn turn(&mut self, col: Col) {
        if self.has(col) {
            self.0.retain(|(own, _)| *own != col);
        } else if col != Col::Title {
            self.0.push((col, col.about().width));
        }
    }

    pub fn size(&mut self, col: Col, width: f32) {
        if let Some(own) = self.0.iter_mut().find(|(own, _)| *own == col) {
            own.1 = width.clamp(col.about().least, WIDEST).round();
        }
    }

    pub fn grow(&mut self, col: Col, by: f32) {
        self.size(col, self.width(col) + by * STEP);
    }

    pub fn shift(&mut self, col: Col, by: isize) {
        let Some(at) = self.0.iter().position(|(own, _)| *own == col) else { return };
        if let Some(to) = at.checked_add_signed(by).filter(|to| *to < self.0.len()) {
            self.0.swap(at, to);
        }
    }

    pub fn lands_after(&self, col: Col, at: Col) -> bool {
        let place = |col| self.0.iter().position(|(own, _)| *own == col);
        at == Col::Title || place(col) < place(at)
    }

    pub fn put(&mut self, col: Col, at: Col) {
        let place = |all: &Self, col| all.0.iter().position(|(own, _)| *own == col);
        let Some(from) = place(self, col) else { return };
        let moved = self.0.remove(from);
        let to = match place(self, at) {
            _ if at == Col::Title => 0,
            Some(to) if to >= from => to + 1,
            Some(to) => to,
            None => from,
        };
        self.0.insert(to.min(self.0.len()), moved);
    }

    pub fn fit(&self, room: f32, narrow: bool) -> Vec<(Col, f32)> {
        let mut shown: Vec<_> = self.0.iter().copied().filter(|(col, _)| !narrow || NARROW.contains(col)).collect();
        while !shown.is_empty() {
            let taken: f32 = shown.iter().map(|(_, width)| width + GAP).sum();
            if room - taken >= TITLE_LEAST {
                break;
            }
            shown.pop();
        }
        shown
    }

    pub fn needs_extras(&self) -> bool {
        self.0.iter().any(|(col, _)| col.needs_extras())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(columns: &Columns) -> Vec<&'static str> {
        columns.0.iter().map(|(col, _)| col.key()).collect()
    }

    #[test]
    fn what_was_kept_is_read_again() {
        let mut own = Columns::default();
        assert_eq!((Columns::read(&own.write()), Columns::read("")), (own.clone(), Columns::default()));
        assert_eq!(names(&Columns::wide())[4..], ["format", "season"]);
        own.turn(Col::Genres);
        own.turn(Col::Status);
        own.size(Col::Progress, 9000.);
        assert_eq!(own.write(), "progress:480,score:72,watched:120,genres:200");
        assert_eq!(Columns::read(&own.write()), own);
    }

    #[test]
    fn nonsense_is_left_out_and_an_empty_choice_stays_empty() {
        assert_eq!(names(&Columns::read("title:9,foo:2,year:NaN,year:80")), ["year"]);
        assert_eq!(Columns::read("score:1").width(Col::Score), 64.);
        let none = Columns(Vec::new());
        assert_eq!(Columns::read(&none.write()), none);
    }

    #[test]
    fn columns_move_by_dropping_and_by_steps() {
        let mut own = Columns::default();
        own.put(Col::Watched, Col::Progress);
        assert_eq!(names(&own), ["watched", "progress", "score", "status"]);
        own.put(Col::Watched, Col::Score);
        assert_eq!(names(&own), ["progress", "score", "watched", "status"]);
        own.put(Col::Status, Col::Title);
        own.shift(Col::Progress, 1);
        own.shift(Col::Status, -1);
        assert_eq!(names(&own), ["status", "score", "progress", "watched"]);
    }

    #[test]
    fn the_title_always_keeps_room() {
        let own = Columns::default();
        let shown = |room, narrow| own.fit(room, narrow).into_iter().map(|(col, _)| col.key()).collect::<Vec<_>>();
        assert_eq!(shown(1200., false), ["progress", "score", "status", "watched"]);
        assert_eq!(shown(690., false), ["progress", "score"]);
        assert_eq!(shown(1200., true), ["progress", "score"]);
        assert!(shown(200., false).is_empty());
    }

    #[test]
    fn arrows_tell_which_way_a_column_runs() {
        assert!(Col::Title.upward(false) && !Col::Title.upward(true));
        assert!(!Col::Score.upward(false) && Col::Score.upward(true));
    }
}
