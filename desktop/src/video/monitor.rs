use std::time::{Duration, Instant};

use windows::Win32::Devices::Display::{
    DISPLAYCONFIG_DEVICE_INFO_GET_SDR_WHITE_LEVEL, DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME,
    DISPLAYCONFIG_DEVICE_INFO_HEADER, DISPLAYCONFIG_MODE_INFO, DISPLAYCONFIG_PATH_INFO, DISPLAYCONFIG_SDR_WHITE_LEVEL,
    DISPLAYCONFIG_SOURCE_DEVICE_NAME, DisplayConfigGetDeviceInfo, GetDisplayConfigBufferSizes, QDC_ONLY_ACTIVE_PATHS,
    QueryDisplayConfig,
};
use windows::Win32::Foundation::{ERROR_SUCCESS, HWND};
use windows::Win32::Graphics::Dxgi::Common::DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020;
use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, DXGI_OUTPUT_DESC1, IDXGIFactory1, IDXGIOutput6};
use windows::Win32::Graphics::Gdi::{HMONITOR, MONITOR_DEFAULTTONEAREST, MonitorFromWindow};
use windows::core::Interface;

use super::film::Bright;

const LOOK_AGAIN: Duration = Duration::from_millis(500);
const USUAL_WHITE: f64 = 200.;
const USUAL_PEAK: f64 = 1000.;
const MOST: f64 = 10000.;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Monitor {
    pub hdr: bool,
    pub white: f64,
    pub peak: f64,
    pub whole: f64,
    pub rate: f64,
}

pub struct Watch {
    window: isize,
    factory: Option<IDXGIFactory1>,
    output: Option<(HMONITOR, DXGI_OUTPUT_DESC1)>,
    seen: Option<Monitor>,
    next: Option<Instant>,
}

unsafe impl Send for Watch {}

fn sane(nits: f64, usual: f64) -> f64 {
    if nits.is_finite() && nits > 0. { nits.min(MOST) } else { usual }
}

fn header(path: &DISPLAYCONFIG_PATH_INFO, source: bool, size: usize) -> DISPLAYCONFIG_DEVICE_INFO_HEADER {
    let (kind, adapter, id) = if source {
        (DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME, path.sourceInfo.adapterId, path.sourceInfo.id)
    } else {
        (DISPLAYCONFIG_DEVICE_INFO_GET_SDR_WHITE_LEVEL, path.targetInfo.adapterId, path.targetInfo.id)
    };
    DISPLAYCONFIG_DEVICE_INFO_HEADER { r#type: kind, size: size as u32, adapterId: adapter, id }
}

fn paths() -> Vec<DISPLAYCONFIG_PATH_INFO> {
    let (mut paths, mut modes) = (0, 0);
    if unsafe { GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut paths, &mut modes) } != ERROR_SUCCESS {
        return Vec::new();
    }
    let mut found = vec![DISPLAYCONFIG_PATH_INFO::default(); paths as usize];
    let mut room = vec![DISPLAYCONFIG_MODE_INFO::default(); modes as usize];
    let asked = unsafe {
        QueryDisplayConfig(QDC_ONLY_ACTIVE_PATHS, &mut paths, found.as_mut_ptr(), &mut modes, room.as_mut_ptr(), None)
    };
    found.truncate(if asked == ERROR_SUCCESS { paths as usize } else { 0 });
    found
}

fn is_on(path: &DISPLAYCONFIG_PATH_INFO, screen: &[u16; 32]) -> bool {
    let mut name = DISPLAYCONFIG_SOURCE_DEVICE_NAME {
        header: header(path, true, size_of::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>()),
        ..Default::default()
    };
    unsafe { DisplayConfigGetDeviceInfo(&mut name.header) == 0 && name.viewGdiDeviceName == *screen }
}

