use std::ptr;

use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2_app_kit::{NSApplication, NSEvent, NSScreen, NSView, NSWindow};
use objc2_foundation::{NSPoint, NSRect, NSSize};

use super::{Spot, nearest};

fn ceiling(main: MainThreadMarker) -> Option<f64> {
    let first = NSScreen::screens(main).firstObject()?.frame();
    Some(first.origin.y + first.size.height)
}

fn of(rect: NSRect, ceiling: f64) -> Spot {
    Spot {
        left: rect.origin.x as f32,
        top: (ceiling - rect.origin.y - rect.size.height) as f32,
        wide: rect.size.width as f32,
        tall: rect.size.height as f32,
    }
}

fn own_view(window: &NSWindow, wanted: *const NSView) -> Option<Retained<NSView>> {
    let whole = window.contentView()?;
    if ptr::eq(&*whole, wanted) {
        return Some(whole);
    }
    whole.subviews().iter().find(|part| ptr::eq(&**part, wanted))
}

fn frame(main: MainThreadMarker, view: isize) -> Option<(Retained<NSWindow>, NSRect, NSRect)> {
    NSApplication::sharedApplication(main).windows().iter().find_map(|window| {
        let view = own_view(&window, view as *const NSView)?;
        let inner = window.convertRectToScreen(view.convertRect_toView(view.bounds(), None));
        let outer = window.frame();
        Some((window, outer, inner))
    })
}

pub fn spot(window: isize) -> Option<Spot> {
    let main = MainThreadMarker::new()?;
    let (_, _, inner) = frame(main, window)?;
    Some(of(inner, ceiling(main)?))
}

pub fn put(window: isize, spot: Spot) {
    let Some(main) = MainThreadMarker::new() else { return };
    let Some(ceiling) = ceiling(main) else { return };
    let Some((window, outer, inner)) = frame(main, window) else { return };
    let corner = NSPoint::new(
        spot.left as f64 + outer.origin.x - inner.origin.x,
        ceiling - spot.bottom() as f64 + outer.origin.y - inner.origin.y,
    );
    let size = NSSize::new(
        spot.wide as f64 + outer.size.width - inner.size.width,
        spot.tall as f64 + outer.size.height - inner.size.height,
    );
    window.setFrame_display(NSRect::new(corner, size), true);
}

pub fn stay(window: isize) {
    let found = MainThreadMarker::new().and_then(|main| frame(main, window));
    if let Some((window, _, _)) = found {
        window.setHidesOnDeactivate(false);
    }
}

pub fn pointer() -> Option<(f32, f32)> {
    let ceiling = ceiling(MainThreadMarker::new()?)?;
    let at = NSEvent::mouseLocation();
    Some((at.x as f32, (ceiling - at.y) as f32))
}

pub fn room(at: (f32, f32)) -> Option<Spot> {
    let main = MainThreadMarker::new()?;
    let ceiling = ceiling(main)?;
    let screens = NSScreen::screens(main);
    let all: Vec<_> = screens.iter().map(|screen| of(screen.frame(), ceiling)).collect();
    let under = screens.iter().nth(nearest(&all, at)?)?;
    Some(of(under.visibleFrame(), ceiling))
}
