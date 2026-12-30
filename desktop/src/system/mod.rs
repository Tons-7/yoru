#![allow(dead_code)]

pub mod browser;
pub mod identity;
pub mod link;
pub mod motion;
pub mod notify;
pub mod playing;
pub mod server;
pub mod single;
pub mod web;

use std::sync::{Arc, Mutex};

use futures::channel::mpsc;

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
