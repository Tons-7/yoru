use std::cell::Cell;
use std::io;
use std::ptr::NonNull;
use std::rc::Rc;

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::{NSObjectProtocol, ProtocolObject};
use objc2_app_kit::{NSView, NSWorkspace, NSWorkspaceAccessibilityDisplayOptionsDidChangeNotification};
use objc2_foundation::{
    NSCurrentLocaleDidChangeNotification, NSDateFormatter, NSLocale, NSNotification, NSNotificationCenter, NSString,
};

use super::super::{News, post};
use super::{Comfort, counts_to_24};

type Ear = (Retained<NSNotificationCenter>, Retained<ProtocolObject<dyn NSObjectProtocol>>);

pub struct Follower([Ear; 2]);

pub fn minimised(window: isize) -> bool {
    let view = unsafe { (window as *const NSView).as_ref() };
    view.and_then(|view| view.window()).is_some_and(|window| window.isMiniaturized())
}

fn day_clock() -> Option<bool> {
    let hours = NSString::from_str("j");
    let pattern = NSDateFormatter::dateFormatFromTemplate_options_locale(&hours, 0, Some(&NSLocale::currentLocale()))?;
    Some(counts_to_24(&pattern.to_string().replace('k', "H")))
}

pub fn now() -> Comfort {
    let screen = NSWorkspace::sharedWorkspace();
    let usual = Comfort::default();
    Comfort {
        still: screen.accessibilityDisplayShouldReduceMotion(),
        contrast: screen.accessibilityDisplayShouldIncreaseContrast(),
        day_clock: day_clock().unwrap_or(usual.day_clock),
        ..usual
    }
}

pub fn follow(read: fn() -> Comfort) -> io::Result<(Follower, News<Comfort>)> {
    let (post, news) = post();
    let last = Rc::new(Cell::new(read()));
    let looks = RcBlock::new(move |_: NonNull<NSNotification>| {
        let now = read();
        if last.replace(now) != now {
            post.send(now);
        }
    });
    let ears = unsafe {
        let screen = NSWorkspace::sharedWorkspace().notificationCenter();
        [
            (screen, NSWorkspaceAccessibilityDisplayOptionsDidChangeNotification),
            (NSNotificationCenter::defaultCenter(), NSCurrentLocaleDidChangeNotification),
        ]
        .map(|(center, name)| {
            let ear = center.addObserverForName_object_queue_usingBlock(Some(name), None, None, &looks);
            (center, ear)
        })
    };
    Ok((Follower(ears), news))
}

impl Drop for Follower {
    fn drop(&mut self) {
        for (center, ear) in &self.0 {
            unsafe { center.removeObserver((**ear).as_ref()) };
        }
    }
}
