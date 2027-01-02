use std::path::PathBuf;

use gpui::{Context, Entity, Task};

use super::desk::{Desk, Playing, Words};
use super::own_file;
use super::work::{ask, away};
use crate::server::stream::Jimaku;
use crate::state::store::Change;
use crate::state::{saved, undo};

const KEPT_FAILED: &str = "The file shows now, but Yoru couldn't keep it for next time";
const FORGOTTEN: &str = "This episode won't load that file again";

pub struct Keeper {
    desk: Entity<Desk>,
    episode: (i64, i64),
    shown_in: String,
    file: Option<(String, String)>,
    kept: bool,
    reading: Task<()>,
    loading: bool,
    fetching: Task<()>,
}

fn comes_back(picked: Option<((i64, i64), Words)>, episode: (i64, i64)) -> bool {
    picked.is_none_or(|(at, words)| at != episode || words == Words::Own)
}

fn shows_in(playing: &Playing) -> String {
    if playing.saved { format!("saved {} {}", playing.show, playing.episode) } else { playing.stream.clone() }
}

impl Keeper {
    pub fn new(desk: Entity<Desk>, cx: &mut Context<Self>) -> Self {
        cx.observe(&desk, |keeper, _, cx| keeper.settle(cx)).detach();
        let mut keeper = Self {
            desk,
            episode: (0, 0),
            shown_in: String::new(),
            file: None,
            kept: false,
            reading: Task::ready(()),
            loading: false,
            fetching: Task::ready(()),
        };
        keeper.settle(cx);
        keeper
    }

    pub fn file(&self) -> Option<&(String, String)> {
        self.file.as_ref()
    }

    pub fn kept(&self) -> bool {
        self.kept
    }

    pub fn at(&self) -> (i64, i64) {
        self.episode
    }

    pub fn loading(&self) -> bool {
        self.loading
    }

    pub fn take_jimaku(&mut self, file: &Jimaku, cx: &mut Context<Self>) {
        let (words, name, url) = (Words::Jimaku(file.index), file.name.clone(), file.url.clone());
        let before = self.desk.read(cx).picked;
        self.loading = true;
        self.fetching = ask(
            cx,
            move |yoru| yoru.text(&url),
            move |keeper, got, cx| {
                keeper.loading = false;
                cx.notify();
                match got {
                    Ok(ass) if keeper.desk.read(cx).picked == before => {
                        keeper.desk.update(cx, |desk, cx| desk.show_script(words, name, ass, cx));
                    }
                    Ok(_) => {}
                    Err(fault) => drop(undo::warn(format!("Couldn't load {name}: {}", fault.words), None, cx)),
                }
            },
        );
        cx.notify();
    }

    pub fn load(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        self.loading = true;
        self.fetching = away(
            cx,
            move || own_file::read(&path),
            |keeper, got, cx| {
                keeper.loading = false;
                cx.notify();
                match got {
                    Ok((name, ass)) => keeper.take(name, ass, cx),
                    Err(words) => drop(undo::warn(words, None, cx)),
                }
            },
        );
        cx.notify();
    }

    fn settle(&mut self, cx: &mut Context<Self>) {
        let playing = &self.desk.read(cx).playing;
        let now = (playing.show, playing.episode);
        if self.episode != now {
            self.episode = now;
            self.shown_in.clear();
            (self.file, self.kept) = (None, false);
            (self.loading, self.fetching) = (false, Task::ready(()));
            self.reading = match now {
                (0, _) => Task::ready(()),
                (show, episode) => {
                    let (here, alone) = (saved::own_subtitle(now, cx), saved::cut_off(cx));
                    ask(
                        cx,
                        move |yoru| match here {
                            Some(here) if alone => Ok(here()),
                            here => yoru.own_subtitle(show, episode).or_else(|fault| match here {
                                Some(here) if fault.passes() => Ok(here()),
                                _ => Err(fault),
                            }),
                        },
                        |keeper, got, cx| {
                            if let Some(kept) = got.ok().flatten() {
                                keeper.found(kept.name, kept.ass, cx);
                            }
                        },
                    )
                }
            };
            cx.notify();
        }
        self.show_again(cx);
    }

    pub fn found(&mut self, name: String, ass: String, cx: &mut Context<Self>) {
        (self.file, self.kept) = (Some((name, ass)), true);
        self.show_again(cx);
        cx.notify();
    }

    fn show_again(&mut self, cx: &mut Context<Self>) {
        let desk = self.desk.read(cx);
        let stream = shows_in(&desk.playing);
        if !desk.tracks.ready || desk.cannot.files.is_some() || stream.is_empty() || self.shown_in == stream {
            return;
        }
        let Some((name, ass)) = self.file.clone() else { return };
        let wanted = comes_back(desk.picked, self.episode);
        self.shown_in = stream;
        if wanted {
            self.desk.update(cx, |desk, cx| desk.show_script(Words::Own, name, ass, cx));
        }
    }

    pub fn take(&mut self, name: String, ass: String, cx: &mut Context<Self>) {
        self.reading = Task::ready(());
        self.shown_in = shows_in(&self.desk.read(cx).playing);
        (self.file, self.kept) = (Some((name.clone(), ass.clone())), false);
        self.desk.update(cx, |desk, cx| desk.show_script(Words::Own, name.clone(), ass.clone(), cx));
        let (at, keeper) = (self.episode, cx.weak_entity());
        Change::new(move |yoru| yoru.keep_own_subtitle(at.0, at.1, &name, &ass))
            .in_line("own-subtitle")
            .failing(KEPT_FAILED)
            .then(move |_, cx| {
                keeper.update(cx, |keeper, cx| keeper.set_kept(at, true, cx)).ok();
            })
            .send(cx);
        cx.notify();
    }

    fn set_kept(&mut self, at: (i64, i64), kept: bool, cx: &mut Context<Self>) {
        if self.episode == at {
            self.kept = kept;
            cx.notify();
        }
    }

    pub fn forget(&mut self, cx: &mut Context<Self>) {
        let (at, keeper) = (self.episode, cx.weak_entity());
        self.set_kept(at, false, cx);
        Change::new(move |yoru| yoru.remove_own_subtitle(at.0, at.1))
            .in_line("own-subtitle")
            .then(|_, cx| {
                undo::say(FORGOTTEN, cx);
            })
            .otherwise(move |fault, cx| {
                keeper.update(cx, |keeper, cx| keeper.set_kept(at, true, cx)).ok();
                undo::warn(format!("Couldn't forget the file: {}", fault.words), None, cx);
            })
            .send(cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_saved_copy_shows_the_kept_file_without_a_stream() {
        let playing =
            |saved, stream: &str| Playing { show: 7, episode: 3, saved, stream: stream.into(), ..Playing::default() };
        assert_eq!(shows_in(&playing(true, "")), "saved 7 3");
        assert_eq!(shows_in(&playing(false, "7-3")) + &shows_in(&playing(false, "")), "7-3");
    }

    #[test]
    fn a_kept_file_comes_back_unless_something_else_was_picked() {
        assert!(comes_back(None, (7, 3)));
        assert!(comes_back(Some(((7, 3), Words::Own)), (7, 3)));
        assert!(comes_back(Some(((7, 2), Words::Off)), (7, 3)));
        assert!(!comes_back(Some(((7, 3), Words::Off)), (7, 3)));
        assert!(!comes_back(Some(((7, 3), Words::Track(2))), (7, 3)));
    }
}
