use std::path::{Path, PathBuf};

use futures::channel::oneshot;
use gpui::{App, Context, Window};

use super::Search;
use super::rows::What;
use crate::actions::{self, Choose, Show, Thing, clock};
use crate::nav::{self, Spot};
use crate::pages::{episodes, settings};
use crate::parts::layers::{self, Question};
use crate::rules::episodes::Mark;
use crate::server::browse::Wanted;
use crate::server::live::Stale;
use crate::server::{Client, Reply};
use crate::state::links::{Meaning, Site, from_mal};
use crate::state::places::{Browse, Place, Settings, Watch};
use crate::state::store::{self, Change};
use crate::state::tabs::How;
use crate::state::undo;

const VIDEOS: [&str; 8] = ["mkv", "mp4", "webm", "avi", "m4v", "mov", "ts", "m2ts"];
const LARGEST_SHORTCUT: u64 = 64 * 1024;

fn aside<T: Send + 'static>(work: impl FnOnce() -> Reply<T> + Send + 'static) -> oneshot::Receiver<Reply<T>> {
    let (tell, told) = oneshot::channel();
    if let Err(error) = std::thread::Builder::new().name("search link".into()).spawn(move || drop(tell.send(work()))) {
        eprintln!("no thread for the link: {error}");
    }
    told
}

fn spot(window: &Window, cx: &App) -> Spot {
    let yoru = nav::yoru(cx);
    let yoru = yoru.read(cx);
    let own = yoru.window_of(window);
    Spot { window: own, entry: yoru.tabs(own).entry().id }
}

impl Search {
    fn leave(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let id = self.layer;
        window.defer(cx, move |window, cx| {
            layers::close_one(id, window, cx);
        });
    }

    fn then(&mut self, run: impl FnOnce(&mut Window, &mut App) + 'static, window: &mut Window, cx: &mut Context<Self>) {
        self.leave(window, cx);
        window.defer(cx, run);
    }

    fn open(&mut self, place: Place, how: How, window: &mut Window, cx: &mut Context<Self>) {
        self.remember(cx);
        if how == How::Behind {
            window.defer(cx, move |window, cx| {
                nav::open_as(place, how, window, cx);
            });
            return;
        }
        let open = move |window: &mut Window, cx: &mut App| {
            nav::open_as(place, how, window, cx);
        };
        self.then(open, window, cx);
    }

    fn start(&mut self, show: &Show, episode: i64, window: &mut Window, cx: &mut Context<Self>) {
        self.remember(cx);
        let watch = Watch::new(show.id, episode);
        self.then(move |window, cx| nav::play(watch, window, cx), window, cx);
    }

    pub(super) fn play(&mut self, what: &What, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let What::Anime(show) = what else {
            return false;
        };
        let Some((episode, _)) = show.play(&clock()) else {
            return false;
        };
        self.start(show, episode, window, cx);
        true
    }

