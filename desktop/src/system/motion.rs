use std::sync::OnceLock;
use std::sync::atomic::{AtomicU32, Ordering};

use super::News;

pub use platform::Follower;
#[cfg(target_os = "android")]
pub use platform::tell;

static TEXT: AtomicU32 = AtomicU32::new(0);

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Comfort {
    pub still: bool,
    pub contrast: bool,
    pub text: f32,
    pub day_clock: bool,
    pub colours: Option<[u32; 8]>,
    pub wallpaper: Option<[u32; 7]>,
}

impl Default for Comfort {
    fn default() -> Self {
        Self { still: false, contrast: false, text: 1., day_clock: true, colours: None, wallpaper: None }
    }
}

pub fn now() -> Comfort {
    platform::now()
}

pub fn keep_text(text: f32) {
    TEXT.store(text.to_bits(), Ordering::Relaxed);
}

pub fn text() -> f32 {
    if cfg!(any(test, target_os = "android")) {
        return 1.;
    }
    let kept = f32::from_bits(TEXT.load(Ordering::Relaxed));
    if kept > 0. {
        return kept;
    }
    let text = now().text;
    keep_text(text);
    text
}

pub fn day_clock() -> bool {
    static KEPT: OnceLock<bool> = OnceLock::new();
    if cfg!(target_os = "android") { now().day_clock } else { *KEPT.get_or_init(|| now().day_clock) }
}

pub fn minimised(window: isize) -> bool {
    platform::minimised(window)
}

pub fn follow() -> std::io::Result<(Follower, News<Comfort>)> {
    platform::follow(now)
}

fn counts_to_24(pattern: &str) -> bool {
    let mut quoted = false;
    pattern.chars().any(|letter| {
        quoted ^= letter == '\'';
        !quoted && letter == 'H'
    })
}

#[cfg(windows)]
mod platform {
    use std::io;
    use std::sync::mpsc;
    use std::thread::JoinHandle;

