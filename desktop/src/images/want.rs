use std::hash::{Hash, Hasher};

use gpui::SharedString;

const STEPS: [u32; 22] =
    [32, 48, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320, 384, 448, 512, 640, 768, 960, 1280, 1600, 1920, 2560];
const NATURAL: u32 = 1280;
const SOFT: u32 = 32;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Fit {
    Fill,
    Whole,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Want {
    pub url: SharedString,
    pub width: u32,
    pub height: u32,
    pub fit: Fit,
    pub soft: bool,
}

fn step(pixels: f32) -> u32 {
    let pixels = pixels.ceil().max(1.) as u32;
    STEPS.into_iter().find(|step| *step >= pixels).unwrap_or(STEPS[STEPS.len() - 1])
}

impl Want {
    pub fn new(url: SharedString, width: f32, height: f32, fit: Fit) -> Self {
        Self { url, width: step(width), height: step(height), fit, soft: false }
    }

    pub fn natural(url: SharedString) -> Self {
        Self { url, width: NATURAL, height: NATURAL, fit: Fit::Whole, soft: false }
    }

    pub fn soft(url: SharedString) -> Self {
        Self { url, width: SOFT, height: SOFT, fit: Fit::Whole, soft: true }
    }

    pub fn mark(&self) -> u64 {
        let mut hasher = std::hash::DefaultHasher::new();
        self.hash(&mut hasher);
        hasher.finish()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Turn {
    Seen,
    Near(u32),
    Ahead,
    Check,
}

const MISSING: [&str; 3] = ["questionmark", "na_series", "na.gif"];

pub fn real(url: &str) -> bool {
    !url.is_empty() && {
        let url = url.to_ascii_lowercase();
        !MISSING.iter().any(|name| url.contains(name))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_go_up_to_the_next_step() {
        let want = Want::new("a".into(), 158., 237., Fit::Fill);
        assert_eq!((want.width, want.height), (160, 256));
        let want = Want::new("a".into(), 159.6, 256., Fit::Fill);
        assert_eq!((want.width, want.height), (160, 256));
        let want = Want::new("a".into(), 9000., 0., Fit::Fill);
        assert_eq!((want.width, want.height), (2560, 32));
        let want = Want::new("a".into(), f32::NAN, f32::INFINITY, Fit::Fill);
        assert_eq!((want.width, want.height), (32, 2560));
    }

    #[test]
    fn what_is_seen_comes_first() {
        let mut turns = [Turn::Check, Turn::Ahead, Turn::Near(900), Turn::Seen, Turn::Near(20)];
        turns.sort();
        assert_eq!(turns, [Turn::Seen, Turn::Near(20), Turn::Near(900), Turn::Ahead, Turn::Check]);
    }

    #[test]
    fn stand_in_pictures_count_as_none() {
        assert!(real("https://cdn.example/images/characters/1.jpg"));
        assert!(!real("https://cdn.example/images/QuestionMark_23.gif?s=1"));
        assert!(!real("https://cdn.example/img/na_series.gif"));
        assert!(!real(""));
    }
}
