use std::time::Duration;

use super::av::Fed;
use super::paint::Canvas;
use super::rules::{Area, FilmShape};

pub enum Taken {
    Nothing,
    Picture { id: usize, at: f64 },
    End,
}

pub trait Codec: Sized {
    type Window: Clone;

    fn open(film: &FilmShape, window: &Self::Window, own: bool) -> Result<Self, String>;
    fn feed(&mut self, fed: &Fed) -> Result<bool, String>;
    fn finish(&mut self) -> Result<bool, String>;
    fn take(&mut self, most: Duration) -> Result<Taken, String>;
    fn show(&mut self, picture: usize, after: f64) -> Result<(), String>;
    fn skip(&mut self, picture: usize) -> Result<(), String>;
    fn flush(&mut self) -> Result<(), String>;
}

pub trait Phone: Send + Sync + 'static {
    type Window: Clone + PartialEq + Send + 'static;
    type Codec: Codec<Window = Self::Window>;

    const SPEAKER: bool = true;

    fn shape(width: u32, height: u32);
    fn changed();
    fn canvas(window: &Self::Window) -> (u32, u32);
    fn paint(window: &Self::Window, dirty: Area, draw: &mut dyn FnMut(&mut Canvas, Area)) -> bool;
}
