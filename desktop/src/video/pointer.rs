use windows::Win32::UI::WindowsAndMessaging::ShowCursor;

#[derive(Default)]
pub struct Pointer {
    hidden: bool,
}

impl Pointer {
    pub fn set_hidden(&mut self, hidden: bool) {
        if self.hidden != hidden {
            self.hidden = hidden;
            unsafe { ShowCursor(!hidden) };
        }
    }
}

impl Drop for Pointer {
    fn drop(&mut self) {
        self.set_hidden(false);
    }
}
