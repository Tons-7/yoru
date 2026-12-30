mod server;

#[cfg(target_os = "android")]
mod film;
#[cfg(target_os = "android")]
mod shell;
#[cfg(target_os = "android")]
mod ui;

#[cfg(target_os = "android")]
#[allow(unused_imports)]
pub use shell::{ask_frame, on_ui, say, shape, title};
