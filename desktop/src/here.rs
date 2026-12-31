use crate::parts::on_phone;
use crate::state::pc;

pub fn alone() -> bool {
    on_phone() && pc::now().is_none()
}

pub fn the_pc() -> &'static str {
    if alone() { "this phone" } else { "the PC" }
}

pub fn drive(name: &str) -> &str {
    if alone() && !name.is_empty() { "this phone" } else { name }
}

pub fn on_the_pc() -> &'static str {
    if alone() { "On this phone" } else { "On the PC" }
}

#[cfg(windows)]
macro_rules! here {
    () => {
        "this PC"
    };
    (This) => {
        "This PC"
    };
}

#[cfg(target_os = "macos")]
macro_rules! here {
    () => {
        "this Mac"
    };
    (This) => {
        "This Mac"
    };
}

#[cfg(target_os = "android")]
macro_rules! here {
    () => {
        "this phone"
    };
    (This) => {
        "This phone"
    };
}

#[cfg(not(any(windows, target_os = "macos", target_os = "android")))]
macro_rules! here {
    () => {
        "this computer"
    };
    (This) => {
        "This computer"
    };
}
