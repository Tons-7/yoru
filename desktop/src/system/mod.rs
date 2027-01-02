#![allow(dead_code)]

pub mod afloat;
#[cfg(target_os = "macos")]
pub mod airplay;
#[cfg(target_os = "linux")]
mod bus;
pub mod disk;
pub mod identity;
pub mod link;
pub mod motion;
pub mod notify;
pub mod playing;
pub mod server;
pub mod shell;
pub mod single;
#[cfg(target_os = "linux")]
pub mod surface;
pub mod web;

use std::sync::{Arc, Mutex};

use futures::channel::mpsc;

pub const APP_ID: &str = "app.yoru.Yoru";

const WAITING_NEWS: usize = 64;

pub type News<T> = mpsc::Receiver<T>;

pub struct Post<T>(Arc<Mutex<mpsc::Sender<T>>>);

impl<T> Clone for Post<T> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl<T> Post<T> {
    pub fn send(&self, news: T) -> bool {
        self.0.lock().is_ok_and(|mut way| way.try_send(news).is_ok())
    }
}

pub fn post<T>() -> (Post<T>, News<T>) {
    let (way, news) = mpsc::channel(WAITING_NEWS);
    (Post(Arc::new(Mutex::new(way))), news)
}

#[cfg(target_os = "android")]
pub fn tells_of_copies() -> bool {
    const ANDROID_13: libc::c_int = 33;
    unsafe extern "C" {
        fn android_get_device_api_level() -> libc::c_int;
    }
    static TELLS: std::sync::LazyLock<bool> =
        std::sync::LazyLock::new(|| unsafe { android_get_device_api_level() } >= ANDROID_13);
    *TELLS
}

#[cfg(not(target_os = "android"))]
pub fn tells_of_copies() -> bool {
    false
}

#[cfg(unix)]
fn apart(command: &mut std::process::Command) -> &mut std::process::Command {
    use std::os::unix::process::CommandExt as _;

    let leave = || if unsafe { libc::setsid() } == -1 { Err(std::io::Error::last_os_error()) } else { Ok(()) };
    unsafe { command.pre_exec(leave) }
}

#[cfg(unix)]
fn let_go(mut child: std::process::Child) {
    let wait = move || {
        let _ = child.wait();
    };
    let _ = std::thread::Builder::new().name("other-program".into()).stack_size(64 << 10).spawn(wait);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unread_news_never_pile_up() {
        let (post, mut news) = post();
        let taken = (0..1000).filter(|&n| post.send(n)).count();
        assert!((WAITING_NEWS..=WAITING_NEWS + 1).contains(&taken), "{taken}");
        assert_eq!(news.try_recv().ok(), Some(0));
        drop(news);
        assert!(!post.send(1));
    }
}
