use std::time::Duration;

use super::film::Bright;

pub const LOOK_AGAIN: Duration = Duration::from_millis(500);
pub const USUAL_WHITE: f64 = 200.;
pub const USUAL_PEAK: f64 = 1000.;
const MOST: f64 = 10000.;
#[cfg(any(test, not(windows)))]
pub const PAPER: f64 = 203.;
#[cfg(any(test, not(windows)))]
const HEADROOM_STEPS: f64 = 24.;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hdr {
    On,
    Off,
    Cannot,
    Refused,
    Unsure,
}

impl Hdr {
    pub fn words(self) -> &'static str {
        match self {
            Self::On => "On",
            Self::Off if cfg!(windows) => "HDR is off in Windows: press Win + Alt + B to turn it on.",
            Self::Off if cfg!(target_os = "macos") => {
                "HDR is off. If this screen has it, turn it on in System Settings, Displays."
            }
            Self::Off => "HDR is off. If this screen has it, turn it on in the display settings.",
            Self::Cannot => "This screen can't show HDR.",
            Self::Refused => "The graphics driver doesn't offer HDR to Yoru.",
            Self::Unsure if cfg!(target_os = "linux") => {
                "HDR needs a Wayland desktop that supports it, such as KDE Plasma or GNOME."
            }
            Self::Unsure => "The system doesn't say if this screen can show HDR.",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Monitor {
    pub hdr: Hdr,
    pub white: f64,
    pub peak: f64,
    pub whole: f64,
    pub rate: f64,
    pub best: f64,
}

pub fn sane(nits: f64, usual: f64) -> f64 {
    if nits.is_finite() && nits > 0. { nits.min(MOST) } else { usual }
}

impl Monitor {
    pub fn bright(&self) -> Option<Bright> {
        (self.hdr == Hdr::On).then_some(Bright { white: self.white, peak: self.peak.max(self.white) })
    }
}

#[cfg(any(test, not(windows)))]
impl Monitor {
    pub fn plain(rate: f64) -> Self {
        let rate = sane(rate, 0.);
        Self { hdr: Hdr::Unsure, white: USUAL_WHITE, peak: USUAL_PEAK, whole: USUAL_PEAK, rate, best: 0. }
    }

    pub fn over_paper(rate: f64, headroom: f64) -> Self {
        let whole_steps = (sane(headroom, 1.).max(1.).log2() * HEADROOM_STEPS + 1e-6).floor();
        let peak = (PAPER * (whole_steps / HEADROOM_STEPS).exp2()).min(MOST);
        Self { hdr: Hdr::On, white: PAPER, peak, whole: peak, ..Self::plain(rate) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_an_hdr_screen_is_bright() {
        let screen = Monitor { hdr: Hdr::Off, white: 200., peak: 600., whole: 400., rate: 60., best: 0. };
        for hdr in [Hdr::Off, Hdr::Cannot, Hdr::Unsure] {
            assert_eq!(Monitor { hdr, ..screen }.bright(), None);
        }
        let on = Monitor { hdr: Hdr::On, ..screen };
        assert_eq!(on.bright(), Some(Bright { white: 200., peak: 600. }));
        assert_eq!(Monitor { peak: 100., ..on }.bright(), Some(Bright { white: 200., peak: 200. }));
    }

    #[test]
    fn small_changes_of_the_headroom_do_not_repaint_the_film() {
        let peak = |headroom: f64| Monitor::over_paper(60., headroom).peak;
        assert_eq!([peak(1.), peak(2.), peak(16.)], [203., 406., 3248.]);
        assert_eq!(peak(2.01), peak(2.05));
        assert_ne!(peak(2.), peak(2.1));
        for headroom in (0..2000).map(|at| 1. + at as f64 / 100.) {
            let share = peak(headroom) / PAPER / headroom;
            assert!((0.97..=1.0001).contains(&share), "{headroom}: {share}");
        }
        assert_eq!([peak(0.), peak(-3.), peak(f64::NAN), peak(0.5)], [203.; 4]);
        assert_eq!(peak(1e9), MOST);
    }

    #[test]
    fn every_answer_about_hdr_has_words() {
        for hdr in [Hdr::On, Hdr::Off, Hdr::Cannot, Hdr::Refused, Hdr::Unsure] {
            assert!((2..=80).contains(&hdr.words().len()), "{hdr:?}");
        }
    }

    #[test]
    fn missing_or_silly_brightness_falls_back() {
        assert_eq!([sane(0., 1000.), sane(f64::NAN, 200.), sane(-5., 200.)], [1000., 200., 200.]);
        assert_eq!([sane(603., 1000.), sane(1e9, 1000.)], [603., MOST]);
    }
}
