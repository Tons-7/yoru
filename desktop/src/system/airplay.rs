use std::time::{Duration, Instant};

use anyhow::{Context as _, Result};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObject, NSObjectProtocol};
use objc2::{DefinedClass as _, MainThreadMarker, MainThreadOnly, class, define_class, msg_send};
use objc2_app_kit::{NSButton, NSView};
use objc2_foundation::{NSError, NSPoint, NSRect, NSSize, NSString, NSURL};

use super::Post;
use super::web::Area;
use crate::server::tv::{Orders, Phase, Word};

const SCALE: i32 = 600;
const READY: isize = 1;
const FAILED: isize = 2;
const WAITS: isize = 1;
const PLAYS: isize = 2;
const NEAR_END: f64 = 1.5;
const LEFT_AFTER: Duration = Duration::from_secs(4);
const FOUND_WITHIN: Duration = Duration::from_secs(15);
const OPENS_WITHIN: Duration = Duration::from_secs(90);
const NO_TV: &str = "No TV was chosen. Open Cast or AirPlay and pick one.";
const TOO_SLOW: &str = "The TV took too long to open the episode.";

#[repr(C)]
#[derive(Clone, Copy)]
struct Time {
    value: i64,
    scale: i32,
    flags: u32,
    epoch: i64,
}

unsafe impl objc2::Encode for Time {
    const ENCODING: objc2::Encoding = objc2::Encoding::Struct(
        "?",
        &[objc2::Encoding::LongLong, objc2::Encoding::Int, objc2::Encoding::UInt, objc2::Encoding::LongLong],
    );
}

#[link(name = "CoreMedia", kind = "framework")]
unsafe extern "C" {
    fn CMTimeMakeWithSeconds(seconds: f64, scale: i32) -> Time;
    fn CMTimeGetSeconds(time: Time) -> f64;
}

#[link(name = "AVFoundation", kind = "framework")]
unsafe extern "C" {}

#[link(name = "AVKit", kind = "framework")]
unsafe extern "C" {}

pub struct ListClosed;

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "YoruAirPlayEars"]
    #[ivars = Post<ListClosed>]
    struct Listener;

    impl Listener {
        #[unsafe(method(routePickerViewDidEndPresentingRoutes:))]
        fn closes(&self, _: &AnyObject) {
            self.ivars().send(ListClosed);
        }
    }

    unsafe impl NSObjectProtocol for Listener {}
);

fn seconds(time: Time) -> f64 {
    let at = unsafe { CMTimeGetSeconds(time) };
    if at.is_finite() { at } else { 0. }
}

fn button_in(view: &NSView) -> Option<Retained<NSButton>> {
    view.subviews().iter().find_map(|inner| match inner.downcast::<NSButton>() {
        Ok(button) => Some(button),
        Err(inner) => button_in(&inner),
    })
}

pub struct AirPlay {
    host: Retained<NSView>,
    list: Retained<NSView>,
    player: Retained<AnyObject>,
    key: String,
    ends: bool,
    begun: Instant,
    off_since: Option<Instant>,
    was_on: bool,
    _listener: Retained<Listener>,
}

fn at_the_end(was: bool, moves: bool, at: f64, length: f64) -> bool {
    let went_back = moves && at < length - 2. * NEAR_END;
    length > 0. && at >= length - NEAR_END || was && !went_back
}

impl AirPlay {
    pub fn new(window: isize, post: Post<ListClosed>) -> Result<Self> {
        let main = MainThreadMarker::new().context("not on the main thread")?;
        let host = unsafe { Retained::retain(window as *mut NSView) }.context("no window")?;
        let listener = Listener::alloc(main).set_ivars(post);
        let listener: Retained<Listener> = unsafe { msg_send![super(listener), init] };
        let player: Option<Retained<AnyObject>> = unsafe { msg_send![class!(AVPlayer), new] };
        let player = player.context("no player")?;
        let list: Option<Retained<NSView>> = unsafe { msg_send![class!(AVRoutePickerView), new] };
        let list = list.context("no list of TVs")?;
        unsafe {
            let _: () = msg_send![&*player, setAllowsExternalPlayback: true];
            let _: () = msg_send![&*list, setPlayer: &*player];
            let _: () = msg_send![&*list, setDelegate: &*listener];
            let _: () = msg_send![&*list, setRoutePickerButtonBordered: false];
        }
        list.setHidden(true);
        host.addSubview(&list);
        Ok(Self {
            host,
            list,
            player,
            key: String::new(),
            ends: false,
            begun: Instant::now(),
            off_since: None,
            was_on: false,
            _listener: listener,
        })
    }

    pub fn lay(&self, (left, top, width, height): Area) {
        let scale = self.host.window().map_or(1., |window| window.backingScaleFactor());
        let side = |dots: i32| f64::from(dots) / scale;
        let bottom_up = self.host.bounds().size.height - side(top) - side(height);
        let top = if self.host.isFlipped() { side(top) } else { bottom_up };
        self.list.setFrame(NSRect::new(NSPoint::new(side(left), top), NSSize::new(side(width), side(height))));
        self.list.setHidden(false);
    }

    pub fn hide(&self) {
        self.list.setHidden(true);
    }

    pub fn open_list(&self) {
        if let Some(button) = button_in(&self.list) {
            unsafe { button.performClick(None) };
        }
    }

    pub fn on_tv(&self) -> bool {
        unsafe { msg_send![&*self.player, isExternalPlaybackActive] }
    }

    fn set_playing(&self, plays: bool) {
        if plays {
            let _: () = unsafe { msg_send![&*self.player, play] };
        } else {
            let _: () = unsafe { msg_send![&*self.player, pause] };
        }
    }

    fn mute(&self, silent: bool) {
        let _: () = unsafe { msg_send![&*self.player, setMuted: silent] };
    }

