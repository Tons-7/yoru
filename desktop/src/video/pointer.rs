#[derive(Default)]
pub struct Pointer {
    hidden: bool,
}

#[cfg(windows)]
fn show(shown: bool) {
    unsafe { windows::Win32::UI::WindowsAndMessaging::ShowCursor(shown) };
}

#[cfg(target_os = "macos")]
fn show(shown: bool) {
    if shown {
        objc2_app_kit::NSCursor::unhide();
    } else {
        objc2_app_kit::NSCursor::hide();
    }
}

#[cfg(any(target_os = "linux", target_os = "android"))]
fn show(_: bool) {}

impl Pointer {
    pub fn set_hidden(&mut self, hidden: bool) {
        if self.hidden != hidden {
            self.hidden = hidden;
            show(!hidden);
        }
    }

    #[cfg(target_os = "linux")]
    pub fn hide_until_it_moves(&self, cx: &mut gpui::App) {
        use gpui::{KeyDownEvent, Keystroke, Modifiers, PlatformInput};

        let Some(window) = cx.active_window().filter(|_| self.hidden) else { return };
        cx.defer(move |cx| {
            let modifiers = Modifiers { control: true, platform: true, ..Modifiers::default() };
            let nothing = Keystroke { modifiers, key: "pointer-rests".into(), key_char: Some(String::new()) };
            let press = KeyDownEvent { keystroke: nothing, is_held: false, prefer_character_input: false };
            let _ = window.update(cx, |_, window, cx| window.dispatch_event(PlatformInput::KeyDown(press), cx));
        });
    }
}

impl Drop for Pointer {
    fn drop(&mut self) {
        self.set_hidden(false);
    }
}
