#[path = "desk_linux.rs"]
mod desk;

use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use raw_window_handle::RawDisplayHandle;
use x11rb::connection::Connection as _;
use x11rb::protocol::randr::{ConnectionExt as _, ModeFlag, ModeInfo};
use x11rb::protocol::xproto::ConnectionExt as _;
use x11rb::rust_connection::RustConnection;

use super::super::monitor_facts::{LOOK_AGAIN, Monitor};
use super::LOOK_SOON;
use desk::Told;

static SPOT: Mutex<Option<[f32; 4]>> = Mutex::new(None);

#[derive(Clone, Copy, Debug, PartialEq)]
struct Lit {
    left: i32,
    top: i32,
    width: i32,
    height: i32,
    rate: f64,
    best: f64,
    first: bool,
}

struct Xorg {
    line: RustConnection,
    root: u32,
    window: Option<u32>,
}

enum Way {
    Wayland(Told),
    Xorg(Xorg),
}

pub struct Eyes {
    window: Option<u32>,
    way: Option<Way>,
}

pub fn follow(spot: Option<[f32; 4]>) {
    *SPOT.lock().unwrap_or_else(PoisonError::into_inner) = spot;
}

fn rate(mode: &ModeInfo) -> f64 {
    let half = if mode.mode_flags.contains(ModeFlag::INTERLACE) { 0.5 } else { 1. };
    let twice = if mode.mode_flags.contains(ModeFlag::DOUBLE_SCAN) { 2. } else { 1. };
    let dots = mode.htotal as f64 * mode.vtotal as f64 * half * twice;
    if dots > 0. { mode.dot_clock as f64 / dots } else { 0. }
}

fn best_rate(all: &[ModeInfo], offered: &[u32], now: &ModeInfo) -> f64 {
    let same = |mode: &&ModeInfo| offered.contains(&mode.id) && (mode.width, mode.height) == (now.width, now.height);
    all.iter().filter(same).map(rate).fold(0., f64::max)
}

fn under(screens: &[Lit], spot: Option<(i32, i32)>) -> Option<Lit> {
    let holds = |screen: &&Lit| {
        spot.is_some_and(|(x, y)| {
            (screen.left..screen.left + screen.width).contains(&x)
                && (screen.top..screen.top + screen.height).contains(&y)
        })
    };
    let fastest = || screens.iter().max_by(|one, other| one.rate.total_cmp(&other.rate));
    screens.iter().find(holds).or_else(|| screens.iter().find(|screen| screen.first)).or_else(fastest).copied()
}

impl Xorg {
    fn open(window: Option<u32>) -> Option<Self> {
        let (line, screen) = x11rb::connect(None).ok()?;
        let root = line.setup().roots.get(screen)?.root;
        Some(Self { line, root, window })
    }

    fn middle(&self) -> Option<(i32, i32)> {
        let window = self.window?;
        let size = self.line.get_geometry(window).ok()?.reply().ok()?;
        let place = self.line.translate_coordinates(window, self.root, 0, 0).ok()?.reply().ok()?;
        Some((place.dst_x as i32 + size.width as i32 / 2, place.dst_y as i32 + size.height as i32 / 2))
    }

    fn screens(&self) -> Option<Vec<Lit>> {
        let all = self.line.randr_get_screen_resources_current(self.root).ok()?.reply().ok()?;
        let first = self.line.randr_get_output_primary(self.root).ok()?.reply().map_or(0, |first| first.output);
        let lit = |crtc: &u32| {
            let about = self.line.randr_get_crtc_info(*crtc, x11rb::CURRENT_TIME).ok()?.reply().ok()?;
            let mode = all.modes.iter().find(|mode| mode.id == about.mode)?;
            let output = about
                .outputs
                .first()
                .and_then(|output| self.line.randr_get_output_info(*output, all.config_timestamp).ok()?.reply().ok());
            Some(Lit {
                best: output.map_or(0., |output| best_rate(&all.modes, &output.modes, mode)),
                left: about.x as i32,
                top: about.y as i32,
                width: about.width as i32,
                height: about.height as i32,
                rate: rate(mode),
                first: about.outputs.contains(&first),
            })
        };
        Some(all.crtcs.iter().filter_map(lit).collect())
    }
}

