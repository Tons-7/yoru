use crate::look::Class;
use crate::parts::Space;
use crate::parts::stage::Room;

const BESIDE: f32 = 24.;
const LINE: f32 = 20.;
const VERY_LOW: f32 = 440.;
const LIFT: f32 = 58.;
const WIDER: f32 = 1.2;
const TOO_NARROW: f32 = 320.;
const LINES_UNDER: usize = 3;
pub const FACTS: f32 = 24.;
pub const FACTS_APART: f32 = 4.;

fn low(space: Space) -> bool {
    space.class <= Class::M && space.height < VERY_LOW
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Plan {
    pub cover: (f32, f32),
    pub top: f32,
    pub left: f32,
    pub free: f32,
    pub title_width: f32,
    pub title: (f32, f32),
    pub lines: usize,
    pub about_width: f32,
    pub buttons_left: f32,
    pub under: bool,
    tall: f32,
    most: usize,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Told {
    pub title_lines: usize,
    pub others: bool,
    pub genres: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Fits {
    pub genres: bool,
    pub synopsis: usize,
    pub facts: usize,
}

fn beside(space: Space) -> f32 {
    let cover = if low(space) { 94. } else { 120. };
    (space.content - cover - BESIDE).max(0.)
}

pub fn under(space: Space) -> bool {
    beside(space) < TOO_NARROW
}

pub fn room(space: Space) -> Room {
    let mut room = Room::show(space);
    if low(space) {
        room.height -= LIFT;
        room.buttons -= LIFT;
        room.after -= LIFT;
        room.floor -= LIFT;
    }
    room.after = room.after.max(room.buttons + 48. + 8.);
    room
}

impl Plan {
    pub fn new(space: Space, room: Room) -> Self {
        let small = space.class <= Class::M;
        let (cover, title, most) = match space.class {
            _ if low(space) => ((94., 141.), (28., 34.), 1),
            Class::S | Class::M => ((120., 180.), (28., 34.), 1),
            Class::L if space.page < 1500. => ((168., 252.), (36., 42.), 2),
            Class::L => ((184., 276.), (36., 42.), 2),
            Class::XL => ((232., 348.), (52., 58.), 3),
        };
        let bottom = if small { room.buttons - 12. } else { room.buttons + 48. };
        let left = space.left() + cover.0 + BESIDE;
        let free = (space.content - cover.0 - BESIDE).max(0.);
        let top = bottom - cover.1;
        let under = under(space);
        let beside = free.min(match space.class {
            Class::XL => 720.,
            Class::L => 600.,
            _ => room.words,
        });
        Self {
            cover,
            top,
            left,
            free,
            title_width: room.words.min(free),
            title,
            lines: 2,
            about_width: if under { space.content } else { beside },
            buttons_left: if small { space.left() } else { left },
            under,
            tall: room.buttons - 12. - top,
            most,
        }
    }

    pub fn wider(self) -> Self {
        Self { title_width: (self.title_width * WIDER).min(self.free), ..self }
    }

    pub fn long(self) -> Self {
        let title = match self.title.0 {
            size if size > 50. => (36., 42.),
            size if size > 30. => (28., 34.),
            _ => (22., 28.),
        };
        Self { title, lines: 3, ..self }
    }

    pub fn fits(&self, told: Told) -> Fits {
        let title = self.title.1 * told.title_lines.clamp(1, self.lines) as f32;
        let others = if told.others { 20. } else { 0. };
        let facts = 8. + if self.under { 2. * FACTS + FACTS_APART } else { FACTS };
        let used = title + others + facts;
        let genres = told.genres && told.title_lines < 2 && used + 28. <= self.tall;
        let left = self.tall - used - if genres { 28. } else { 0. };
        if self.under {
            let more = (left / (FACTS + FACTS_APART)).floor();
            return Fits { genres, synopsis: LINES_UNDER, facts: (2. + more).clamp(1., 3.) as usize };
        }
        let synopsis = (((left - 8.) / LINE).floor().max(0.) as usize).min(self.most);
        Fits { genres, synopsis, facts: 1 }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plan(width: f32, height: f32) -> Plan {
        let space = Space::new(width, height);
        Plan::new(space, Room::show(space))
    }

    #[test]
    fn the_cover_and_the_buttons_stand_as_designed() {
        for (width, height, top, cover, left) in [
            (900., 700., 76., (120., 180.), 104.),
            (1360., 860., 88., (168., 252.), 312.),
            (1707., 1067., 88., (184., 276.), 328.),
            (2560., 1440., 96., (232., 348.), 400.),
        ] {
            let plan = plan(width, height);
            assert_eq!((plan.top, plan.cover, plan.buttons_left), (top, cover, left), "{width}");
        }
    }

    #[test]
    fn a_long_title_pushes_out_the_genres_first() {
        let told = Told { title_lines: 1, others: true, genres: true };
        for (width, height, lines) in [(900., 700., 1), (1360., 860., 2), (1707., 1067., 2), (2560., 1440., 3)] {
            let plan = plan(width, height);
            assert_eq!(plan.fits(told), Fits { genres: true, synopsis: lines, facts: 1 }, "{width}");
            let long = plan.fits(Told { title_lines: 2, ..told });
            assert!(!long.genres && long.synopsis >= 1 && long.synopsis <= lines, "{width}: {long:?}");
        }
    }

    #[test]
    fn a_very_long_title_gets_smaller_and_a_third_line() {
        let told = Told { title_lines: 3, others: true, genres: true };
        for (width, height) in [(900., 700.), (1360., 860.), (1707., 1067.), (2560., 1440.)] {
            let (usual, long) = (plan(width, height), plan(width, height).long());
            assert!(long.title.0 < usual.title.0 && long.lines == 3, "{width}");
            let fits = long.fits(told);
            assert!(!fits.genres && fits.synopsis >= 1, "{width}: {fits:?}");
        }
    }

    #[test]
    fn the_words_start_below_the_bar_and_end_above_the_buttons_in_every_window() {
        for width in [507., 760., 900., 1360., 1707., 2560.] {
            for height in [347., 520., 573., 860., 1440.] {
                let space = Space::new(width, height);
                let room = room(space);
                for plan in [Plan::new(space, room), Plan::new(space, room).long()] {
                    assert!(plan.top >= crate::parts::BAR + 8., "{width} x {height}");
                    let words = plan.title.1 * plan.lines as f32 + 20. + 32.;
                    assert!(plan.top + words <= room.buttons, "{width} x {height}");
                }
            }
        }
        let smallest = room(Space::new(507., 347.));
        assert!(smallest.buttons + 48. <= 347. - crate::parts::DOCK_ROOM);
    }

    #[test]
    fn on_a_phone_the_story_stands_under_the_buttons() {
        let phone = plan(393., 805.);
        assert!(phone.under && phone.about_width > phone.title_width + 100.);
        assert_eq!(phone.fits(Told { title_lines: 2, others: true, genres: true }).synopsis, LINES_UNDER);
        for title_lines in 1..=3 {
            let plan = if title_lines > 2 { phone.long() } else { phone };
            let fits = plan.fits(Told { title_lines, others: true, genres: true });
            let facts = fits.facts as f32 * (FACTS + FACTS_APART) - FACTS_APART;
            let words = plan.title.1 * title_lines as f32 + 20. + 8. + facts + if fits.genres { 28. } else { 0. };
            assert!(fits.facts >= 2 && words <= phone.tall, "{title_lines}: {fits:?}");
        }
        assert!(!plan(873., 393.).under && !plan(900., 700.).under && !plan(1707., 1067.).under);
    }

    #[test]
    fn the_text_stays_inside_a_narrow_window() {
        let plan = plan(760., 520.);
        assert!(plan.left + plan.title_width <= 760. - 20.);
        assert!(plan.title_width <= plan.free && plan.left + plan.free <= 760. - 20.);
        assert!(plan.about_width <= Room::show(Space::new(760., 520.)).words);
    }
}
