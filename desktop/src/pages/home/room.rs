use crate::look::Class;
use crate::parts::stage::{Kind, Room};
use crate::parts::{BAR, Space};

const UNDER_BAR: f32 = 4.;
const UNDER_EDIT: f32 = 28.;
const BESIDE_EDIT: f32 = 640.;
const BESIDE_TURNS: f32 = 612.;
const VERY_LOW: f32 = 440.;
const TURNS: f32 = 56.;
const SHAPE: f32 = 16. / 9.;

pub fn title_lines(space: Space) -> usize {
    if space.height < VERY_LOW { 1 } else { 2 }
}

fn words_tall(space: Space) -> f32 {
    let lines = title_lines(space) as f32;
    match space.class {
        Class::S | Class::M if lines < 2. => 116.,
        Class::S | Class::M => 144.,
        Class::L => 80. + 48. * lines,
        Class::XL => 88. + 68. * lines,
    }
}

fn words_from(space: Space) -> f32 {
    BAR + if space.content < BESIDE_EDIT { UNDER_EDIT } else { UNDER_BAR }
}

pub fn turns_under(space: Space) -> bool {
    space.content < BESIDE_TURNS
}

pub fn turns_top(space: Space, room: Room) -> f32 {
    room.buttons + if turns_under(space) { TURNS } else { 2. }
}

pub fn of(space: Space) -> Room {
    let mut room = Room::home(space);
    let more = (words_from(space) + words_tall(space) - room.buttons).max(0.);
    room.height += more;
    room.buttons += more;
    room.floor += more;
    room.after += more + if turns_under(space) { TURNS } else { 0. };
    room
}

pub fn faded(room: Room, kind: Option<Kind>) -> Room {
    let start = room.width - room.height * SHAPE;
    let fades = matches!(kind, Some(Kind::Key | Kind::Banner)) && room.class != Class::S;
    if fades && start > room.text_right { room.text_to(start) } else { room }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_words_start_below_the_bar_in_every_window() {
        for width in [507., 700., 760., 827., 907., 1200., 1360., 1707., 2100., 2560.] {
            for height in [347., 439., 440., 520., 573., 600., 640., 700., 860., 1067., 1440.] {
                let space = Space::new(width, height);
                let room = of(space);
                assert!(room.buttons - words_tall(space) >= words_from(space), "{width} x {height}");
                assert!(room.after >= room.buttons + 48. && room.height >= room.buttons + 48., "{width} x {height}");
            }
        }
    }

    #[test]
    fn the_usual_windows_keep_their_banner() {
        for (width, height) in [(900., 700.), (1360., 860.), (1707., 1067.), (2560., 1440.)] {
            let space = Space::new(width, height);
            assert_eq!(of(space), Room::home(space), "{width} x {height}");
        }
    }

    #[test]
    fn the_smallest_window_shows_its_main_button_above_the_dock() {
        let room = of(Space::new(507., 347.));
        assert!(room.buttons + 48. <= 347. - crate::parts::DOCK_ROOM);
    }

    #[test]
    fn the_tint_starts_with_the_picture_in_a_very_wide_window() {
        let wide = of(Space::new(2560., 1440.));
        let faded_wide = faded(wide, Some(Kind::Key));
        assert!((faded_wide.text_right - (wide.width - wide.height * SHAPE)).abs() < 0.1);
        assert_eq!(faded(wide, Some(Kind::Cover)), wide);
        let usual = of(Space::new(1360., 860.));
        assert_eq!(faded(usual, Some(Kind::Key)), usual);
    }
}
