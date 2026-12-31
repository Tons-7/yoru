use std::time::Instant;

use raw_window_handle::RawDisplayHandle;
use windows::Win32::Devices::Display::{
    DISPLAYCONFIG_DEVICE_INFO_GET_ADVANCED_COLOR_INFO, DISPLAYCONFIG_DEVICE_INFO_GET_SDR_WHITE_LEVEL,
    DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME, DISPLAYCONFIG_DEVICE_INFO_HEADER, DISPLAYCONFIG_DEVICE_INFO_TYPE,
    DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO, DISPLAYCONFIG_MODE_INFO, DISPLAYCONFIG_PATH_INFO,
    DISPLAYCONFIG_SDR_WHITE_LEVEL, DISPLAYCONFIG_SOURCE_DEVICE_NAME, DisplayConfigGetDeviceInfo,
    GetDisplayConfigBufferSizes, QDC_ONLY_ACTIVE_PATHS, QueryDisplayConfig,
};
use windows::Win32::Foundation::{ERROR_SUCCESS, HWND};
use windows::Win32::Graphics::Dxgi::Common::DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020;
use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, DXGI_OUTPUT_DESC1, IDXGIFactory1, IDXGIOutput6};
use windows::Win32::Graphics::Gdi::{
    DEVMODEW, ENUM_CURRENT_SETTINGS, ENUM_DISPLAY_SETTINGS_MODE, EnumDisplaySettingsW, HMONITOR,
    MONITOR_DEFAULTTONEAREST, MonitorFromWindow,
};
use windows::core::{Interface, PCWSTR};

use super::monitor_facts::{Hdr, LOOK_AGAIN, Monitor, USUAL_PEAK, USUAL_WHITE, sane};

const GET_DEPTH_AND_KIND: DISPLAYCONFIG_DEVICE_INFO_TYPE = DISPLAYCONFIG_DEVICE_INFO_TYPE(15);
const CAN_DEEPEN: u32 = 1;
const CAN_HDR: u32 = 1 << 4;

#[repr(C)]
#[derive(Default)]
struct Depth {
    about: DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO,
    kind: i32,
}

pub struct Watch {
    window: isize,
    factory: Option<IDXGIFactory1>,
    output: Option<(HMONITOR, DXGI_OUTPUT_DESC1, f64)>,
    seen: Option<Monitor>,
    next: Option<Instant>,
}

unsafe impl Send for Watch {}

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

fn can_hdr(path: &DISPLAYCONFIG_PATH_INFO) -> Option<bool> {
    let ask = |kind, size: usize, sign: u32| {
        let mut depth = Depth::default();
        depth.about.header = DISPLAYCONFIG_DEVICE_INFO_HEADER { r#type: kind, ..header(path, false, size) };
        let asked = unsafe { DisplayConfigGetDeviceInfo(&mut depth.about.header) };
        (asked == 0).then(|| unsafe { depth.about.Anonymous.value } & sign != 0)
    };
    ask(GET_DEPTH_AND_KIND, size_of::<Depth>(), CAN_HDR).or_else(|| {
        let older = size_of::<DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO>();
        ask(DISPLAYCONFIG_DEVICE_INFO_GET_ADVANCED_COLOR_INFO, older, CAN_DEEPEN)
    })
}

fn output(factory: &IDXGIFactory1, monitor: HMONITOR) -> Option<DXGI_OUTPUT_DESC1> {
    let cards = (0..).map_while(|at| unsafe { factory.EnumAdapters1(at) }.ok());
    cards
        .flat_map(|card| (0..).map_while(move |at| unsafe { card.EnumOutputs(at) }.ok()))
        .filter_map(|output| unsafe { output.cast::<IDXGIOutput6>().ok()?.GetDesc1().ok() })
        .find(|about| about.Monitor == monitor)
}

fn read(about: &DXGI_OUTPUT_DESC1, best: f64) -> Monitor {
    let hdr = about.ColorSpace == DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020;
    let peak = sane(about.MaxLuminance as f64, USUAL_PEAK);
    let path = paths().into_iter().find(|path| is_on(path, &about.DeviceName));
    Monitor {
        hdr: match hdr {
            true => Hdr::On,
            false => {
                path.as_ref().and_then(can_hdr).map_or(Hdr::Unsure, |can| if can { Hdr::Off } else { Hdr::Cannot })
            }
        },
        white: if hdr { white(path.as_ref()) } else { USUAL_WHITE },
        peak,
        whole: sane(about.MaxFullFrameLuminance as f64, peak),
        rate: path.as_ref().map_or(0., rate),
        best,
    }
}

fn best_rate(screen: &[u16; 32]) -> f64 {
    let mode = |which| {
        let mut mode = DEVMODEW { dmSize: size_of::<DEVMODEW>() as u16, ..Default::default() };
        unsafe { EnumDisplaySettingsW(PCWSTR(screen.as_ptr()), which, &mut mode) }.as_bool().then_some(mode)
    };
    let Some(now) = mode(ENUM_CURRENT_SETTINGS) else { return 0. };
    let same = |mode: &DEVMODEW| (mode.dmPelsWidth, mode.dmPelsHeight) == (now.dmPelsWidth, now.dmPelsHeight);
    let all = (0..).map_while(|at| mode(ENUM_DISPLAY_SETTINGS_MODE(at))).filter(same);
    all.map(|mode| f64::from(mode.dmDisplayFrequency)).fold(0., f64::max)
}

impl Watch {
    pub fn new(window: isize, _: Option<RawDisplayHandle>) -> Self {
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
        if self.output.as_ref().is_none_or(|(known, ..)| *known != monitor) {
            let about = output(self.factory.as_ref()?, monitor);
            self.output = about.map(|about| (monitor, about, best_rate(&about.DeviceName)));
        }
        self.output.as_ref().map(|(_, about, best)| read(about, *best))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn this_screen_says_whether_it_can_show_hdr() {
        assert_eq!((size_of::<DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO>(), size_of::<Depth>()), (32, 36));
        let Some(screen) = Watch::new(0, None).check() else { return };
        eprintln!("{screen:?}");
        assert_eq!(screen.bright().is_some(), screen.hdr == Hdr::On);
        assert!((0. ..1000.).contains(&screen.rate), "{screen:?}");
        assert!(screen.best == 0. || screen.best + 1. >= screen.rate, "{screen:?}");
    }
}