    pub(super) fn go(&mut self, what: What, how: How, window: &mut Window, cx: &mut Context<Self>) {
        self.trouble = None;
        match what {
            What::Play(show, episode) => self.start(&show, episode, window, cx),
            What::Look(show, typed) => {
                let place = Place::Show(show.id);
                if how == How::Behind {
                    return self.open(place, how, window, cx);
                }
                self.remember(cx);
                let look = move |window: &mut Window, cx: &mut App| {
                    nav::open_as(place, how, window, cx);
                    episodes::go_to(spot(window, cx), &typed, cx);
                };
                self.then(look, window, cx);
            }
            What::Fetch(show, numbers) => {
                self.then(move |window, cx| actions::get(&show, 0, numbers, window, cx), window, cx);
            }
            What::Seen(show, episode) => {
                let mark = Mark { episode, watched: true, label: String::new(), name: String::new(), ask: None };
                self.then(move |window, cx| actions::set_mark(&show, &mark, window, cx), window, cx);
            }
            What::Anime(show) => self.open(Place::Show(show.id), how, window, cx),
            What::Use(show, episode) => {
                let link = self.magnet.as_ref().map(|magnet| magnet.link.clone()).unwrap_or_default();
                let choose = Choose::play(&show, episode, 0).paste(link);
                let run = move |window: &mut Window, cx: &mut App| {
                    actions::choose_release(choose, window, cx);
                };
                self.then(run, window, cx);
            }
            What::Setting { id, on: Some(on), .. } => {
                settings::set(&self.settings, id, if on { "false" } else { "true" }, window, cx);
                cx.notify();
            }
            What::Setting { .. } => self.aside_of(&what, how, window, cx),
            What::Choose { id, value, .. } => {
                settings::set(&self.settings, id, &value, window, cx);
                cx.notify();
            }
            What::Do(deed) => self.then(deed.run, window, cx),
            What::Act(action, show) => {
                self.then(move |window, cx| actions::run(action, &Thing::from(*show), window, cx), window, cx);
            }
            What::Recent(text) => self.fill(&text, window, cx),
            What::Link(meaning) => self.follow(meaning, how, window, cx),
            What::Folder(path) => {
                self.then(move |window, cx| add_folders(vec![PathBuf::from(path)], window, cx), window, cx);
            }
            What::All => {
                let text = self.words_for_all(&self.wanted(cx).unwrap_or_else(|| self.typed(cx)), cx);
                let wanted = Wanted { text, ..Wanted::default() };
                self.open(Place::Browse(Browse { wanted, ..Browse::default() }), how, window, cx);
            }
        }
    }

    pub(super) fn aside_of(&mut self, what: &What, how: How, window: &mut Window, cx: &mut Context<Self>) {
        if let What::Setting { id, tab, .. } = what {
            let place = Settings { row: id.to_string(), ..Settings::on(*tab) };
            self.open(Place::Settings(place), how, window, cx);
        }
    }

    fn follow(&mut self, meaning: Meaning, how: How, window: &mut Window, cx: &mut Context<Self>) {
        let yoru = store::here(cx).read(cx).yoru().clone();
        match meaning {
            Meaning::Place(Place::Watch(watch)) => {
                self.then(move |window, cx| nav::play(watch, window, cx), window, cx);
            }
            Meaning::Place(place) => self.open(place, how, window, cx),
            Meaning::Show(Site::AniList, id) => self.open(Place::Show(id), how, window, cx),
            Meaning::Show(Site::MyAnimeList, mal) => {
                let open = move |search: &mut Self, found: Option<i64>, window: &mut Window, cx: &mut Context<Self>| {
                    search.open(from_mal(found, mal), how, window, cx);
                };
                let ask = move || match yoru.show_from_mal(mal) {
                    Err(fault) if fault.trouble == crate::server::Trouble::Missing => Ok(None),
                    found => found.map(Some),
                };
                self.wait_for(
                    "Opening the show…",
                    What::Link(Meaning::Show(Site::MyAnimeList, mal)),
                    ask,
                    open,
                    window,
                    cx,
                );
            }
            Meaning::Room(link) => {
                let room = link.clone();
                let join = move |search: &mut Self,
                                 state: crate::server::rooms::RoomState,
                                 window: &mut Window,
                                 cx: &mut Context<Self>| {
                    let release = state.info_hash;
                    let watch = Watch { show: state.anime_id, episode: state.episode, release, room: Some(room) };
                    search.then(move |window, cx| nav::play(watch, window, cx), window, cx);
                };
                let again = What::Link(Meaning::Room(link.clone()));
                self.wait_for(
                    "Looking for the room…",
                    again,
                    move || link.find().map(|room| room.state),
                    join,
                    window,
                    cx,
                );
            }
            Meaning::Magnet(magnet) => {
                self.magnet = Some(magnet);
                self.fill("", window, cx);
                self.words.update(cx, |words, cx| words.set_placeholder("Which show and episode?", window, cx));
            }
            _ => {}
        }
    }

