use crate::parts::on_phone;
use crate::state::pc;

pub fn alone() -> bool {
    on_phone() && pc::now().is_none()
}

pub fn the_pc() -> &'static str {
    if alone() { "this device" } else { "the PC" }
}

pub fn files_go() -> &'static str {
    if alone() { "The files are deleted from this device" } else { "The files are deleted from the drive" }
}

pub fn drive(name: &str) -> &str {
    if alone() && !name.is_empty() { "this device" } else { name }
}

pub fn on_the_pc() -> &'static str {
    if alone() { "On this device" } else { "On the PC" }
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
        "this device"
    };
    (This) => {
        "This device"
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

pub fn where_yoru_runs() -> &'static str {
    if on_phone() { the_pc() } else { here!() }
}
