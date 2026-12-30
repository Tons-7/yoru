use std::borrow::Cow;

use gpui::{
    AssetSource, Background, Font, FontFallbacks, FontWeight, Hsla, Rems, Result, SharedString, black, font, hsla,
    linear_color_stop, linear_gradient, rems, rgb,
};

pub const TEXT: &str = "Inter";
pub const SYSTEM: &str = "Roboto";
pub const JAPANESE: &str = "Noto Sans CJK JP";

const ICONS: [(&str, &[u8]); 6] = [
    ("arrow-left", include_bytes!("../../../desktop/assets/icons/arrow-left.svg")),
    ("circle-alert", include_bytes!("../../../desktop/assets/icons/circle-alert.svg")),
    ("pause", include_bytes!("../../../desktop/assets/icons/pause.svg")),
    ("play", include_bytes!("../../../desktop/assets/icons/play.svg")),
    ("rotate-ccw", include_bytes!("../../../desktop/assets/icons/rotate-ccw.svg")),
    ("rotate-cw", include_bytes!("../../../desktop/assets/icons/rotate-cw.svg")),
];

pub struct Icons;

impl AssetSource for Icons {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        Ok(ICONS.iter().find(|(name, _)| *name == path).map(|(_, bytes)| Cow::Borrowed(*bytes)))
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let names = ICONS.iter().filter(|(name, _)| name.starts_with(path));
        Ok(names.map(|(name, _)| SharedString::from(*name)).collect())
    }
}

pub fn u(size: f32) -> Rems {
    rems(size / 16.)
}

pub fn words(weight: FontWeight) -> Font {
    let fallbacks = [SYSTEM, JAPANESE].map(String::from).to_vec();
    Font { fallbacks: Some(FontFallbacks::from_fonts(fallbacks)), weight, ..font(TEXT) }
}

pub fn page() -> Hsla {
    rgb(0x0b0c10).into()
}

pub fn accent() -> Hsla {
    rgb(0x5865f2).into()
}

pub fn alarm() -> Hsla {
    rgb(0xffd230).into()
}

pub fn glass(strength: f32) -> Hsla {
    hsla(0., 0., 1., strength)
}

pub fn shade(angle: f32, strength: f32) -> Background {
    let stop = |strength: f32, at: f32| linear_color_stop(black().opacity(strength), at);
    linear_gradient(angle, stop(strength, 0.), stop(0., 1.))
}
