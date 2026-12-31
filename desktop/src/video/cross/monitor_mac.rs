use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::NSObjectProtocol;
use objc2::{MainThreadMarker, sel};
use objc2_app_kit::{NSApplication, NSScreen, NSView, NSWindow};
use objc2_foundation::{NSNumber, NSOperationQueue, ns_string};
use raw_window_handle::RawDisplayHandle;

use super::super::monitor_facts::{Hdr, LOOK_AGAIN, Monitor};
use super::LOOK_SOON;

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGDisplayIsBuiltin(screen: u32) -> u32;
    fn CGDisplayCopyDisplayMode(screen: u32) -> *const c_void;
    fn CGDisplayCopyAllDisplayModes(screen: u32, options: *const c_void) -> *const c_void;
    fn CGDisplayModeGetWidth(mode: *const c_void) -> usize;
    fn CGDisplayModeGetHeight(mode: *const c_void) -> usize;
    fn CGDisplayModeGetRefreshRate(mode: *const c_void) -> f64;
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFArrayGetCount(all: *const c_void) -> isize;
    fn CFArrayGetValueAtIndex(all: *const c_void, at: isize) -> *const c_void;
    fn CFRelease(one: *const c_void);
}

#[derive(Default)]
struct Held {
    seen: Mutex<Option<Monitor>>,
    best: Mutex<Option<(u32, f64, f64)>>,
    asked: AtomicBool,
}

pub struct Eyes {
    window: isize,
    held: Arc<Held>,
}

impl Held {
    fn look(&self, window: isize) {
        if let Some(main) = MainThreadMarker::new() {
            let seen = screen_of(window, main).map(|screen| {
                let seen = read(&screen);
                Monitor { best: number(&screen).map_or(0., |id| self.best_of(id, seen.rate)), ..seen }
            });
            *self.seen.lock().unwrap_or_else(PoisonError::into_inner) = seen;
        }
        self.asked.store(false, Ordering::Release);
    }

    fn best_of(&self, id: u32, rate: f64) -> f64 {
        let mut kept = self.best.lock().unwrap_or_else(PoisonError::into_inner);
        match *kept {
            Some((known, then, best)) if known == id && then == rate => best,
            _ => {
                let best = best_rate(id);
                *kept = Some((id, rate, best));
                best
            }
        }
    }
}

fn best_rate(id: u32) -> f64 {
    let size = |mode| unsafe { (CGDisplayModeGetWidth(mode), CGDisplayModeGetHeight(mode)) };
    let now = unsafe { CGDisplayCopyDisplayMode(id) };
    if now.is_null() {
        return 0.;
    }
    let own = size(now);
    unsafe { CFRelease(now) };
    let all = unsafe { CGDisplayCopyAllDisplayModes(id, std::ptr::null()) };
    if all.is_null() {
        return 0.;
    }
    let modes = (0..unsafe { CFArrayGetCount(all) }).map(|at| unsafe { CFArrayGetValueAtIndex(all, at) });
    let best = modes
        .filter(|mode| !mode.is_null() && size(*mode) == own)
        .map(|mode| unsafe { CGDisplayModeGetRefreshRate(mode) })
        .fold(0., f64::max);
    unsafe { CFRelease(all) };
    best
}

fn holds(window: &NSWindow, wanted: isize) -> bool {
    let same = |view: &NSView| std::ptr::from_ref(view) as isize == wanted;
    window.contentView().is_some_and(|content| same(&content) || content.subviews().iter().any(|view| same(&view)))
}

fn rate(screen: &NSScreen) -> f64 {
    if screen.respondsToSelector(sel!(minimumRefreshInterval)) && screen.minimumRefreshInterval() > 0. {
        return 1. / screen.minimumRefreshInterval();
    }
    match screen.respondsToSelector(sel!(maximumFramesPerSecond)) {
        true => screen.maximumFramesPerSecond() as f64,
        false => 0.,
    }
}

fn can_hdr(screen: &NSScreen) -> bool {
    screen.respondsToSelector(sel!(maximumPotentialExtendedDynamicRangeColorComponentValue))
        && screen.maximumPotentialExtendedDynamicRangeColorComponentValue() > 1.
}

fn number(screen: &NSScreen) -> Option<u32> {
    let about = screen.deviceDescription();
    let number = about.objectForKey(ns_string!("NSScreenNumber"))?.downcast::<NSNumber>().ok()?;
    Some(number.unsignedIntValue())
}

fn is_built_in(screen: &NSScreen) -> bool {
    number(screen).is_some_and(|number| unsafe { CGDisplayIsBuiltin(number) } != 0)
}

fn screen_of(window: isize, main: MainThreadMarker) -> Option<Retained<NSScreen>> {
    let windows = NSApplication::sharedApplication(main).windows();
    let own = windows.iter().find(|one| holds(one, window)).and_then(|one| one.screen());
    own.or_else(|| NSScreen::mainScreen(main))
}

fn read(screen: &NSScreen) -> Monitor {
    let rate = rate(screen);
    if can_hdr(screen) {
        return Monitor::over_paper(rate, screen.maximumExtendedDynamicRangeColorComponentValue());
    }
    let hdr = if is_built_in(screen) { Hdr::Cannot } else { Hdr::Off };
    Monitor { hdr, ..Monitor::plain(rate) }
}

impl Eyes {
    pub fn new(window: isize, _: Option<RawDisplayHandle>) -> Self {
        let held = Arc::new(Held::default());
        held.look(window);
        Self { window, held }
    }

    pub fn pause(&self, seen: Option<&Monitor>) -> Duration {
        if seen.is_some_and(|screen| screen.hdr == Hdr::On) { LOOK_SOON } else { LOOK_AGAIN }
    }

    pub fn look(&mut self) -> Option<Monitor> {
        if !self.held.asked.swap(true, Ordering::AcqRel) {
            let (window, held) = (self.window, self.held.clone());
            let look = RcBlock::new(move || held.look(window));
            unsafe { NSOperationQueue::mainQueue().addOperationWithBlock(&look) };
        }
        *self.held.seen.lock().unwrap_or_else(PoisonError::into_inner)
    }
}
