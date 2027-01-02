#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Spot {
    pub left: f32,
    pub top: f32,
    pub wide: f32,
    pub tall: f32,
}

const UNSEEN: Spot = Spot { left: -15000., top: -20000., wide: 2560., tall: 1520. };

impl Spot {
    pub fn right(&self) -> f32 {
        self.left + self.wide
    }

    pub fn bottom(&self) -> f32 {
        self.top + self.tall
    }

    pub fn middle(&self) -> (f32, f32) {
        (self.left + self.wide / 2., self.top + self.tall / 2.)
    }

    pub fn less(&self, gap: f32) -> Self {
        Self { left: self.left + gap, top: self.top + gap, wide: self.wide - 2. * gap, tall: self.tall - 2. * gap }
    }
}

pub fn spot(window: isize) -> Option<Spot> {
    platform::spot(window)
}

pub fn put(window: isize, spot: Spot) {
    platform::put(window, spot);
}

pub fn stay(window: isize) {
    #[cfg(target_os = "macos")]
    platform::stay(window);
    #[cfg(not(target_os = "macos"))]
    let _ = window;
}

pub fn take_keys(window: isize) {
    #[cfg(target_os = "linux")]
    platform::take_keys(window);
    #[cfg(not(target_os = "linux"))]
    let _ = window;
}

pub fn pointer() -> Option<(f32, f32)> {
    platform::pointer()
}

pub fn room(at: (f32, f32)) -> Option<Spot> {
    if crate::hidden() { Some(UNSEEN) } else { platform::room(at) }
}

pub fn blends() -> bool {
    #[cfg(target_os = "linux")]
    return platform::blends();
    #[cfg(not(target_os = "linux"))]
    true
}

#[cfg(windows)]
mod platform {
    use windows::Win32::Foundation::{HWND, POINT, RECT};
    use windows::Win32::Graphics::Gdi::{
        ClientToScreen, GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        GetClientRect, GetCursorPos, GetWindowRect, SWP_NOACTIVATE, SWP_NOOWNERZORDER, SWP_NOZORDER, SetWindowPos,
    };

    use super::Spot;

    fn of(rect: RECT) -> Spot {
        Spot {
            left: rect.left as f32,
            top: rect.top as f32,
            wide: (rect.right - rect.left) as f32,
            tall: (rect.bottom - rect.top) as f32,
        }
    }

    fn frame(window: HWND) -> Option<(Spot, Spot)> {
        let (mut outer, mut inner, mut corner) = (RECT::default(), RECT::default(), POINT::default());
        unsafe {
            GetWindowRect(window, &mut outer).ok()?;
            GetClientRect(window, &mut inner).ok()?;
            ClientToScreen(window, &mut corner).ok().ok()?;
        }
        Some((of(outer), Spot { left: corner.x as f32, top: corner.y as f32, ..of(inner) }))
    }

    pub fn spot(window: isize) -> Option<Spot> {
        frame(HWND(window as *mut _)).map(|(_, inner)| inner)
    }

    pub fn put(window: isize, spot: Spot) {
        let window = HWND(window as *mut _);
        let Some((outer, inner)) = frame(window) else { return };
        let whole = |side: f32| side.round() as i32;
        let still = SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOOWNERZORDER;
        let moved = unsafe {
            SetWindowPos(
                window,
                None,
                whole(spot.left + outer.left - inner.left),
                whole(spot.top + outer.top - inner.top),
                whole(spot.wide + outer.wide - inner.wide),
                whole(spot.tall + outer.tall - inner.tall),
                still,
            )
        };
        if let Err(error) = moved {
            eprintln!("moving the video's window: {error}");
        }
    }

    pub fn pointer() -> Option<(f32, f32)> {
        let mut at = POINT::default();
        unsafe { GetCursorPos(&mut at) }.ok()?;
        Some((at.x as f32, at.y as f32))
    }

    pub fn room(at: (f32, f32)) -> Option<Spot> {
        let mut about = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        let at = POINT { x: at.0 as i32, y: at.1 as i32 };
        unsafe { GetMonitorInfoW(MonitorFromPoint(at, MONITOR_DEFAULTTONEAREST), &mut about) }.ok().ok()?;
        Some(of(about.rcWork))
    }
}

#[cfg(target_os = "macos")]
#[path = "afloat/mac.rs"]
mod platform;

#[cfg(target_os = "linux")]
#[path = "afloat/linux.rs"]
mod platform;

#[cfg(target_os = "android")]
mod platform {
    use super::Spot;

    pub fn spot(_: isize) -> Option<Spot> {
        None
    }

    pub fn put(_: isize, _: Spot) {}

    pub fn pointer() -> Option<(f32, f32)> {
        None
    }

    pub fn room(_: (f32, f32)) -> Option<Spot> {
        None
    }
}

#[cfg(any(unix, test))]
fn nearest(screens: &[Spot], (across, down): (f32, f32)) -> Option<usize> {
    let holds = |screen: &Spot| {
        across >= screen.left && across < screen.right() && down >= screen.top && down < screen.bottom()
    };
    let off = |at: f32, low: f32, high: f32| (low - at).max(at - high).max(0.);
    let far = |screen: &Spot| off(across, screen.left, screen.right()).hypot(off(down, screen.top, screen.bottom()));
    let closest = || {
        let order = |one: &usize, other: &usize| far(&screens[*one]).total_cmp(&far(&screens[*other]));
        (0..screens.len()).min_by(order)
    };
    screens.iter().position(holds).or_else(closest)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_screen_under_a_point_or_the_closest_one_counts() {
        let first = Spot { left: 0., top: 0., wide: 1920., tall: 1080. };
        let screens = [first, Spot { left: 1920., top: 200., ..first }, Spot { left: 0., top: -1080., ..first }];
        assert_eq!(nearest(&screens, (1919.5, 500.)), Some(0));
        assert_eq!(nearest(&screens, (1920., 500.)), Some(1));
        assert_eq!(nearest(&screens, (5., -1.)), Some(2));
        assert_eq!(nearest(&screens, (9000., 9000.)), Some(1));
        assert_eq!(nearest(&screens, (-50., 1000.)), Some(0));
        assert_eq!(nearest(&[], (0., 0.)), None);
    }
}
