#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(not(target_os = "android"))]
fn main() {
    yoru_desktop::main();
}

#[cfg(target_os = "android")]
fn main() {}