    use windows::Foundation::TypedEventHandler;
    use windows::UI::ViewManagement::UISettings;
    use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
    use windows::Win32::Globalization::{GetLocaleInfoEx, LOCALE_SSHORTTIME};
    use windows::Win32::Graphics::Gdi::{
        COLOR_BTNFACE, COLOR_BTNTEXT, COLOR_GRAYTEXT, COLOR_HIGHLIGHT, COLOR_HIGHLIGHTTEXT, COLOR_HOTLIGHT,
        COLOR_WINDOW, COLOR_WINDOWTEXT, GetSysColor,
    };
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW};
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GWLP_USERDATA, GetMessageW,
        GetWindowLongPtrW, IsIconic, MSG, PostMessageW, PostQuitMessage, RegisterClassW, SPI_GETCLIENTAREAANIMATION,
        SPI_GETHIGHCONTRAST, SYSTEM_PARAMETERS_INFO_ACTION, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SetWindowLongPtrW,
        SystemParametersInfoW, WINDOW_STYLE, WM_APP, WM_CLOSE, WM_DESTROY, WM_SETTINGCHANGE, WM_SYSCOLORCHANGE,
        WM_THEMECHANGED, WNDCLASSW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
    };
    use windows::core::{BOOL, HSTRING, PCWSTR, w};

    use super::super::{News, Post, post};
    use super::{Comfort, counts_to_24};

    const CLASS: PCWSTR = w!("YoruComfort");
    const LOOK: u32 = WM_APP + 1;

    struct Watched {
        read: fn() -> Comfort,
        last: Comfort,
        post: Post<Comfort>,
    }

    pub struct Follower {
        window: isize,
        keeper: Option<JoinHandle<()>>,
    }

    fn ask<T>(what: SYSTEM_PARAMETERS_INFO_ACTION, size: u32, value: &mut T) -> bool {
        let into = Some((value as *mut T).cast());
        unsafe { SystemParametersInfoW(what, size, into, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0)).is_ok() }
    }

    fn colours() -> [u32; 8] {
        [
            COLOR_WINDOW,
            COLOR_WINDOWTEXT,
            COLOR_BTNFACE,
            COLOR_BTNTEXT,
            COLOR_HIGHLIGHT,
            COLOR_HIGHLIGHTTEXT,
            COLOR_HOTLIGHT,
            COLOR_GRAYTEXT,
        ]
        .map(|which| unsafe { GetSysColor(which) }.swap_bytes() >> 8)
    }

    pub fn minimised(window: isize) -> bool {
        unsafe { IsIconic(HWND(window as *mut _)) }.as_bool()
    }

    pub fn now() -> Comfort {
        let usual = Comfort::default();
        let mut moving = BOOL(1);
        let mut contrast = HIGHCONTRASTW { cbSize: size_of::<HIGHCONTRASTW>() as u32, ..Default::default() };
        let mut pattern = [0u16; 80];
        let letters = unsafe { GetLocaleInfoEx(PCWSTR::null(), LOCALE_SSHORTTIME, Some(&mut pattern)) };
        let pattern = &pattern[..(letters.max(1) as usize - 1).min(pattern.len())];
        let contrast =
            ask(SPI_GETHIGHCONTRAST, contrast.cbSize, &mut contrast) && contrast.dwFlags.contains(HCF_HIGHCONTRASTON);
        Comfort {
            still: ask(SPI_GETCLIENTAREAANIMATION, 0, &mut moving) && !moving.as_bool(),
            contrast,
            colours: contrast.then(colours),
            text: UISettings::new()
                .and_then(|settings| settings.TextScaleFactor())
                .map_or(usual.text, |text| text as f32),
            day_clock: if pattern.is_empty() {
                usual.day_clock
            } else {
                counts_to_24(&String::from_utf16_lossy(pattern))
            },
            ..usual
        }
    }

    pub fn follow(read: fn() -> Comfort) -> io::Result<(Follower, News<Comfort>)> {
        let (post, news) = post();
        let (ready, answer) = mpsc::sync_channel(1);
        let keeper = std::thread::Builder::new().name("comfort".into()).spawn(move || {
            match open(Box::new(Watched { read, last: read(), post })) {
                Ok(window) => {
                    let _ = ready.send(Ok(window.0 as isize));
                    listen(window);
                }
                Err(err) => {
                    let _ = ready.send(Err(err));
                }
            }
        })?;
        let window = answer.recv().map_err(|_| io::ErrorKind::BrokenPipe)??;
        Ok((Follower { window, keeper: Some(keeper) }, news))
    }

    fn open(watched: Box<Watched>) -> io::Result<HWND> {
        unsafe {
            let program = GetModuleHandleW(None)?.into();
            let class =
                WNDCLASSW { lpfnWndProc: Some(heard), hInstance: program, lpszClassName: CLASS, ..Default::default() };
            RegisterClassW(&class);
            let style = WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
            let title = HSTRING::new();
            let window =
                CreateWindowExW(style, CLASS, &title, WINDOW_STYLE(0), 0, 0, 0, 0, None, None, Some(program), None)?;
            SetWindowLongPtrW(window, GWLP_USERDATA, Box::into_raw(watched) as isize);
            Ok(window)
        }
    }

    fn listen(window: HWND) {
        let place = window.0 as isize;
        let settings = UISettings::new().ok();
        let _following = settings.as_ref().and_then(|settings| {
            let look = TypedEventHandler::new(move |_, _| {
                unsafe {
                    let _ = PostMessageW(Some(HWND(place as *mut _)), LOOK, WPARAM(0), LPARAM(0));
                }
                Ok(())
            });
            settings.TextScaleFactorChanged(&look).ok()
        });
        let mut message = MSG::default();
        unsafe {
            while GetMessageW(&mut message, None, 0, 0).0 > 0 {
                DispatchMessageW(&message);
            }
        }
    }

    unsafe extern "system" fn heard(window: HWND, message: u32, wide: WPARAM, long: LPARAM) -> LRESULT {
        unsafe {
            match message {
                WM_SETTINGCHANGE | WM_SYSCOLORCHANGE | WM_THEMECHANGED => {
                    let _ = PostMessageW(Some(window), LOOK, WPARAM(0), LPARAM(0));
                    LRESULT(0)
                }
                LOOK => {
                    let watched = GetWindowLongPtrW(window, GWLP_USERDATA) as *mut Watched;
                    if let Some(watched) = watched.as_mut() {
                        let now = (watched.read)();
                        if now != watched.last {
                            watched.last = now;
                            watched.post.send(now);
                        }
                    }
                    LRESULT(0)
                }
                WM_CLOSE => {
                    let _ = DestroyWindow(window);
                    LRESULT(0)
                }
                WM_DESTROY => {
                    let watched = SetWindowLongPtrW(window, GWLP_USERDATA, 0) as *mut Watched;
                    if !watched.is_null() {
                        drop(Box::from_raw(watched));
                    }
                    PostQuitMessage(0);
                    LRESULT(0)
                }
                _ => DefWindowProcW(window, message, wide, long),
            }
        }
    }

    impl Drop for Follower {
        fn drop(&mut self) {
            let closed = unsafe { PostMessageW(Some(HWND(self.window as *mut _)), WM_CLOSE, WPARAM(0), LPARAM(0)) };
            if let Some(keeper) = self.keeper.take().filter(|_| closed.is_ok()) {
                let _ = keeper.join();
            }
        }
    }

    #[cfg(test)]
    mod tests {
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::time::Duration;

        use windows::Win32::UI::WindowsAndMessaging::{IsWindow, IsWindowVisible, SendMessageW};

        use super::*;

        static CONTRAST: AtomicBool = AtomicBool::new(false);

        fn pretend() -> Comfort {
            Comfort { contrast: CONTRAST.load(Ordering::SeqCst), ..Comfort::default() }
        }

        #[test]
        fn a_change_is_told_once_and_the_window_stays_hidden() {
            let (follower, mut news) = follow(pretend).unwrap();
            let window = HWND(follower.window as *mut _);
            let nudge = || {
                unsafe { SendMessageW(window, WM_SETTINGCHANGE, None, None) };
                std::thread::sleep(Duration::from_millis(100));
            };
            assert!(!unsafe { IsWindowVisible(window) }.as_bool());
            nudge();
            assert!(news.try_recv().is_err());
            CONTRAST.store(true, Ordering::SeqCst);
            nudge();
            nudge();
            assert!(news.try_recv().unwrap().contrast);
            assert!(news.try_recv().is_err());
            drop(follower);
            assert!(!unsafe { IsWindow(Some(window)) }.as_bool());
        }
    }
}

#[cfg(target_os = "macos")]
#[path = "motion/mac.rs"]
mod platform;

#[cfg(target_os = "linux")]
#[path = "motion/linux.rs"]
mod platform;

#[cfg(target_os = "android")]
#[path = "motion/android.rs"]
mod platform;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_clock_is_read_from_the_time_pattern() {
        for (pattern, day) in
            [("HH:mm", true), ("H.mm", true), ("h:mm tt", false), ("h 'H' mm tt", false), ("H 'h' mm", true)]
        {
            assert_eq!(counts_to_24(pattern), day, "{pattern}");
        }
    }
}
