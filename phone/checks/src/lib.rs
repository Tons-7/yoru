#![cfg(test)]
#![allow(dead_code)]

#[path = "../../src/film/av.rs"]
mod av;
#[path = "../../../desktop/src/video/choose.rs"]
mod choose;
#[path = "../../../desktop/src/video/clock.rs"]
mod clock;
#[path = "../../src/film/engine.rs"]
mod engine;
#[path = "../../src/film/letters.rs"]
mod letters;
#[path = "../../src/film/own.rs"]
mod own;
#[path = "../../src/film/paint.rs"]
mod paint;
#[path = "../../src/film/pattern.rs"]
mod pattern;
#[path = "../../src/film/phone.rs"]
mod phone;
#[path = "../../../desktop/src/video/piece.rs"]
mod piece;
#[path = "../../src/film/pretend.rs"]
mod pretend;
#[path = "../../src/film/rules.rs"]
mod rules;
#[path = "../../../desktop/src/video/sound.rs"]
mod sound;
#[path = "../../../desktop/src/video/titles.rs"]
mod titles;
#[path = "../../../desktop/src/video/tones.rs"]
mod tones;

mod film;
mod script;
mod stage;

#[derive(Clone, Debug, Default)]
pub struct State {
    pub open: bool,
    pub playing: bool,
    pub waiting: bool,
    pub at_ms: i64,
    pub length_ms: i64,
    pub late: u64,
    pub dropped: u64,
    pub title: String,
    pub trouble: Option<String>,
}