fn rate(path: &DISPLAYCONFIG_PATH_INFO) -> f64 {
    let rate = path.targetInfo.refreshRate;
    if rate.Denominator == 0 { 0. } else { rate.Numerator as f64 / rate.Denominator as f64 }
}

fn white(path: Option<&DISPLAYCONFIG_PATH_INFO>) -> f64 {
    let level = path.and_then(|path| {
        let mut level = DISPLAYCONFIG_SDR_WHITE_LEVEL {
            header: header(path, false, size_of::<DISPLAYCONFIG_SDR_WHITE_LEVEL>()),
            ..Default::default()
        };
        unsafe { DisplayConfigGetDeviceInfo(&mut level.header) == 0 }.then_some(level.SDRWhiteLevel)
    });
    sane(level.unwrap_or(0) as f64 * 80. / 1000., USUAL_WHITE)
}

fn output(factory: &IDXGIFactory1, monitor: HMONITOR) -> Option<DXGI_OUTPUT_DESC1> {
    let cards = (0..).map_while(|at| unsafe { factory.EnumAdapters1(at) }.ok());
    cards
        .flat_map(|card| (0..).map_while(move |at| unsafe { card.EnumOutputs(at) }.ok()))
        .filter_map(|output| unsafe { output.cast::<IDXGIOutput6>().ok()?.GetDesc1().ok() })
        .find(|about| about.Monitor == monitor)
}

fn read(about: &DXGI_OUTPUT_DESC1) -> Monitor {
    let hdr = about.ColorSpace == DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020;
    let peak = sane(about.MaxLuminance as f64, USUAL_PEAK);
    let path = paths().into_iter().find(|path| is_on(path, &about.DeviceName));
    Monitor {
        hdr,
        white: if hdr { white(path.as_ref()) } else { USUAL_WHITE },
        peak,
        whole: sane(about.MaxFullFrameLuminance as f64, peak),
        rate: path.as_ref().map_or(0., rate),
    }
}

impl Monitor {
    pub fn bright(&self) -> Option<Bright> {
        self.hdr.then_some(Bright { white: self.white, peak: self.peak.max(self.white) })
    }
}

impl Watch {
    pub fn new(window: isize) -> Self {
        Self { window, factory: None, output: None, seen: None, next: None }
    }

    pub fn check(&mut self) -> Option<Monitor> {
        let now = Instant::now();
        if self.next.is_none_or(|next| now >= next) {
            self.next = Some(now + LOOK_AGAIN);
            self.seen = self.look();
        }
        self.seen
    }

    fn look(&mut self) -> Option<Monitor> {
        let monitor = unsafe { MonitorFromWindow(HWND(self.window as *mut _), MONITOR_DEFAULTTONEAREST) };
        if self.factory.as_ref().is_none_or(|factory| !unsafe { factory.IsCurrent() }.as_bool()) {
            self.factory = unsafe { CreateDXGIFactory1() }.ok();
            self.output = None;
        }
        if self.output.as_ref().is_none_or(|(known, _)| *known != monitor) {
            self.output = output(self.factory.as_ref()?, monitor).map(|about| (monitor, about));
        }
        self.output.as_ref().map(|(_, about)| read(about))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_an_hdr_screen_is_bright() {
        let screen = Monitor { hdr: false, white: 200., peak: 600., whole: 400., rate: 60. };
        assert_eq!(screen.bright(), None);
        assert_eq!(Monitor { hdr: true, ..screen }.bright(), Some(Bright { white: 200., peak: 600. }));
        assert_eq!(Monitor { hdr: true, peak: 100., ..screen }.bright(), Some(Bright { white: 200., peak: 200. }));
    }

    #[test]
    fn missing_or_silly_brightness_falls_back() {
        assert_eq!([sane(0., 1000.), sane(f64::NAN, 200.), sane(-5., 200.)], [1000., 200., 200.]);
        assert_eq!([sane(603., 1000.), sane(1e9, 1000.)], [603., MOST]);
    }
}
