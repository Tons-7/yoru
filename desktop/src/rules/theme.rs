#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Colour {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: f32,
}

impl Colour {
    pub const WHITE: Self = Self::rgb(0xffffff);
    pub const BLACK: Self = Self::rgb(0x000000);

    pub const fn rgb(hex: u32) -> Self {
        Self { r: (hex >> 16) as u8, g: (hex >> 8) as u8, b: hex as u8, a: 1. }
    }

    pub const fn faded(self, a: f32) -> Self {
        Self { a, ..self }
    }

    pub fn parse(text: &str) -> Option<Self> {
        let text = text.trim_matches(|c: char| c.is_whitespace() || c == '\u{feff}');
        let digits = text.strip_prefix('#').unwrap_or(text);
        if !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let value = u32::from_str_radix(digits, 16).ok()?;
        match digits.len() {
            3 => Some(Self::rgb((value >> 8 & 15) * 0x110000 + (value >> 4 & 15) * 0x1100 + (value & 15) * 0x11)),
            6 => Some(Self::rgb(value)),
            _ => None,
        }
    }

    pub fn typed(text: &str, done: bool) -> Option<Self> {
        let digits = text.chars().filter(|c| *c != '#' && !c.is_whitespace()).count();
        if done || digits == 6 { Self::parse(text) } else { None }
    }

    pub fn hex(self) -> String {
        format!("#{:02x}{:02x}{:02x}", self.r, self.g, self.b)
    }

    fn exact(self) -> Rgb {
        [self.r.into(), self.g.into(), self.b.into()]
    }

