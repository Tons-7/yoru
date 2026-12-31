use std::time::{Duration, Instant};

use raw_window_handle::RawDisplayHandle;

#[cfg(target_os = "linux")]
pub use eyes::follow;

use super::monitor_facts::Monitor;

#[cfg_attr(target_os = "macos", path = "monitor_mac.rs")]
#[cfg_attr(target_os = "android", path = "monitor_android.rs")]
#[cfg_attr(not(any(target_os = "macos", target_os = "android")), path = "monitor_linux.rs")]
mod eyes;

use eyes::Eyes;

const LOOK_SOON: Duration = Duration::from_millis(100);

pub struct Watch {
    eyes: Eyes,
    seen: Option<Monitor>,
    next: Option<Instant>,
}

impl Watch {
    pub fn new(window: isize, display: Option<RawDisplayHandle>) -> Self {
        Self { eyes: Eyes::new(window, display), seen: None, next: None }
    }

    pub fn check(&mut self) -> Option<Monitor> {
        let now = Instant::now();
        if self.next.is_none_or(|next| now >= next) {
            self.seen = self.eyes.look();
            self.next = Some(now + self.eyes.pause(self.seen.as_ref()));
        }
        self.seen
    }
}

#[cfg(test)]
mod tests {
    use super::super::monitor_facts::Hdr;
    use super::*;

    #[test]
    fn a_screen_says_how_fast_it_is_and_whether_it_shows_hdr() {
        let mut watch = Watch::new(0, None);
        if let Some(screen) = watch.check() {
            assert_eq!(screen.bright().is_some(), screen.hdr == Hdr::On);
            assert!((0. ..1000.).contains(&screen.rate), "{screen:?}");
            assert_eq!(watch.check(), Some(screen));
        }
    }
}