    fn wait_for<T: Send + 'static>(
        &mut self,
        says: &'static str,
        again: What,
        ask: impl FnOnce() -> Reply<T> + Send + 'static,
        done: impl FnOnce(&mut Self, T, &mut Window, &mut Context<Self>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.busy = Some(says.into());
        let told = aside(ask);
        self.doing = Some(cx.spawn_in(window, async move |search, cx| {
            let answer = told.await;
            search
                .update_in(cx, |search, window, cx| {
                    search.busy = None;
                    match answer {
                        Ok(Ok(got)) => done(search, got, window, cx),
                        Ok(Err(fault)) => search.trouble = Some((fault.to_string().into(), again)),
                        Err(_) => search.trouble = Some(("Yoru couldn't open this link.".into(), again)),
                    }
                    cx.notify();
                })
                .ok();
        }));
        cx.notify();
    }
}

fn holds(folder: &Path, other: &str) -> bool {
    let plain = |path: &Path| path.to_string_lossy().trim_end_matches(['\\', '/']).to_lowercase();
    plain(folder) == plain(Path::new(other))
}

pub fn add_folders(folders: Vec<PathBuf>, window: &mut Window, cx: &mut App) {
    if !store::here(cx).read(cx).yoru().is_here() {
        undo::warn("Folders can only be added on the PC where Yoru runs.", None, cx);
        return;
    }
    let one = folders.len() == 1;
    let names: Vec<String> = folders.iter().map(|folder| folder.display().to_string()).collect();
    let question = Question {
        title: if one { "Add this folder to your library?" } else { "Add these folders to your library?" }.into(),
        words: names.join("\n").into(),
        yes: "Add".into(),
        no: "Cancel".into(),
        red: false,
    };
    let add = move |_: &mut Window, cx: &mut App| {
        let folders = folders.clone();
        let send = move |yoru: &Client| {
            let mut roots = yoru.local()?.roots;
            for folder in &folders {
                if !roots.iter().any(|root| holds(folder, root)) {
                    roots.push(folder.display().to_string());
                }
            }
            yoru.set_local_folders(&roots)
        };
        Change::new(send)
            .makes_old(Stale::after_local_change())
            .failing("Couldn't add the folder")
            .then(|_, cx| {
                undo::say("Added. Looking for anime in it…", cx);
            })
            .send(cx);
    };
    layers::ask(question, add, window, cx);
}

fn ends(path: &Path, wanted: &[&str]) -> bool {
    let end = path.extension().map(|end| end.to_string_lossy().to_lowercase()).unwrap_or_default();
    wanted.contains(&end.as_str())
}

fn shortcut(path: &Path) -> Option<String> {
    let small = path.metadata().is_ok_and(|about| about.is_file() && about.len() <= LARGEST_SHORTCUT);
    let bytes = small.then(|| std::fs::read(path).ok())??;
    let text = String::from_utf8_lossy(&bytes);
    text.lines().find_map(|line| line.trim().strip_prefix("URL=")).map(str::to_string)
}

pub fn dropped(paths: &[PathBuf], window: &mut Window, cx: &mut App) {
    if let Some(link) = paths.iter().filter(|path| ends(path, &["url"])).find_map(|path| shortcut(path)) {
        return super::open_with(&link, window, cx);
    }
    if paths.iter().any(|path| ends(path, &["torrent"])) {
        undo::warn(Meaning::Torrent.problem(), None, cx);
        return;
    }
    let mut folders: Vec<PathBuf> = Vec::new();
    for path in paths {
        let folder = match path {
            path if path.is_dir() => Some(path.as_path()),
            path if ends(path, &VIDEOS) => path.parent(),
            _ => None,
        };
        folders.extend(folder.filter(|folder| !folders.iter().any(|own| own == folder)).map(Path::to_path_buf));
    }
    if folders.is_empty() {
        undo::warn("Drop a folder or a video to add it to your library.", None, cx);
        return;
    }
    add_folders(folders, window, cx);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_same_folder_is_never_added_twice() {
        assert!(holds(Path::new("D:\\Anime\\"), "d:\\anime") && !holds(Path::new("D:\\Anime"), "D:\\Anime 2"));
        assert!(ends(Path::new("a.MKV"), &VIDEOS) && !ends(Path::new("a.txt"), &VIDEOS));
    }
}
