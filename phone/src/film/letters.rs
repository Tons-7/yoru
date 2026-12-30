use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use anyhow::Result;
use log::warn;

use super::av::Line;
use super::paint::bounds;
use super::phone::Phone;
use super::piece::Piece;
use super::rules::{Area, fitted};
use super::titles::Titles;
use super::tones::Tones;

const REST: Duration = Duration::from_millis(500);

pub struct Script {
    pub header: Vec<u8>,
    pub own_order: bool,
    pub japanese: bool,
    pub fonts: Vec<(String, Vec<u8>)>,
    pub film: Option<Tones>,
    pub size: (u32, u32),
    pub shown: (u32, u32),
}

struct Desk<W> {
    script: Option<Script>,
    lines: Vec<Line>,
    window: Option<W>,
    moved: bool,
    at: f64,
    due: bool,
    quit: bool,
}

pub struct Letters<P: Phone> {
    desk: Mutex<Desk<P::Window>>,
    change: Condvar,
}

struct Page<P: Phone> {
    titles: Option<Titles>,
    window: Option<P::Window>,
    size: (u32, u32),
    shown: (u32, u32),
    pieces: Vec<Piece>,
    corner: (i32, i32),
    painted: Area,
}

fn whole_ms(seconds: f64) -> i64 {
    (seconds * 1000.).round() as i64
}

fn begun(script: &Script) -> Result<Titles> {
    let mut titles = Titles::new()?;
    for (name, bytes) in &script.fonts {
        titles.add_font(name, bytes);
    }
    titles.set_japanese(script.japanese);
    titles.set_film(script.film);
    titles.start(&script.header, script.own_order)?;
    Ok(titles)
}

impl<P: Phone> Letters<P> {
    pub fn new(window: Option<P::Window>) -> Arc<Self> {
        let desk = Desk { script: None, lines: Vec::new(), window, moved: true, at: 0., due: false, quit: false };
        Arc::new(Self { desk: Mutex::new(desk), change: Condvar::new() })
    }

    fn lock(&self) -> MutexGuard<'_, Desk<P::Window>> {
        self.desk.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn tell(&self, change: impl FnOnce(&mut Desk<P::Window>)) {
        change(&mut self.lock());
        self.change.notify_all();
    }

    pub fn start(&self, script: Script) {
        self.tell(|desk| desk.script = Some(script));
    }

    pub fn add(&self, lines: Vec<Line>) {
        if !lines.is_empty() {
            self.tell(|desk| desk.lines.extend(lines));
        }
    }

    pub fn show(&self, at: f64) {
        self.tell(|desk| (desk.at, desk.due) = (at, true));
    }

    pub fn set_window(&self, window: Option<P::Window>) {
        self.tell(|desk| (desk.window, desk.moved) = (window, true));
    }

    pub fn quit(&self) {
        self.tell(|desk| desk.quit = true);
    }

    pub fn work(&self) {
        let mut page = Page::<P> {
            titles: None,
            window: None,
            size: (0, 0),
            shown: (0, 0),
            pieces: Vec::new(),
            corner: (0, 0),
            painted: Area::default(),
        };
        let mut from = (0, 0);
        loop {
            let mut desk = self.lock();
            while !desk.quit && !desk.moved && !desk.due && desk.script.is_none() && desk.lines.is_empty() {
                desk = self.change.wait_timeout(desk, REST).unwrap_or_else(PoisonError::into_inner).0;
            }
            if desk.quit {
                break;
            }
            let (script, lines) = (desk.script.take(), std::mem::take(&mut desk.lines));
            let moved = std::mem::take(&mut desk.moved).then(|| desk.window.clone());
            let at = desk.at;
            desk.due = false;
            drop(desk);
            if let Some(script) = &script {
                (from, page.shown) = (script.size, script.shown);
                page.pieces.clear();
                page.titles = begun(script).inspect_err(|error| warn!("no subtitles: {error:#}")).ok();
            }
            let resized = moved.is_some();
            if let Some(window) = moved {
                page.move_to(window);
            }
            if resized || script.is_some() {
                page.make_room(from);
            }
            page.write(&lines);
            page.draw(at, resized);
        }
        page.pieces.clear();
        page.paint(Area::default());
    }
}

impl<P: Phone> Page<P> {
    fn move_to(&mut self, window: Option<P::Window>) {
        self.size = window.as_ref().map_or((0, 0), P::canvas);
        self.window = window;
        self.painted = Area::new(0, 0, self.size.0, self.size.1);
    }

    fn box_of(&self) -> Area {
        fitted(self.size, self.shown)
    }

    fn make_room(&mut self, from: (u32, u32)) {
        let room = self.box_of();
        if let Some(titles) = &mut self.titles {
            titles.room((room.width(), room.height()), from);
        }
    }

    fn write(&mut self, lines: &[Line]) {
        if let Some(titles) = &mut self.titles {
            for line in lines {
                titles.line(whole_ms(line.at), whole_ms(line.lasts), &line.text);
            }
        }
    }

    fn draw(&mut self, at: f64, again: bool) {
        let room = self.box_of();
        if self.window.is_none() || room.is_empty() {
            return;
        }
        let drawn = self.titles.as_mut().and_then(|titles| titles.draw(whole_ms(at)));
        if drawn.is_none() && !again {
            return;
        }
        if let Some(pieces) = drawn {
            (self.pieces, self.corner) = (pieces, (0, 0));
        }
        let by = (room.left - self.corner.0, room.top - self.corner.1);
        for piece in &mut self.pieces {
            piece.x = piece.x.saturating_add(by.0);
            piece.y = piece.y.saturating_add(by.1);
        }
        self.corner = (room.left, room.top);
        self.paint(bounds(&self.pieces));
    }

    fn paint(&mut self, new: Area) {
        let Some(window) = &self.window else { return };
        let whole = Area::new(0, 0, self.size.0, self.size.1);
        let dirty = self.painted.with(&new).within(&whole);
        if dirty.is_empty() {
            return;
        }
        let pieces = &self.pieces;
        if P::paint(window, dirty, &mut |canvas, area| canvas.repaint(pieces, area)) {
            self.painted = new.within(&whole);
        } else {
            self.painted = whole;
        }
    }
}
