use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use block2::RcBlock;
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
}

#[derive(Default)]
struct Held {
    seen: Mutex<Option<Monitor>>,
    asked: AtomicBool,
}

pub struct Eyes {
    window: isize,
    held: Arc<Held>,
}

impl Held {
    fn look(&self, window: isize) {
        if let Some(main) = MainThreadMarker::new() {
            *self.seen.lock().unwrap_or_else(PoisonError::into_inner) = read(window, main);
        }
        self.asked.store(false, Ordering::Release);
    }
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

fn is_built_in(screen: &NSScreen) -> bool {
    let about = screen.deviceDescription();
    let number = about.objectForKey(ns_string!("NSScreenNumber")).and_then(|number| number.downcast::<NSNumber>().ok());
    number.is_some_and(|number| unsafe { CGDisplayIsBuiltin(number.unsignedIntValue()) } != 0)
}

fn read(window: isize, main: MainThreadMarker) -> Option<Monitor> {
    let windows = NSApplication::sharedApplication(main).windows();
    let own = windows.iter().find(|one| holds(one, window)).and_then(|one| one.screen());
    let screen = own.or_else(|| NSScreen::mainScreen(main))?;
    let rate = rate(&screen);
    if can_hdr(&screen) {
        return Some(Monitor::over_paper(rate, screen.maximumExtendedDynamicRangeColorComponentValue()));
    }
    let hdr = if is_built_in(&screen) { Hdr::Cannot } else { Hdr::Off };
    Some(Monitor { hdr, ..Monitor::plain(rate) })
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