impl Way {
    fn look(&self) -> Option<Monitor> {
        match self {
            Self::Wayland(told) => told.at(*SPOT.lock().unwrap_or_else(PoisonError::into_inner)),
            Self::Xorg(xorg) => under(&xorg.screens()?, xorg.middle())
                .map(|screen| Monitor { best: screen.best, ..Monitor::plain(screen.rate) }),
        }
    }
}

fn is_wayland(window: isize, display: Option<RawDisplayHandle>) -> bool {
    let named = || std::env::var_os("WAYLAND_DISPLAY").is_some_and(|name| !name.is_empty());
    matches!(display, Some(RawDisplayHandle::Wayland(_))) || display.is_none() && window == 0 && named()
}

impl Eyes {
    pub fn new(window: isize, display: Option<RawDisplayHandle>) -> Self {
        let way = is_wayland(window, display).then(|| Way::Wayland(Told::get()));
        Self { window: u32::try_from(window).ok().filter(|window| *window != 0), way }
    }

    pub fn look(&mut self) -> Option<Monitor> {
        if self.way.is_none() {
            self.way = Xorg::open(self.window).map(Way::Xorg);
        }
        let seen = self.way.as_ref()?.look();
        if seen.is_none() && matches!(self.way, Some(Way::Xorg(_))) {
            self.way = None;
        }
        seen
    }

    pub fn pause(&self, _: Option<&Monitor>) -> Duration {
        if matches!(self.way, Some(Way::Wayland(_))) { LOOK_SOON } else { LOOK_AGAIN }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lit(left: i32, rate: f64, first: bool) -> Lit {
        Lit { left, top: 0, width: 1920, height: 1080, rate, best: 0., first }
    }

    #[test]
    fn the_fastest_mode_of_the_same_size_is_the_best() {
        let mode = |id, width, dot_clock| ModeInfo {
            id,
            width,
            height: 1000,
            dot_clock,
            htotal: 1000,
            vtotal: 1000,
            ..Default::default()
        };
        let all = [mode(1, 2000, 60_000_000), mode(2, 2000, 144_000_000), mode(3, 800, 240_000_000)];
        let all = [all[0], all[1], all[2], mode(4, 2000, 300_000_000)];
        assert_eq!(best_rate(&all, &[1, 2, 3], &all[0]), 144.);
        assert_eq!(best_rate(&all, &[], &all[0]), 0.);
    }

    #[test]
    fn the_screen_under_the_window_counts() {
        let under = |screens: &[Lit], spot| under(screens, spot).map(|screen| screen.rate);
        let two = [lit(0, 60., true), lit(1920, 144., false)];
        assert_eq!(under(&two, Some((2500, 500))), Some(144.));
        assert_eq!(under(&two, Some((100, 500))), Some(60.));
        assert_eq!(under(&two, None), Some(60.));
        assert_eq!(under(&[lit(0, 60., false), lit(1920, 144., false)], Some((-5, 0))), Some(144.));
        assert_eq!(under(&[], None), None);
    }

    #[test]
    fn a_television_keeps_its_exact_rate() {
        let mode = ModeInfo { dot_clock: 148_351_648, htotal: 2200, vtotal: 1125, ..Default::default() };
        assert!((rate(&mode) - 59.94).abs() < 0.001);
        let woven = ModeInfo { mode_flags: ModeFlag::INTERLACE, dot_clock: 74_175_824, ..mode };
        assert!((rate(&woven) - 59.94).abs() < 0.001);
        assert_eq!(rate(&ModeInfo { htotal: 0, ..mode }), 0.);
    }
}
