use std::rc::Rc;
use std::sync::OnceLock;

use gpui::{App, BoxShadow, FontFallbacks, FontWeight, Global, Hsla, Rems, Rgba, Styled, hsla, point, px, rems, rgb};
use gpui_kit::component::{Theme as Kit, ThemeConfig, ThemeMode};

use crate::rules::theme::{Colour, FILLER, LINE, Palette, RECAP, Theme, Wallpaper};

pub const TEXT: &str = "Inter";
pub const TITLE: &str = "Outfit Thin";
pub const TEXT_MORE: [&str; 2] = ["InterLatinExt", "InterCyrillic"];
pub const TITLE_MORE: [&str; 3] = ["OutfitLatinExt", "InterLatinExt", "InterCyrillic"];
const JAPANESE: &str = "Noto Sans CJK JP";

fn more_letters(title: bool) -> FontFallbacks {
    static MORE: [OnceLock<FontFallbacks>; 2] = [OnceLock::new(), OnceLock::new()];
    let names: &[&str] = if title { &TITLE_MORE } else { &TEXT_MORE };
    MORE[usize::from(title)]
        .get_or_init(|| {
            let japanese = cfg!(target_os = "linux").then_some(JAPANESE);
            FontFallbacks::from_fonts(names.iter().copied().chain(japanese).map(String::from).collect())
        })
        .clone()
}