    fn jump(&self, to: f64) {
        let to = unsafe { CMTimeMakeWithSeconds(to.max(0.), SCALE) };
        let _: () = unsafe { msg_send![&*self.player, seekToTime: to] };
    }

    fn open(&mut self, orders: &Orders) -> Result<()> {
        let address = NSURL::URLWithString(&NSString::from_str(&orders.url)).context("no address")?;
        let item: Option<Retained<AnyObject>> =
            unsafe { msg_send![class!(AVPlayerItem), playerItemWithURL: &*address] };
        let item = item.context("no episode")?;
        (self.key, self.ends, self.begun, self.off_since) = (orders.key.clone(), false, Instant::now(), None);
        self.mute(!self.on_tv());
        let _: () = unsafe { msg_send![&*self.player, replaceCurrentItemWithPlayerItem: &*item] };
        if orders.at > 0. {
            self.jump(orders.at);
        }
        self.set_playing(true);
        Ok(())
    }

    pub fn follow(&mut self, orders: &Orders) -> Result<()> {
        if orders.over {
            self.stop();
            return Ok(());
        }
        if !orders.url.is_empty() && orders.key != self.key {
            return self.open(orders);
        }
        for order in &orders.orders {
            match order.what.as_str() {
                "play" => self.set_playing(true),
                "pause" => self.set_playing(false),
                "seek" => {
                    self.ends = false;
                    self.jump(order.to);
                }
                _ => {}
            }
        }
        Ok(())
    }

    pub fn stop(&mut self) {
        self.key.clear();
        self.was_on = false;
        self.set_playing(false);
        let none: Option<&AnyObject> = None;
        let _: () = unsafe { msg_send![&*self.player, replaceCurrentItemWithPlayerItem: none] };
    }

    fn lost(&mut self) -> bool {
        if self.on_tv() {
            if !self.was_on {
                self.mute(false);
            }
            (self.was_on, self.off_since) = (true, None);
            return false;
        }
        let since = *self.off_since.get_or_insert_with(Instant::now);
        since.elapsed() > if self.was_on { LEFT_AFTER } else { FOUND_WITHIN }
    }

    pub fn word(&mut self) -> Word {
        let mut word = Word { key: self.key.clone(), volume: -1., ..Word::default() };
        let item: Option<Retained<AnyObject>> = unsafe { msg_send![&*self.player, currentItem] };
        let Some(item) = item.filter(|_| !self.key.is_empty()) else { return word };
        let state: isize = unsafe { msg_send![&*item, status] };
        let now: isize = unsafe { msg_send![&*self.player, timeControlStatus] };
        word.at = seconds(unsafe { msg_send![&*self.player, currentTime] });
        word.length = seconds(unsafe { msg_send![&*item, duration] });
        self.ends = at_the_end(self.ends, [PLAYS, WAITS].contains(&now), word.at, word.length);
        word.phase = match (state, now) {
            (FAILED, _) => Phase::Failed,
            (READY, PLAYS) => Phase::Playing,
            (READY, _) if self.ends => Phase::Ended,
            (READY, WAITS) => Phase::Loading,
            (READY, _) => Phase::Paused,
            _ if self.begun.elapsed() > OPENS_WITHIN => Phase::Failed,
            _ => Phase::Loading,
        };
        if word.phase == Phase::Failed {
            let why: Option<Retained<NSError>> = unsafe { msg_send![&*item, error] };
            word.problem = why.map_or_else(|| TOO_SLOW.into(), |why| why.localizedDescription().to_string());
        } else if state == READY && word.phase != Phase::Ended && self.lost() {
            if self.was_on {
                word.phase = Phase::Left;
            } else {
                (word.phase, word.problem) = (Phase::Failed, NO_TV.into());
            }
        }
        word
    }
}

impl Drop for AirPlay {
    fn drop(&mut self) {
        self.stop();
        let none: Option<&AnyObject> = None;
        let _: () = unsafe { msg_send![&*self.list, setDelegate: none] };
        self.list.removeFromSuperview();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_go_to_apple_and_back() {
        let at = seconds(unsafe { CMTimeMakeWithSeconds(62.5, SCALE) });
        assert!((at - 62.5).abs() < 0.01);
    }

    #[test]
    fn going_back_on_the_tv_takes_the_end_away() {
        assert!(at_the_end(false, true, 1439., 1440.) && !at_the_end(false, true, 1430., 1440.));
        assert!(!at_the_end(true, true, 1200., 1440.));
        assert!(at_the_end(true, true, 1438., 1440.));
        assert!(at_the_end(true, false, 0., 1440.) && at_the_end(true, true, 1440., 0.));
        assert!(!at_the_end(false, true, 0., 0.));
    }

    #[test]
    fn apple_still_has_what_this_uses() {
        for (class, methods) in [
            (
                class!(AVPlayer),
                &[
                    objc2::sel!(setAllowsExternalPlayback:),
                    objc2::sel!(isExternalPlaybackActive),
                    objc2::sel!(seekToTime:),
                    objc2::sel!(setMuted:),
                    objc2::sel!(timeControlStatus),
                    objc2::sel!(currentTime),
                    objc2::sel!(replaceCurrentItemWithPlayerItem:),
                ][..],
            ),
            (class!(AVPlayerItem), &[objc2::sel!(status), objc2::sel!(duration), objc2::sel!(error)][..]),
            (
                class!(AVRoutePickerView),
                &[objc2::sel!(setPlayer:), objc2::sel!(setDelegate:), objc2::sel!(setRoutePickerButtonBordered:)][..],
            ),
        ] {
            for method in methods {
                assert!(class.responds_to(*method), "{class:?} lost {method:?}");
            }
        }
    }
}
