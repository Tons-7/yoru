use super::choose::says;
use super::titles::Style;

const WHITE: u32 = 0xffffff00;
const YELLOW: u32 = 0xffff0000;
const BLACK: u32 = 0x00000000;
const SHADE: u32 = 0x00000060;
const OUTLINED: i32 = 1;
const BOXED: i32 = 3;
const MOST_COVERED: f64 = 0.5;

const TYPESET: &[&str] = &["sign", "song", "kara", "logo", "note", "insert"];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Look {
    #[default]
    AsMade,
    Outlined,
    Yellow,
    Box,
    YellowBox,
}

impl Look {
    pub const ALL: [Self; 5] = [Self::AsMade, Self::Outlined, Self::Yellow, Self::Box, Self::YellowBox];

    pub fn parse(saved: &str) -> Self {
        Self::ALL.into_iter().find(|look| look.saved() == saved).unwrap_or_default()
    }

    pub fn saved(self) -> &'static str {
        match self {
            Self::AsMade => "",
            Self::Outlined => "outline",
            Self::Yellow => "yellow",
            Self::Box => "box",
            Self::YellowBox => "yellow-box",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::AsMade => "As made",
            Self::Outlined => "White, outlined",
            Self::Yellow => "Yellow, outlined",
            Self::Box => "White on a box",
            Self::YellowBox => "Yellow on a box",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Wish {
    pub look: Look,
    pub scale: f64,
    pub raised: bool,
    pub covered: f64,
}

impl Default for Wish {
    fn default() -> Self {
        Self { look: Look::AsMade, scale: 1., raised: false, covered: 0. }
    }
}

fn typeset(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    TYPESET.iter().any(|part| name.contains(part))
        || name.match_indices("title").any(|(at, _)| !name[..at].ends_with('b'))
        || says(&name, &["op", "ed"])
}

fn changed(made: &Style, wish: &Wish, rise: f64) -> Style {
    let em = made.size * wish.scale;
    let mut style = Style { size: em, ..made.clone() };
    if made.alignment <= 3 {
        let raise = if wish.raised { em * 2. } else { 0. };
        style.margin_v = (f64::from(made.margin_v) + raise + rise) as i32;
    }
    match wish.look {
        Look::AsMade => return style,
        Look::Outlined | Look::Yellow => {
            style.outline_color = BLACK;
            style.border = OUTLINED;
            style.outline = em * 0.07;
            style.shadow = em * 0.03;
        }
        Look::Box | Look::YellowBox => {
            style.outline_color = SHADE;
            style.border = BOXED;
            style.outline = em * 0.12;
            style.shadow = 0.;
        }
    }
    style.color = if matches!(wish.look, Look::Yellow | Look::YellowBox) { YELLOW } else { WHITE };
    style.back_color = SHADE;
    style
}

pub fn restyle(made: &[Style], wish: &Wish, script_height: f64) -> Vec<Style> {
    let rise = (wish.covered.clamp(0., MOST_COVERED) * script_height).round().max(0.);
    let look = |style: &Style| if typeset(&style.name) { style.clone() } else { changed(style, wish, rise) };
    made.iter().map(look).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const PLAIN: Wish = Wish { look: Look::AsMade, scale: 1., raised: false, covered: 0. };

    fn style(name: &str) -> Style {
        Style {
            name: name.into(),
            size: 50.,
            color: 0x11223344,
            outline_color: 0x55667788,
            back_color: 0x99aabbcc,
            border: 1,
            outline: 2.,
            shadow: 1.,
            margin_v: 40,
            alignment: 2,
        }
    }

    fn only(made: Style, wish: &Wish) -> Style {
        restyle(&[made], wish, 720.).remove(0)
    }

    fn kept(name: &str, wish: &Wish) -> bool {
        let (made, now) = (style(name), only(style(name), wish));
        (now.color, now.outline_color, now.back_color) == (made.color, made.outline_color, made.back_color)
            && now.size == made.size
            && (now.border, now.outline, now.shadow, now.margin_v, now.alignment) == (1, 2., 1., 40, 2)
    }

    #[test]
    fn saved_values_come_back() {
        for look in Look::ALL {
            assert_eq!(Look::parse(look.saved()), look);
        }
        assert_eq!(Look::parse("neon"), Look::AsMade);
        assert_eq!(Look::parse("yellow-box").label(), "Yellow on a box");
    }

    #[test]
    fn as_made_changes_nothing() {
        assert!(kept("Default", &Wish::default()));
    }

    #[test]
    fn everything_follows_the_wished_size() {
        let outlined = only(style("Default"), &Wish { look: Look::Yellow, scale: 2., ..PLAIN });
        assert_eq!((outlined.size, outlined.border), (100., OUTLINED));
        assert_eq!((outlined.color, outlined.outline_color, outlined.back_color), (YELLOW, BLACK, SHADE));
        assert!((outlined.outline - 7.).abs() < 1e-9 && (outlined.shadow - 3.).abs() < 1e-9);
        let boxed = only(style("Default"), &Wish { look: Look::Box, ..PLAIN });
        assert_eq!((boxed.color, boxed.outline_color, boxed.back_color), (WHITE, SHADE, SHADE));
        assert_eq!((boxed.border, boxed.outline, boxed.shadow), (BOXED, 6., 0.));
    }

    #[test]
    fn only_lines_at_the_bottom_move() {
        let up = Wish { scale: 1.5, raised: true, covered: 0.125, ..PLAIN };
        assert_eq!(only(style("Default"), &up).margin_v, 40 + 150 + 90);
        for alignment in 4..=9 {
            assert_eq!(only(Style { alignment, ..style("Default") }, &up).margin_v, 40);
        }
        assert_eq!(only(style("Default"), &Wish { covered: 3., ..PLAIN }).margin_v, 40 + 360);
    }

    #[test]
    fn signs_and_songs_stay_as_made() {
        let wish = Wish { look: Look::YellowBox, scale: 1.5, raised: true, covered: 0.2 };
        for name in ["Signs", "OP Romaji", "ED-English", "op", "Karaoke", "Episode Title", "TITLE", "Subtitle Title"] {
            assert!(kept(name, &wish), "{name}");
        }
        for name in ["Default", "Subtitle", "SUBTITLES", "Editorial", "OP1", "OP_Romaji", "Red", "主題歌", ""] {
            assert!(!kept(name, &wish), "{name}");
        }
    }

    #[test]
    fn odd_numbers_from_a_file_do_not_break_it() {
        let wish = Wish { look: Look::Box, scale: 1.5, raised: true, covered: 0.2 };
        for size in [f64::NAN, f64::INFINITY, -1e300, 1e300] {
            only(Style { size, margin_v: i32::MAX, ..style("Default") }, &wish);
        }
        assert!(restyle(&[], &wish, -5.).is_empty());
    }
}