pub fn u(size: f32) -> Rems {
    rems(size / 16.)
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Taste {
    pub theme: Theme,
    pub accent: Option<Colour>,
    pub pure_black: bool,
    pub strong: bool,
    pub system: Option<System>,
    pub wallpaper: Option<Wallpaper>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct System {
    pub window: Colour,
    pub window_text: Colour,
    pub button: Colour,
    pub button_text: Colour,
    pub chosen: Colour,
    pub chosen_text: Colour,
    pub link: Colour,
    pub off: Colour,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Look {
    pub page: Hsla,
    pub float: Hsla,
    pub card: Hsla,
    pub hover_row: Hsla,
    pub control: Hsla,
    pub control_hover: Hsla,
    pub control_text: Hsla,
    pub edge: Hsla,
    pub line: Hsla,
    pub text: Hsla,
    pub body: Hsla,
    pub muted: Hsla,
    pub quiet: Hsla,
    pub accent: Hsla,
    pub accent_hover: Hsla,
    pub accent_press: Hsla,
    pub on_accent: Hsla,
    pub accent_text: Hsla,
    pub tint: Hsla,
    pub tint_strong: Hsla,
    pub on_tint: Hsla,
    pub good: Hsla,
    pub good_mark: Hsla,
    pub wait: Hsla,
    pub wait_mark: Hsla,
    pub bad: Hsla,
    pub bad_mark: Hsla,
    pub bad_fill: Hsla,
    pub on_bad: Hsla,
    pub air: Hsla,
    pub air_mark: Hsla,
    pub filler: Hsla,
    pub recap: Hsla,
    pub glow: [Hsla; 2],
    pub ring: f32,
    pub outline: f32,
    pub plain: bool,
}

impl Global for Look {}

pub fn of(cx: &App) -> &Look {
    cx.global::<Look>()
}

impl From<Colour> for Hsla {
    fn from(colour: Colour) -> Self {
        let part = |value: u8| f32::from(value) / 255.;
        Rgba { r: part(colour.r), g: part(colour.g), b: part(colour.b), a: colour.a }.into()
    }
}

fn over(top: Hsla, under: Hsla) -> Hsla {
    under.blend(top)
}

impl Look {
    pub fn new(taste: Taste) -> Self {
        match taste.system {
            Some(system) => Self::system(system),
            None => Self::ours(taste),
        }
    }

    fn ours(taste: Taste) -> Self {
        let palette = match taste.wallpaper.filter(|_| taste.theme == Theme::Wallpaper) {
            Some(wallpaper) => Palette::matched(&wallpaper, taste.pure_black, taste.strong),
            None => Palette::of(taste.theme, taste.accent, taste.pure_black, taste.strong),
        };
        let accent = Hsla::from(palette.accent_500);
        Self {
            page: palette.base_950.into(),
            float: palette.base_900.into(),
            card: palette.base_850.into(),
            hover_row: palette.base_800.into(),
            control: palette.base_750.into(),
            control_hover: palette.base_700.into(),
            control_text: palette.base_100.into(),
            edge: palette.base_600.into(),
            line: if taste.strong { hsla(0., 0., 1., 0.24) } else { LINE.into() },
            text: palette.base_100.into(),
            body: palette.base_300.into(),
            muted: palette.base_400.into(),
            quiet: palette.base_500.into(),
            accent,
            accent_hover: over(Hsla::from(palette.accent_600).opacity(0.5), accent),
            accent_press: palette.accent_600.into(),
            on_accent: palette.on_accent.into(),
            accent_text: palette.accent_300.into(),
            tint: accent.opacity(0.1),
            tint_strong: accent.opacity(0.18),
            on_tint: palette.base_100.into(),
            good: rgb(0x5ee9b5).into(),
            good_mark: rgb(0x00d492).into(),
            wait: rgb(0xffd230).into(),
            wait_mark: rgb(0xffb900).into(),
            bad: rgb(0xffa2a2).into(),
            bad_mark: rgb(0xff6467).into(),
            bad_fill: rgb(0xe7000b).into(),
            on_bad: rgb(0xffffff).into(),
            air: rgb(0x74d4ff).into(),
            air_mark: rgb(0x00bcff).into(),
            filler: FILLER.into(),
            recap: RECAP.into(),
            glow: palette.glows().map(Hsla::from),
            ring: if taste.strong { 3. } else { 2. },
            outline: 0.,
            plain: false,
        }
    }

    fn system(system: System) -> Self {
        let text = Hsla::from(system.window_text);
        let page = Hsla::from(system.window);
        let chosen = Hsla::from(system.chosen);
        let chosen_text = Hsla::from(system.chosen_text);
        Self {
            page,
            float: page,
            card: page,
            hover_row: page,
            control: system.button.into(),
            control_hover: system.button.into(),
            control_text: system.button_text.into(),
            edge: text,
            line: text,
            text,
            body: text,
            muted: text,
            quiet: text,
            accent: chosen,
            accent_hover: chosen,
            accent_press: chosen,
            on_accent: chosen_text,
            accent_text: system.link.into(),
            tint: chosen,
            tint_strong: chosen,
            on_tint: chosen_text,
            good: text,
            good_mark: text,
            wait: text,
            wait_mark: text,
            bad: text,
            bad_mark: text,
            bad_fill: chosen,
            on_bad: chosen_text,
            air: text,
            air_mark: text,
            filler: text,
            recap: text,
            glow: [gpui::transparent_black(); 2],
            ring: 3.,
            outline: 1.,
            plain: true,
        }
    }

    pub fn floating(&self) -> Vec<BoxShadow> {
        self.shadow(12., 32., 0.6)
    }

    pub fn lifted(&self) -> Vec<BoxShadow> {
        self.shadow(24., 64., 0.7)
    }

    fn shadow(&self, down: f32, blur: f32, strength: f32) -> Vec<BoxShadow> {
        if self.plain {
            return Vec::new();
        }
        vec![BoxShadow {
            color: gpui::black().opacity(strength),
            offset: point(px(0.), px(down)),
            blur_radius: px(blur),
            spread_radius: px(-16.),
            inset: false,
        }]
    }

    fn kit(&self) -> serde_json::Result<ThemeConfig> {
        let solid = |colour: Hsla| written(over(colour, self.float));
        let clear = "#00000000";
        serde_json::from_value(serde_json::json!({
            "name": "Yoru",
            "mode": "dark",
            "font.size": 16.0,
            "font.family": TEXT,
            "radius": 10,
            "radius.lg": 12,
            "shadow": !self.plain,
            "colors": {
                "background": written(self.page),
                "foreground": written(self.text),
                "border": solid(self.line),
                "input.border": solid(self.line),
                "ring": written(self.accent_text),
                "caret": written(self.text),
                "selection.background": written(self.accent.opacity(0.4)),
                "muted.background": written(self.card),
                "muted.foreground": written(self.muted),
                "popover.background": written(self.float),
                "popover.foreground": written(self.text),
                "accent.background": written(if self.plain { self.accent } else { self.control }),
                "accent.foreground": written(if self.plain { self.on_accent } else { self.text }),
                "primary.background": written(self.accent),
                "primary.hover.background": written(self.accent_hover),
                "primary.active.background": written(self.accent_press),
                "primary.foreground": written(self.on_accent),
                "secondary.background": written(self.control),
                "secondary.hover.background": written(self.control_hover),
                "secondary.active.background": written(self.control_hover),
                "secondary.foreground": written(self.control_text),
                "danger.background": written(self.bad_fill),
                "danger.foreground": written(self.on_bad),
                "success.background": written(self.good),
                "warning.background": written(self.wait),
                "link": written(self.accent_text),
                "link.hover": written(self.accent_text),
                "list.background": clear,
                "list.hover.background": written(self.hover_row),
                "list.active.background": solid(self.tint_strong),
                "progress.bar.background": written(self.accent),
                "scrollbar.background": clear,
                "scrollbar.thumb.background": written(self.edge.opacity(0.6)),
                "scrollbar.thumb.hover.background": written(self.edge),
                "skeleton.background": written(self.card),
                "slider.background": written(self.accent),
                "slider.thumb.background": written(self.text),
                "switch.background": written(self.control_hover),
                "switch.thumb.background": written(self.text),
                "tab.background": clear,
                "tab.foreground": written(self.muted),
                "tab.active.background": written(if self.plain { self.accent } else { self.control }),
                "tab.active.foreground": written(if self.plain { self.on_accent } else { self.text }),
                "tab_bar.background": clear,
                "tab_bar.segmented.background": written(self.card),
                "table.background": written(self.page),
                "table.head.background": written(self.page),
                "table.head.foreground": written(self.muted),
                "table.hover.background": written(self.hover_row),
                "table.active.background": solid(self.tint_strong),
                "table.row.border": written(self.line),
                "title_bar.background": clear,
                "title_bar.border": clear,
                "overlay": "#00000080"
            }
        }))
    }
}

fn written(colour: Hsla) -> String {
    let Rgba { r, g, b, a } = colour.into();
    let part = |value: f32| (value.clamp(0., 1.) * 255.).round() as u8;
    format!("#{:02x}{:02x}{:02x}{:02x}", part(r), part(g), part(b), part(a))
}

pub fn apply(taste: Taste, cx: &mut App) {
    let look = Look::new(taste);
    if cx.try_global::<Look>() == Some(&look) {
        return;
    }
    if let Ok(theme) = look.kit() {
        let size = Kit::global(cx).font_size;
        Kit::global_mut(cx).dark_theme = Rc::new(theme);
        Kit::change(ThemeMode::Dark, None, cx);
        Kit::global_mut(cx).font_size = size;
    }
    cx.set_global(look);
    cx.refresh_windows();
}

pub fn cover_colour(written: Option<&str>) -> Option<Hsla> {
    written.filter(|text| text.starts_with('#')).and_then(Colour::parse).map(Hsla::from)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Class {
    S,
    M,
    L,
    XL,
}

impl Class {
    pub fn of(page: f32) -> Self {
        match page {
            wide if wide >= 1900. => Self::XL,
            wide if wide >= 1100. => Self::L,
            wide if wide >= 700. => Self::M,
            _ => Self::S,
        }
    }

    pub fn side(self) -> f32 {
        match self {
            Self::S => 20.,
            Self::M => 24.,
            Self::L => 40.,
            Self::XL => 64.,
        }
    }

    pub fn between_blocks(self) -> f32 {
        if self == Self::XL { 36. } else { 28. }
    }
}

pub fn stage_size(class: Class, long: bool) -> (f32, f32) {
    const STEPS: [(f32, f32); 4] = [(28., 34.), (32., 36.), (44., 48.), (64., 68.)];
    let step = match class {
        Class::S | Class::M => 1,
        Class::L => 2,
        Class::XL => 3,
    };
    STEPS[step - usize::from(long)]
}

pub trait Words: Styled + Sized {
    fn text_face(self) -> Self {
        let mut it = self.font_family(TEXT);
        it.text_style().font_fallbacks = Some(more_letters(false));
        it
    }

    fn title_face(self) -> Self {
        let mut it = self.font_family(TITLE);
        it.text_style().font_fallbacks = Some(more_letters(true));
        it
    }

    fn stage_words(self, class: Class, long: bool) -> Self {
        titled(self, stage_size(class, long))
    }

    fn show_words(self, class: Class) -> Self {
        titled(
            self,
            match class {
                Class::S | Class::M => (28., 34.),
                Class::L => (36., 42.),
                Class::XL => (52., 58.),
            },
        )
    }

    fn title_words(self) -> Self {
        titled(self, (28., 36.))
    }

    fn section_words(self) -> Self {
        titled(self, (20., 28.))
    }

    fn strong_words(self) -> Self {
        sized(self, (15., 20.), FontWeight::SEMIBOLD)
    }

    fn body_words(self) -> Self {
        sized(self, (14., 20.), FontWeight::NORMAL)
    }

    fn label_words(self) -> Self {
        sized(self, (14., 20.), FontWeight::MEDIUM)
    }

    fn small_words(self) -> Self {
        sized(self, (13., 18.), FontWeight::NORMAL)
    }

    fn tiny_words(self) -> Self {
        sized(self, (12., 16.), FontWeight::MEDIUM)
    }
}

impl<T: Styled> Words for T {}

fn sized<T: Styled>(it: T, (size, line): (f32, f32), weight: FontWeight) -> T {
    it.text_size(u(size)).line_height(u(line)).font_weight(weight)
}

fn titled<T: Styled>(it: T, size: (f32, f32)) -> T {
    sized(it, size, FontWeight::SEMIBOLD).title_face()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rules::theme::contrast;

    fn tastes() -> impl Iterator<Item = Taste> {
        let wallpaper = [0xe4f7d8, 0xcdeeb8, 0xb1d29d, 0x96b784, 0x4a683b, 0x335025, 0x2f312c];
        Theme::ALL.into_iter().chain([Theme::Wallpaper]).flat_map(move |theme| {
            [(false, false), (true, false), (false, true), (true, true)].map(|(pure_black, strong)| Taste {
                theme,
                accent: Some(Colour::rgb(0x0090ff)),
                pure_black,
                strong,
                system: None,
                wallpaper: Some(Wallpaper::of(wallpaper)),
            })
        })
    }

    fn flat(top: Hsla, under: Hsla) -> Colour {
        Colour::parse(&written(over(top, under))[..7]).unwrap()
    }

    #[gpui::test]
    fn a_new_theme_keeps_the_chosen_size(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            apply(Taste::default(), cx);
            Kit::global_mut(cx).font_size = gpui::px(24.);
            for taste in tastes() {
                apply(taste, cx);
                assert_eq!(Kit::global(cx).font_size, gpui::px(24.));
            }
        });
    }

    #[test]
    fn text_is_readable_in_every_theme() {
        for taste in tastes() {
            let look = Look::new(taste);
            for ground in [look.page, look.float, look.card, look.hover_row] {
                for text in [look.text, look.body, look.muted, look.quiet, look.accent_text] {
                    let found = contrast(flat(text, ground), flat(ground, look.page));
                    assert!(found >= 4.5, "{taste:?} {found:.2}");
                }
            }
            for (text, ground) in [
                (look.on_accent, look.accent),
                (look.on_accent, look.accent_hover),
                (look.on_accent, look.accent_press),
                (look.on_bad, look.bad_fill),
                (look.control_text, look.control),
                (look.control_text, look.control_hover),
            ] {
                let found = contrast(flat(text, ground), flat(ground, look.page));
                assert!(found >= 4.4, "{taste:?} {found:.2}");
            }
        }
    }

    #[test]
    fn meanings_are_readable_on_pages_and_cards() {
        for taste in tastes() {
            let look = Look::new(taste);
            for ground in [look.page, look.float, look.card] {
                let words = [look.good, look.wait, look.bad, look.air];
                let marks = [look.good_mark, look.wait_mark, look.bad_mark, look.air_mark];
                for sign in words.into_iter().chain(marks) {
                    assert!(contrast(flat(sign, ground), flat(ground, look.page)) >= 4.5, "{taste:?}");
                }
            }
        }
    }

    #[test]
    fn the_kit_takes_every_look() {
        for taste in tastes() {
            assert!(Look::new(taste).kit().is_ok(), "{taste:?}");
        }
    }

    #[test]
    fn a_contrast_theme_uses_only_the_systems_colours() {
        let system = System {
            window: Colour::BLACK,
            window_text: Colour::WHITE,
            button: Colour::BLACK,
            button_text: Colour::rgb(0xffff00),
            chosen: Colour::rgb(0x00ffff),
            chosen_text: Colour::BLACK,
            link: Colour::rgb(0x8080ff),
            off: Colour::rgb(0x00ff00),
        };
        let look = Look::new(Taste { system: Some(system), ..Taste::default() });
        assert!(look.plain && look.floating().is_empty());
        assert_eq!(look.muted, Hsla::from(system.window_text));
    }

    #[test]
    fn page_classes_follow_the_width_of_the_page() {
        for (window, class, content) in
            [(760., Class::S, 640.), (900., Class::M, 772.), (1360., Class::L, 1200.), (2560., Class::XL, 2352.)]
        {
            let page = window - 80.;
            assert_eq!(Class::of(page), class);
            assert_eq!(page - 2. * class.side(), content);
        }
    }

    #[test]
    fn a_cover_colour_is_read_or_left_out() {
        assert!(cover_colour(Some("#ff0000")).is_some());
        for odd in [Some("red"), Some("ff0000"), Some("#12345"), Some("#zzzzzz"), None] {
            assert!(cover_colour(odd).is_none(), "{odd:?}");
        }
    }
}