    fn rounded(rgb: Rgb) -> Self {
        let [r, g, b] = rgb.map(|v| v.clamp(0., 255.).round() as u8);
        Self { r, g, b, a: 1. }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Theme {
    Blurple,
    Violet,
    #[default]
    Moon,
    Sakura,
    Tide,
    Mono,
    Custom,
    Wallpaper,
}

impl Theme {
    pub const ALL: [Self; 7] =
        [Self::Moon, Self::Blurple, Self::Violet, Self::Sakura, Self::Tide, Self::Mono, Self::Custom];

    pub fn of(id: &str) -> Self {
        Self::ALL.into_iter().find(|theme| theme.id() == id).unwrap_or_default()
    }

    pub fn id(self) -> &'static str {
        match self {
            Self::Blurple => "blurple",
            Self::Violet => "violet",
            Self::Moon => "moon",
            Self::Sakura => "sakura",
            Self::Tide => "tide",
            Self::Mono => "mono",
            Self::Custom => "custom",
            Self::Wallpaper => "wallpaper",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Blurple => "Blurple",
            Self::Violet => "Violet",
            Self::Moon => "Moon",
            Self::Sakura => "Sakura",
            Self::Tide => "Tide",
            Self::Mono => "Black and white",
            Self::Custom => "Custom colour",
            Self::Wallpaper => "Match my wallpaper",
        }
    }

    pub fn accent(self) -> Colour {
        self.built_in().accent_500
    }

    fn built_in(self) -> Palette {
        match self {
            Self::Blurple | Self::Custom => BLURPLE,
            Self::Violet => VIOLET,
            Self::Moon | Self::Wallpaper => MOON,
            Self::Sakura => SAKURA,
            Self::Tide => TIDE,
            Self::Mono => MONO,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Wallpaper {
    pub accents: [Colour; 6],
    pub grey: Colour,
}

impl Wallpaper {
    pub fn of([first, second, third, fourth, fifth, sixth, grey]: [u32; 7]) -> Self {
        let accents = [first, second, third, fourth, fifth, sixth].map(Colour::rgb);
        Self { accents, grey: Colour::rgb(grey) }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Palette {
    pub base_950: Colour,
    pub base_900: Colour,
    pub base_850: Colour,
    pub base_800: Colour,
    pub base_750: Colour,
    pub base_700: Colour,
    pub base_600: Colour,
    pub base_500: Colour,
    pub base_400: Colour,
    pub base_300: Colour,
    pub base_200: Colour,
    pub base_100: Colour,
    pub accent_100: Colour,
    pub accent_200: Colour,
    pub accent_300: Colour,
    pub accent_400: Colour,
    pub accent_500: Colour,
    pub accent_600: Colour,
    pub on_accent: Colour,
    pub glow: f32,
}

pub const LINE: Colour = Colour::WHITE.faded(0.055);
pub const FILLER: Colour = Colour::rgb(0xf59e0b);
pub const RECAP: Colour = Colour::rgb(0xef4444);

const BLURPLE: Palette = Palette {
    base_950: Colour::rgb(0x0b0c10),
    base_900: Colour::rgb(0x15171d),
    base_850: Colour::rgb(0x1a1c23),
    base_800: Colour::rgb(0x1e212a),
    base_750: Colour::rgb(0x282c37),
    base_700: Colour::rgb(0x323745),
    base_600: Colour::rgb(0x6b7385),
    base_500: Colour::rgb(0x8b93a5),
    base_400: Colour::rgb(0xa9b1c1),
    base_300: Colour::rgb(0xc3cad6),
    base_200: Colour::rgb(0xdde1ea),
    base_100: Colour::rgb(0xf2f4f8),
    accent_100: Colour::rgb(0xe3e6ff),
    accent_200: Colour::rgb(0xc3caff),
    accent_300: Colour::rgb(0x9aa5ff),
    accent_400: Colour::rgb(0x7984f8),
    accent_500: Colour::rgb(0x5865f2),
    accent_600: Colour::rgb(0x4752d6),
    on_accent: Colour::WHITE,
    glow: 0.18,
};

const VIOLET: Palette = Palette {
    accent_100: Colour::rgb(0xe6e2ff),
    accent_200: Colour::rgb(0xcbc3ff),
    accent_300: Colour::rgb(0xa89cff),
    accent_400: Colour::rgb(0x8b7cff),
    accent_500: Colour::rgb(0x6a55f5),
    accent_600: Colour::rgb(0x5a45f0),
    ..BLURPLE
};

const MOON: Palette = Palette {
    accent_100: Colour::rgb(0xe3eeff),
    accent_200: Colour::rgb(0xc5dbff),
    accent_300: Colour::rgb(0x94bcff),
    accent_400: Colour::rgb(0x5f9bf7),
    accent_500: Colour::rgb(0x2c6fdc),
    accent_600: Colour::rgb(0x235fc2),
    ..BLURPLE
};

const SAKURA: Palette = Palette {
    accent_100: Colour::rgb(0xffe8ef),
    accent_200: Colour::rgb(0xffd0de),
    accent_300: Colour::rgb(0xf99dbb),
    accent_400: Colour::rgb(0xf0709c),
    accent_500: Colour::rgb(0xd13a72),
    accent_600: Colour::rgb(0xb92d61),
    ..BLURPLE
};

const TIDE: Palette = Palette {
    accent_100: Colour::rgb(0xdcf7f6),
    accent_200: Colour::rgb(0xb5eceb),
    accent_300: Colour::rgb(0x74d3d4),
    accent_400: Colour::rgb(0x2fb0b5),
    accent_500: Colour::rgb(0x0d7c83),
    accent_600: Colour::rgb(0x0a6a70),
    ..BLURPLE
};

const MONO: Palette = Palette {
    base_950: Colour::BLACK,
    base_900: Colour::rgb(0x0e0e0e),
    base_850: Colour::rgb(0x141414),
    base_800: Colour::rgb(0x1b1b1b),
    base_750: Colour::rgb(0x262626),
    base_700: Colour::rgb(0x343434),
    base_600: Colour::rgb(0x737373),
    base_500: Colour::rgb(0x929292),
    base_400: Colour::rgb(0xb0b0b0),
    base_300: Colour::rgb(0xc9c9c9),
    base_200: Colour::rgb(0xe1e1e1),
    base_100: Colour::rgb(0xf5f5f5),
    accent_100: Colour::WHITE,
    accent_200: Colour::WHITE,
    accent_300: Colour::rgb(0xf0f0f0),
    accent_400: Colour::rgb(0xe2e2e2),
    accent_500: Colour::WHITE,
    accent_600: Colour::rgb(0xd4d4d4),
    on_accent: Colour::BLACK,
    glow: 0.,
};

impl Palette {
    pub fn of(theme: Theme, accent: Option<Colour>, pure_black: bool, high_contrast: bool) -> Self {
        let palette = match accent {
            Some(accent) if theme == Theme::Custom => custom(accent),
            _ => theme.built_in(),
        };
        let own = match (theme, accent) {
            (Theme::Custom, Some(accent)) => Some(Tint::picked(accent)),
            (Theme::Blurple | Theme::Mono | Theme::Custom, _) => None,
            _ => Some(Tint::built_in(theme)),
        };
        palette.finished(own, pure_black, high_contrast)
    }

    pub fn matched(wallpaper: &Wallpaper, pure_black: bool, high_contrast: bool) -> Self {
        let seed = Self::of(Theme::Custom, Some(wallpaper.accents[4]), false, false);
        let own = |at: usize, made: Colour| {
            let accent = wallpaper.accents[at];
            if contrast(accent, seed.base_700) >= 4.5 { accent } else { made }
        };
        let pressed = contrast(seed.accent_600, seed.on_accent) >= 4.5;
        let palette = Self {
            accent_600: if pressed { seed.accent_600 } else { seed.accent_500 },
            accent_100: own(0, seed.accent_100),
            accent_200: own(1, seed.accent_200),
            accent_300: own(2, seed.accent_300),
            accent_400: own(3, seed.accent_400),
            ..custom(wallpaper.accents[4])
        };
        palette.finished(Some(Tint::matched(wallpaper.grey)), pure_black, high_contrast)
    }

    fn finished(self, tint: Option<Tint>, pure_black: bool, high_contrast: bool) -> Self {
        let mut palette = self;
        if high_contrast {
            palette.base_600 = Colour::rgb(0x8b93a5);
            palette.base_500 = Colour::rgb(0xb3bbcc);
            palette.base_400 = Colour::rgb(0xc8cfdc);
        }
        if let Some(tint) = tint {
            palette = palette.tinted(tint);
        }
        if pure_black {
            palette.base_950 = Colour::BLACK;
            palette.glow = 0.;
        }
        palette
    }

    fn tinted(self, tint: Tint) -> Self {
        Self {
            base_950: tint.over(self.base_950, 0.6),
            base_900: tint.over(self.base_900, 0.8),
            base_850: tint.over(self.base_850, 0.9),
            base_800: tint.over(self.base_800, 1.),
            base_750: tint.over(self.base_750, 1.1),
            base_700: tint.over(self.base_700, 1.2),
            base_600: tint.over(self.base_600, 1.2),
            base_500: tint.over(self.base_500, 1.),
            base_400: tint.over(self.base_400, 0.8),
            base_300: tint.over(self.base_300, 0.55),
            base_200: tint.over(self.base_200, 0.3),
            base_100: tint.over(self.base_100, 0.15),
            ..self
        }
    }

    pub fn tint(&self) -> Colour {
        self.accent_500.faded(0.1)
    }

    pub fn glows(&self) -> [Colour; 2] {
        [self.accent_500.faded(self.glow), self.accent_300.faded(self.glow / 3.)]
    }
}

pub fn contrast(one: Colour, other: Colour) -> f64 {
    ratio(one.exact(), other.exact())
}

pub fn readable_on(fill: Colour) -> Colour {
    readable(fill.exact())
}

type Rgb = [f64; 3];

fn readable(fill: Rgb) -> Colour {
    let white = ratio(fill, Colour::WHITE.exact());
    if white >= ratio(fill, Colour::BLACK.exact()) { Colour::WHITE } else { Colour::BLACK }
}

fn linear(c: f64) -> f64 {
    let c = c / 255.;
    if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
}

fn gamma(c: f64) -> f64 {
    255. * if c <= 0.0031308 { 12.92 * c } else { 1.055 * c.powf(1. / 2.4) - 0.055 }
}

fn luminance(rgb: Rgb) -> f64 {
    let [r, g, b] = rgb.map(linear);
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

fn ratio(one: Rgb, other: Rgb) -> f64 {
    let (one, other) = (luminance(one), luminance(other));
    (one.max(other) + 0.05) / (one.min(other) + 0.05)
}

#[derive(Clone, Copy)]
struct Oklch {
    l: f64,
    c: f64,
    h: f64,
}

impl Oklch {
    fn of(rgb: Rgb) -> Self {
        let [r, g, b] = rgb.map(linear);
        let l = (0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b).cbrt();
        let m = (0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b).cbrt();
        let s = (0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b).cbrt();
        let a = 1.9779984951 * l - 2.428592205 * m + 0.4505937099 * s;
        let b = 0.0259040371 * l + 0.7827717662 * m - 0.808675766 * s;
        Self {
            l: 0.2104542553 * l + 0.793617785 * m - 0.0040720468 * s,
            c: a.hypot(b),
            h: b.atan2(a) * 180. / std::f64::consts::PI,
        }
    }

    fn at(self, c: f64) -> Rgb {
        let turn = self.h * std::f64::consts::PI / 180.;
        let (a, b) = (c * turn.cos(), c * turn.sin());
        let l = (self.l + 0.3963377774 * a + 0.2158037573 * b).powi(3);
        let m = (self.l - 0.1055613458 * a - 0.0638541728 * b).powi(3);
        let s = (self.l - 0.0894841775 * a - 1.291485548 * b).powi(3);
        [
            gamma(4.0767416621 * l - 3.3077115913 * m + 0.2309699292 * s),
            gamma(-1.2684380046 * l + 2.6097574011 * m - 0.3413193965 * s),
            gamma(-0.0041960863 * l - 0.7034186147 * m + 1.707614701 * s),
        ]
    }

    fn rgb(self) -> Rgb {
        let fits = |rgb: Rgb| rgb.iter().all(|v| (-0.5..=255.5).contains(v));
        if fits(self.at(self.c)) {
            return self.at(self.c);
        }
        let (mut low, mut high) = (0., self.c);
        for _ in 0..20 {
            let middle = (low + high) / 2.;
            if fits(self.at(middle)) {
                low = middle;
            } else {
                high = middle;
            }
        }
        self.at(low)
    }
}

fn warmth(hue: f64) -> f64 {
    let away = ((hue - 60.) % 360. + 540.) % 360. - 180.;
    match away.abs() {
        d if d <= 60. => 0.35,
        d if d >= 90. => 1.,
        d => 0.35 + 0.65 * (d - 60.) / 30.,
    }
}

#[derive(Clone, Copy)]
struct Tint {
    hue: f64,
    strength: f64,
}

impl Tint {
    const FULL: f64 = 0.03;

    fn built_in(theme: Theme) -> Self {
        Self { hue: Oklch::of(theme.accent().exact()).h, strength: Self::FULL }
    }

    fn picked(accent: Colour) -> Self {
        let Oklch { c, h, .. } = Oklch::of(accent.exact());
        Self { hue: h, strength: (c * 0.2).min(Self::FULL) * warmth(h) }
    }

    fn matched(grey: Colour) -> Self {
        let Oklch { c, h, .. } = Oklch::of(grey.exact());
        Self { hue: h, strength: (c * 2.).min(Self::FULL) * warmth(h) }
    }

    fn over(self, grey: Colour, share: f64) -> Colour {
        let light = Oklch::of(grey.exact()).l;
        Colour::rounded(Oklch { l: light, c: self.strength * share, h: self.hue }.rgb())
    }
}

fn custom(accent: Colour) -> Palette {
    let picked = accent.exact();
    let Oklch { l: light, c, h } = Oklch::of(picked);
    let page = BLURPLE.tinted(Tint::picked(accent)).base_950;

    let (mut l, mut fill) = (light, picked);
    while ratio(fill, page.exact()) < 3. && l < 0.97 {
        l += 0.01;
        fill = Oklch { l, c, h }.rgb();
    }
    let shade = |l: f64, c: f64| Colour::rounded(Oklch { l: l.min(0.99), c, h }.rgb());
    let on_accent = readable(fill);
    let darker = shade(l - 0.07, c);
    let legible = contrast(darker, on_accent) >= 4.5;
    Palette {
        accent_100: shade((l + 0.1).max(0.94), c * 0.25),
        accent_200: shade((l + 0.06).max(0.86), c * 0.5),
        accent_300: shade((l + 0.04).max(0.77), c * 0.8),
        accent_400: shade((l + 0.02).max(0.68), c * 0.95),
        accent_500: Colour::rounded(fill),
        accent_600: if legible { darker } else { shade(l + 0.06, c) },
        on_accent,
        ..BLURPLE
    }
}

pub const SWATCHES: [(&str, Colour); 12] = [
    ("Ruby", Colour::rgb(0xe54666)),
    ("Crimson", Colour::rgb(0xe93d82)),
    ("Pink", Colour::rgb(0xd6409f)),
    ("Plum", Colour::rgb(0xab4aba)),
    ("Purple", Colour::rgb(0x8e4ec6)),
    ("Indigo", Colour::rgb(0x3e63dd)),
    ("Blue", Colour::rgb(0x0090ff)),
    ("Sky", Colour::rgb(0x7ce2fe)),
    ("Cyan", Colour::rgb(0x00a2c7)),
    ("Teal", Colour::rgb(0x12a594)),
    ("Mint", Colour::rgb(0x86ead4)),
    ("Orange", Colour::rgb(0xf76b15)),
];

const HUES: [&str; 12] =
    ["Red", "Orange", "Yellow", "Lime", "Green", "Mint", "Cyan", "Sky", "Blue", "Purple", "Magenta", "Pink"];

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hsv {
    pub hue: f64,
    pub strength: f64,
    pub brightness: f64,
}

impl From<Colour> for Hsv {
    fn from(colour: Colour) -> Self {
        let [r, g, b] = colour.exact().map(|v| v / 255.);
        let max = r.max(g).max(b);
        let spread = max - r.min(g).min(b);
        let sixth = match spread {
            0. => 0.,
            d if max == r => ((g - b) / d) % 6.,
            d if max == g => (b - r) / d + 2.,
            d => (r - g) / d + 4.,
        };
        let strength = if max > 0. { spread / max } else { 0. };
        Self { hue: (sixth * 60. + 360.) % 360., strength, brightness: max }
    }
}

impl Hsv {
    pub fn colour(self) -> Colour {
        let part = |n: f64| {
            let k = (n + self.hue / 60.) % 6.;
            (self.brightness - self.brightness * self.strength * k.min(4. - k).clamp(0., 1.)) * 255.
        };
        Colour::rounded([part(5.), part(3.), part(1.)])
    }

    pub fn moved_to(self, colour: Colour) -> Self {
        let next = Self::from(colour);
        let grey = next.strength == 0. || next.brightness == 0.;
        Self { hue: if grey { self.hue } else { next.hue }, ..next }
    }

    pub fn turned(self, by: f64) -> Self {
        Self { hue: (self.hue + by * 360. + 360.) % 360., ..self }
    }

    pub fn hue_name(self) -> &'static str {
        HUES[(self.hue / 30.).round().max(0.) as usize % HUES.len()]
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Good,
    Waiting,
    Bad,
}

impl Tone {
    pub fn text(self) -> Colour {
        match self {
            Self::Good => Colour::rgb(0x5ee9b5),
            Self::Waiting => Colour::rgb(0xfee685),
            Self::Bad => Colour::rgb(0xffa2a2),
        }
    }

    pub fn mark(self) -> Colour {
        match self {
            Self::Good => Colour::rgb(0x00d492),
            Self::Waiting => Colour::rgb(0xffb900),
            Self::Bad => Colour::rgb(0xff6467),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Standing {
    UpToDate,
    Updating,
    SavedCopy,
    AniListDown,
    NotConnected,
}

impl Standing {
    pub fn of(gone: bool, saved_copy: bool, anilist_down: bool, updating: bool) -> Self {
        match (gone, saved_copy, anilist_down, updating) {
            (true, ..) => Self::NotConnected,
            (_, true, ..) => Self::SavedCopy,
            (_, _, true, _) => Self::AniListDown,
            (.., true) => Self::Updating,
            _ => Self::UpToDate,
        }
    }

    pub fn word(self) -> &'static str {
        match self {
            Self::UpToDate => "Up to date",
            Self::Updating => "Updating",
            Self::SavedCopy => "Saved copy",
            Self::AniListDown => "AniList is down",
            Self::NotConnected => "Not connected",
        }
    }

    pub fn tone(self) -> Option<Tone> {
        match self {
            Self::UpToDate => Some(Tone::Good),
            Self::Updating => None,
            Self::SavedCopy | Self::AniListDown => Some(Tone::Waiting),
            Self::NotConnected => Some(Tone::Bad),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(text: &str) -> Colour {
        Colour::parse(text).unwrap()
    }

    fn made(accent: &str) -> Palette {
        Palette::of(Theme::Custom, Some(hex(accent)), false, false)
    }

    #[test]
    fn colours_are_read_and_written() {
        assert_eq!(hex(" #ABC ").hex(), "#aabbcc");
        assert_eq!(hex("5865F2").hex(), "#5865f2");
        for odd in ["", "#", "#12", "#1234", "#12345g", "##123456", "+12345", "#1234567", "ééé"] {
            assert_eq!(Colour::parse(odd), None, "{odd}");
        }
        assert_eq!(Colour::typed("#abc", false), None);
        assert_eq!(Colour::typed("#abc", true).unwrap().hex(), "#aabbcc");
        assert_eq!(Colour::typed("abcdef", false).unwrap().hex(), "#abcdef");
    }

    #[test]
    fn an_unknown_theme_is_moon() {
        assert_eq!(Theme::of("tide"), Theme::Tide);
        assert_eq!(Theme::of("light"), Theme::Moon);
        assert_eq!(Palette::of(Theme::Custom, None, false, false), BLURPLE);
        let moon = |accent| Palette::of(Theme::Moon, accent, false, false);
        assert_eq!(moon(Some(hex("#ff0000"))), moon(None));
    }

    #[test]
    fn every_theme_has_greys_of_its_own_colour() {
        for theme in [Theme::Violet, Theme::Moon, Theme::Sakura, Theme::Tide] {
            let palette = Palette::of(theme, None, false, false);
            let hue = Oklch::of(palette.accent_500.exact()).h;
            for grey in [palette.base_850, palette.base_750, palette.base_600, palette.base_400] {
                let away = (Oklch::of(grey.exact()).h - hue + 540.).rem_euclid(360.) - 180.;
                assert!(away.abs() < 12., "{} {} {away}", theme.name(), grey.hex());
            }
        }
        assert_eq!(Palette::of(Theme::Blurple, None, false, false), BLURPLE);
        assert_eq!(Palette::of(Theme::Mono, None, false, false), MONO);
    }

    #[test]
    fn a_tint_leaves_the_text_as_readable_as_before() {
        let text = |p: &Palette| [p.base_100, p.base_300, p.base_400, p.base_500];
        for theme in Theme::ALL {
            let palette = Palette::of(theme, Some(hex("#12a594")), false, false);
            for (now, before) in text(&palette).into_iter().zip(text(&BLURPLE)) {
                let loss = contrast(before, BLURPLE.base_850) - contrast(now, palette.base_850);
                assert!(loss < 0.5, "{} {} {loss}", theme.name(), now.hex());
            }
        }
    }

    #[test]
    fn pure_black_and_high_contrast_change_only_their_own() {
        let black = Palette::of(Theme::Tide, None, true, false);
        let usual = Palette::of(Theme::Tide, None, false, false);
        assert_eq!(black, Palette { base_950: Colour::BLACK, glow: 0., ..usual });
        let strong = Palette::of(Theme::Mono, None, false, true);
        assert_eq!([strong.base_600.hex(), strong.base_400.hex()], ["#8b93a5", "#c8cfdc"]);
        assert_eq!(strong.base_300, MONO.base_300);
    }

    #[test]
    fn every_custom_colour_stays_visible_and_readable() {
        for step in 0..4096_u32 {
            let accent = Colour::rgb((step >> 8) * 0x110000 + (step >> 4 & 15) * 0x1100 + (step & 15) * 0x11);
            let palette = Palette::of(Theme::Custom, Some(accent), false, false);
            assert!(contrast(palette.accent_500, palette.base_950) > 2.95, "{}", accent.hex());
            assert!(contrast(palette.accent_500, palette.on_accent) > 4.4, "{}", accent.hex());
            assert!(contrast(palette.accent_600, palette.on_accent) > 4.4, "{}", accent.hex());
            assert!(contrast(palette.base_100, palette.base_700) > 7., "{}", accent.hex());
        }
    }

    #[test]
    fn every_wallpaper_stays_readable() {
        let grey = |tone: u32| tone * 0x010101;
        for step in 0..4096_u32 {
            let seed = (step >> 8) * 0x110000 + (step >> 4 & 15) * 0x1100 + (step & 15) * 0x11;
            let wallpaper = Wallpaper::of([seed, seed, grey(step % 256), seed, seed, seed, seed]);
            for (black, strong) in [(false, false), (true, false), (false, true)] {
                let palette = Palette::matched(&wallpaper, black, strong);
                for fill in [palette.accent_500, palette.accent_600] {
                    assert!(contrast(fill, palette.on_accent) >= 4.5, "{seed:06x}");
                }
                assert!(contrast(palette.accent_500, palette.base_950) > 2.9, "{seed:06x}");
                assert!(contrast(palette.accent_300, palette.base_800) >= 4.5, "{seed:06x}");
                assert!(contrast(palette.base_100, palette.base_700) > 7., "{seed:06x}");
            }
        }
    }

    #[test]
    fn the_wallpaper_gives_its_own_colours() {
        let green = Wallpaper::of([0xe4f7d8, 0xcdeeb8, 0xb1d29d, 0x96b784, 0x4a683b, 0x335025, 0x2f312c]);
        let palette = Palette::matched(&green, false, false);
        assert_eq!((palette.accent_300, palette.on_accent), (green.accents[2], Colour::WHITE));
        let hue = |colour: Colour| Hsv::from(colour).hue_name();
        assert_eq!(hue(palette.accent_500), hue(green.accents[4]));
        assert_ne!(palette.base_850, BLURPLE.base_850);
        assert_eq!(Palette::matched(&green, true, false).base_950, Colour::BLACK);
        assert_eq!((Theme::of("wallpaper"), Theme::Wallpaper.id()), (Theme::Moon, "wallpaper"));
    }

    #[test]
    fn a_visible_colour_is_kept_as_picked() {
        assert_eq!(made("#e54666").accent_500.hex(), "#e54666");
        assert_ne!(made("#000080").accent_500.hex(), "#000080");
        assert_eq!(readable_on(hex("#ffff00")), Colour::BLACK);
        assert_eq!(readable_on(hex("#5865f2")), Colour::WHITE);
    }

    #[test]
    fn the_picker_keeps_its_hue_on_greys() {
        let blue = Hsv::from(hex("#0090ff"));
        assert_eq!(blue.hue_name(), "Sky");
        assert_eq!(blue.colour().hex(), "#0090ff");
        assert_eq!(blue.moved_to(Colour::WHITE).hue, blue.hue);
        assert_eq!(blue.moved_to(Colour::BLACK).hue, blue.hue);
        assert_eq!(blue.moved_to(hex("#ff0000")).hue, 0.);
        assert_eq!(Hsv { hue: 359.9, ..blue }.hue_name(), "Red");
    }

    #[test]
    fn the_worst_news_shows_first() {
        assert_eq!(Standing::of(true, true, true, true), Standing::NotConnected);
        assert_eq!(Standing::of(false, true, true, true), Standing::SavedCopy);
        assert_eq!(Standing::of(false, false, true, true), Standing::AniListDown);
        assert_eq!(Standing::of(false, false, false, true), Standing::Updating);
        assert_eq!(Standing::of(false, false, false, false).word(), "Up to date");
    }
}
