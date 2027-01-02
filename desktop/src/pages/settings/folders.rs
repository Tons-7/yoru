use std::path::PathBuf;

use gpui::prelude::*;
use gpui::{AnyElement, App, Context, Entity, Role, SharedString, Subscription, Window, div};
use gpui_kit::component::input::{InputEvent, InputState};

use super::act;
use super::bits::{
    Below, answer, breaks, count, ear, gone, input, item, line, pick, save_as, saved, silent, small, stack, told,
    typed, write,
};
use super::facts::{Entry, Ground, clock};
use super::follow::Follow;
use super::own;
use crate::look::{self, Words, u};
use crate::nav;
use crate::parts::button::button;
use crate::parts::card::Tone;
use crate::parts::controls::field;
use crate::parts::{icon, layers, on_phone};
use crate::rules::activity::size;
use crate::rules::options;
use crate::rules::storage::{NewFolder, add_folder, scan_trouble};
use crate::server::downloads::{Cleared, Orphans};
use crate::server::fault::Fault;
use crate::server::library::{Imported, LocalKind};
use crate::server::live::Stale;
use crate::server::system::{Moved, Place as Spot};
use crate::server::{Client, Reply};
use crate::state::fetching::{LocalFolders, SetupNow};
use crate::state::places::{Place, Settings, Tab};
use crate::state::restart::{self, Cause};
use crate::state::store::{self, Change};
use crate::state::undo;

const LOCAL: &str = "local-folders";
const LOCAL_ADD: &str = "local-add";
const PLACES: &str = "folders";
const MOVE: &str = "data-move";
const IN_USE: &str = "in-use";
const ORPHANS: &str = "orphaned-files";
const ORPHANS_SHOWN: usize = 200;

fn path_words(fault: &Fault) -> String {
    let each = fault.details.paths.iter().map(|(path, why)| format!("{path}: {why}")).collect::<Vec<_>>();
    if each.is_empty() { fault.words.clone() } else { each.join("\n") }
}

fn save_folders(
    id: &'static str,
    run: impl Fn(&Client) -> Reply<Vec<String>> + Send + Sync + 'static,
    then: impl Fn(&mut App) + 'static,
    cx: &mut App,
) {
    own::begin(id, cx);
    Change::new(run)
        .makes_old(Stale::after_local_change())
        .then(move |paths, cx| {
            own::done(id, cx);
            let (paths, count) = (paths.clone(), paths.len() as i64);
            store::amend::<LocalFolders>(move |_, now| now.roots = paths.clone(), cx);
            store::amend::<SetupNow>(move |_, now| now.library_folders = count, cx);
            then(cx);
        })
        .otherwise(move |fault, cx| own::blame(id, path_words(fault), cx))
        .send(cx);
}

pub struct Local {
    ground: Entity<Ground>,
    path: Entity<InputState>,
    _ears: [Subscription; 2],
}

impl Local {
    pub fn new(ground: &Entity<Ground>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let empty = if cfg!(windows) { "Paste a folder, like D:\\Anime" } else { "Paste a folder" };
        let path = input(empty, "", window, cx);
        let typing =
            cx.subscribe_in(&path, window, |local: &mut Self, _, event: &InputEvent, window, cx| match event {
                InputEvent::PressEnter { .. } => {
                    let path = typed(&local.path, cx);
                    local.add(&path, window, cx);
                }
                InputEvent::Change => {
                    if !own::busy(LOCAL_ADD, cx) {
                        own::done(LOCAL_ADD, cx);
                    }
                    cx.notify();
                }
                _ => {}
            });
        Self { ground: ground.clone(), path, _ears: [typing, ear(ground, cx)] }
    }

    fn roots(&self, cx: &App) -> Vec<String> {
        let local = self.ground.read(cx).local.as_ref().and_then(|local| local.data(cx));
        local.map(|local| local.roots.clone()).unwrap_or_default()
    }

    fn add(&mut self, path: &str, window: &mut Window, cx: &mut Context<Self>) {
        if own::busy(LOCAL_ADD, cx) {
            return;
        }
        match add_folder(&self.roots(cx), path) {
            NewFolder::Nothing => {}
            NewFolder::AlreadyThere => {
                undo::say("That folder is already in the list", cx);
                write(&self.path, "", window, cx);
            }
            NewFolder::Add(paths) => {
                let (view, handle) = (cx.weak_entity(), window.window_handle());
                let clear = move |cx: &mut App| {
                    let view = view.clone();
                    let _ = handle.update(cx, |_, window, cx| {
                        let _ = view.update(cx, |local, cx| write(&local.path, "", window, cx));
                    });
                };
                save_folders(LOCAL_ADD, move |yoru| yoru.set_local_folders(&paths), clear, cx);
            }
        }
    }

    fn remove(&self, folder: &str, cx: &mut App) {
        let folder = folder.to_string();
        let paths: Vec<_> = self.roots(cx).into_iter().filter(|root| *root != folder).collect();
        let back = move |cx: &mut App| {
            let (folder, key) = (folder.clone(), format!("folder {folder}"));
            let words = format!("Removed {folder}");
            let undone = move |cx: &mut App| {
                let back = move |yoru: &Client| {
                    let mut now = yoru.local()?.roots;
                    if now.contains(&folder) {
                        return Ok(now);
                    }
                    now.push(folder.clone());
                    yoru.set_local_folders(&now)
                };
                save_folders(LOCAL, back, |_| {}, cx);
            };
            undo::offer(words, &key, undone, cx);
        };
        save_folders(LOCAL, move |yoru| yoru.set_local_folders(&paths), back, cx);
    }
}

fn scan(cx: &mut App) {
    let change = Change::new(|yoru| yoru.scan_local()).makes_old(Stale::after_local_change());
    act::send(LOCAL, change, |_, _| {}, cx);
}

fn show(id: &'static str, spot: Spot, path: String, cx: &mut App) {
    act::ask_yoru(id, move |yoru| yoru.show_folder(spot, &path), |_, _| {}, cx);
}

impl Render for Local {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = look::of(cx).clone();
        let ground = self.ground.read(cx);
        let (host, follow) = (ground.host(cx), ground.follow.clone());
        let Some(local) = ground.local.as_ref().and_then(|local| local.data(cx)) else {
            return stack().child(small("Loading…", cx));
        };
        let away = gone(cx);
        let (saving, adding) = (own::busy(LOCAL, cx), own::busy(LOCAL_ADD, cx));
        let off = away.clone().or_else(|| (saving || adding).then(|| "Saving…".into()));
        let trouble = scan_trouble(local.last_scan.as_ref().filter(|_| !local.scanning));
        let rows: Vec<_> = local
            .roots
            .iter()
            .enumerate()
            .map(|(at, folder)| {
                let unread = trouble.roots.contains(folder);
                let (opened, removed) = (folder.clone(), folder.clone());
                item(("folder", at), breaks(folder), "", cx)
                    .aria_label(folder.clone())
                    .when(host, |row| {
                        row.child(
                            button(("folder-open", at), "Open")
                                .name(format!("Open {folder}"))
                                .off(away.clone())
                                .on_click(move |_, _, cx| show(LOCAL, Spot::Library, opened.clone(), cx)),
                        )
                        .child(
                            button(("folder-remove", at), "Remove")
                                .plain()
                                .name(format!("Remove {folder}"))
                                .off(off.clone())
                                .on_click(cx.listener(move |local, _, _, cx| local.remove(&removed, cx))),
                        )
                    })
                    .when(unread, |row| {
                        let words = "Can't be read right now. Its files were left as they were.";
                        row.child(told(("folder-unread", at), Tone::Wait, words, cx))
                    })
            })
            .collect();
        let some = !rows.is_empty();
        let nothing = (!some && !host).then_some("Folders are added on the computer Yoru runs on.");
        let stats = &local.stats;
        let unmatched = stats.unmatched > 0 && !local.titles_pending;
        let mut facts =
            vec![count(stats.files, "file", "files"), count(stats.anime, "show", "shows"), size(stats.bytes)];
        if unmatched {
            facts.push(count(stats.unmatched, "needs a match", "need a match"));
        }
        let empty = typed(&self.path, cx).is_empty();
        let add_off = off.clone().or_else(|| empty.then(|| "Paste a folder first".into()));
        let form = host.then(|| {
            stack()
                .gap(u(4.))
                .pt(u(8.))
                .child(
                    line()
                        .child(div().flex_1().min_w(u(240.)).child(field("folder-path", &self.path, "Folder to add")))
                        .children((!on_phone()).then(|| {
                            button("folder-browse", "Browse…").off(off.clone()).on_click(cx.listener(
                                |_, _, window, cx| {
                                    let view = cx.weak_entity();
                                    let took = move |path: PathBuf, window: &mut Window, cx: &mut App| {
                                        let path = path.to_string_lossy().into_owned();
                                        let _ = view.update(cx, |local, cx| local.add(&path, window, cx));
                                    };
                                    pick(true, "Add a folder of anime you already have", took, window, cx);
                                },
                            ))
                        }))
                        .child(
                            button("folder-add", if adding { "Adding…" } else { "Add folder" })
                                .main()
                                .busy(adding)
                                .off(add_off)
                                .on_click(cx.listener(|local, _, window, cx| {
                                    let path = typed(&local.path, cx);
                                    local.add(&path, window, cx);
                                })),
                        ),
                )
                .children(answer(LOCAL_ADD, cx))
        });
        let files = if unmatched { "Match files" } else { "See files" };
        stack()
            .gap(u(0.))
            .children(Follow::each(follow.as_ref(), "folder", rows, cx))
            .children(nothing.map(|words| small(words, cx)))
            .children(form)
            .when(some, |all| {
                all.child(
                    line()
                        .mt(u(8.))
                        .pt(u(8.))
                        .border_t_1()
                        .border_color(look.line)
                        .child(
                            div().flex_1().min_w(u(200.)).label_words().text_color(look.body).child(facts.join(" · ")),
                        )
                        .child(button("see-files", files).on_click(|_, window, cx| {
                            let all = crate::state::places::Local { kind: LocalKind::All, page: 1 };
                            nav::open(Place::Local(all), window, cx);
                        }))
                        .when(host, |all| {
                            let words = if local.scanning { "Scanning…" } else { "Scan again" };
                            all.child(
                                button("scan", words)
                                    .busy(local.scanning)
                                    .off(off.clone())
                                    .on_click(|_, _, cx| scan(cx)),
                            )
                        }),
                )
            })
            .when(some && local.titles_pending, |all| {
                all.child(small("Waiting for the title list. Your files are matched once it is here.", cx))
            })
            .when(some, |all| {
                let lines = trouble.lines.into_iter().enumerate();
                all.children(lines.map(|(at, words)| told(("scan-trouble", at), Tone::Wait, words, cx)))
            })
            .children(answer(LOCAL, cx))
    }
}

pub struct Places {
    ground: Entity<Ground>,
    _ear: Subscription,
}

impl Places {
    pub fn new(ground: &Entity<Ground>, cx: &mut Context<Self>) -> Self {
        Self { ground: ground.clone(), _ear: ear(ground, cx) }
    }
}

impl Render for Places {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = look::of(cx).clone();
        let ground = self.ground.read(cx);
        let (host, follow) = (ground.host(cx), ground.follow.clone());
        let Some(setup) = ground.setup.data(cx) else { return stack().child(small("Loading…", cx)) };
        let cache = ground.cache.as_ref().and_then(|cache| cache.data(cx));
        let away = cache.is_some_and(|cache| cache.away);
        let lines = ground.with(cx, options::folders);
        let off = gone(cx);
        let rows: Vec<_> = lines
            .into_iter()
            .map(|folder| {
                let (path, spot) = match folder.id.as_str() {
                    "data" => (setup.data_dir.clone(), Some(Spot::Data)),
                    "cache" => (setup.cache_dir.clone(), Some(Spot::Cache)),
                    "bin" => (setup.bin_dir.clone(), Some(Spot::Programs)),
                    _ => (String::new(), None),
                };
                let lost = (folder.id == "cache" && away).then(|| "The episodes drive isn't connected.".into());
                let id = SharedString::from(format!("place-{}", folder.id));
                let name = format!("Open {}", folder.title);
                let own = spot.is_none();
                let (usual, now) = (setup.default_data_dir.clone(), setup.data_dir.clone());
                let buttons = div()
                    .flex()
                    .flex_none()
                    .gap(u(8.))
                    .when(host && folder.id == "data", |all| {
                        all.child(button("data-move", "Move").plain().off(off.clone()).on_click(
                            move |_, window, cx| {
                                Mover::open(usual.clone(), now.clone(), window, cx);
                            },
                        ))
                    })
                    .children(spot.filter(|_| host).map(|spot| {
                        button((id.clone(), 0usize), "Open")
                            .name(name)
                            .off(off.clone().or(lost))
                            .on_click(move |_, _, cx| show(PLACES, spot.clone(), String::new(), cx))
                    }))
                    .when(host && own, |all| {
                        let words = if setup.library_folders > 0 { "Manage" } else { "Add a folder" };
                        all.child(button("own-files", words).on_click(|_, window, cx| {
                            nav::open(Place::Settings(Settings::on(Tab::Library)), window, cx);
                        }))
                    });
                let about = div().small_words().text_color(look.muted).child(folder.about.clone());
                let path = (!path.is_empty()).then(|| {
                    div()
                        .pt(u(4.))
                        .flex()
                        .gap(u(8.))
                        .small_words()
                        .text_color(look.body)
                        .child(icon("folder").flex_none().mt(u(2.)).size(u(16.)).text_color(look.muted))
                        .child(div().flex_1().min_w_0().child(breaks(&path)))
                });
                div()
                    .id(id)
                    .role(Role::ListItem)
                    .aria_label(folder.title.clone())
                    .w_full()
                    .py(u(14.))
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_x(u(16.))
                    .gap_y(u(10.))
                    .border_t_1()
                    .border_color(look.line)
                    .child(
                        div()
                            .flex_1()
                            .min_w(u(240.))
                            .flex()
                            .flex_col()
                            .gap(u(2.))
                            .child(div().label_words().text_color(look.text).child(folder.title.clone()))
                            .child(about)
                            .children(path),
                    )
                    .child(buttons)
            })
            .enumerate()
            .map(|(at, row)| if at == 0 { row.border_t_0().pt(u(6.)) } else { row })
            .collect();
        let foot = "To move episodes or programs, exit Yoru, move the whole folder yourself, then change cache_dir or \
                    bin_dir in config.toml.";
        stack().gap(u(0.)).children(Follow::each(follow.as_ref(), "place", rows, cx)).children(answer(PLACES, cx)).when(
            host,
            |all| {
                all.child(
                    line()
                        .pt(u(14.))
                        .gap_x(u(16.))
                        .border_t_1()
                        .border_color(look.line)
                        .child(small(foot, cx).flex_1().min_w(u(240.)))
                        .child(
                            button("show-config", "Show config.toml")
                                .plain()
                                .off(off)
                                .on_click(|_, _, cx| show(PLACES, Spot::Config, String::new(), cx)),
                        ),
                )
            },
        )
    }
}

fn moved_words(moved: &Moved) -> (Tone, String) {
    let Moved { data_dir, copied, restart, same } = moved;
    match (same, restart, copied) {
        (true, ..) => (Tone::Good, "Already using that folder.".into()),
        (_, true, true) => (Tone::Good, format!("Saved: {data_dir}, with your history copied there. Restarting Yoru…")),
        (_, true, false) => (Tone::Good, format!("Saved: {data_dir}. Restarting Yoru…")),
        (_, _, copied) => {
            let rest = if *copied { " Your history was copied there." } else { "" };
            let words = format!("Saved: {data_dir}. Exit Yoru and open it again to use it.{rest}");
            (Tone::Wait, words)
        }
    }
}

struct Mover {
    usual: String,
    path: Entity<InputState>,
    taken: Option<(String, i64)>,
    moved: Option<Moved>,
    _ears: [Subscription; 2],
}

impl gpui::Focusable for Mover {
    fn focus_handle(&self, cx: &App) -> gpui::FocusHandle {
        self.path.focus_handle(cx)
    }
}

impl Mover {
    fn open(usual: String, now: String, window: &mut Window, cx: &mut App) {
        if !own::busy(MOVE, cx) {
            own::done(MOVE, cx);
        }
        let kept = own::install(cx);
        let view = cx.new(|cx| {
            let empty = if cfg!(windows) { "D:\\Yoru\\data" } else { "Paste a folder" };
            let path = input(empty, "", window, cx);
            let typing = cx.subscribe(&path, |mover: &mut Self, _, event: &InputEvent, cx| match event {
                InputEvent::PressEnter { .. } => mover.go(false, cx),
                InputEvent::Change => {
                    mover.taken = None;
                    cx.notify();
                }
                _ => {}
            });
            let heard = cx.observe(&kept, |_, _, cx| cx.notify());
            let usual = if usual.is_empty() { now } else { usual };
            Self { usual, path, taken: None, moved: None, _ears: [typing, heard] }
        });
        layers::dialog("Move history and settings", view, 560., window, cx);
    }

    fn choose(&mut self, path: String, window: &mut Window, cx: &mut Context<Self>) {
        self.taken = None;
        write(&self.path, path, window, cx);
        cx.notify();
    }

    fn go(&mut self, use_existing: bool, cx: &mut Context<Self>) {
        if own::busy(MOVE, cx) {
            return;
        }
        let path = match &self.taken {
            Some((path, _)) if use_existing => path.clone(),
            _ => typed(&self.path, cx),
        };
        self.taken = None;
        own::begin(MOVE, cx);
        let (asked, view, refused) = (path.clone(), cx.weak_entity(), cx.weak_entity());
        Change::new(move |yoru| yoru.move_data(&asked, use_existing))
            .then(move |moved: &Moved, cx| {
                own::done(MOVE, cx);
                if moved.restart && !moved.same {
                    restart::begin(Cause::Move, cx);
                }
                let (told, moved) = (moved_words(moved).1, moved.clone());
                let shown = view.update(cx, |mover, cx| {
                    mover.moved = Some(moved);
                    cx.notify();
                });
                if shown.is_err() {
                    undo::say(told, cx);
                }
            })
            .otherwise(move |fault, cx| {
                if fault.status == 409 && fault.details.existing {
                    own::done(MOVE, cx);
                    let taken = Some((path.clone(), fault.details.modified));
                    let _ = refused.update(cx, |mover, cx| {
                        mover.taken = taken;
                        cx.notify();
                    });
                } else {
                    own::blame(MOVE, fault.words.clone(), cx);
                    if refused.upgrade().is_none() {
                        undo::warn(fault.words.clone(), None, cx);
                    }
                }
            })
            .send(cx);
    }
}

impl Render for Mover {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let busy = own::busy(MOVE, cx);
        let close = |words: &'static str| {
            button("cancel", words).plain().off(busy.then(|| "Moving…".into())).on_click(|_, window, cx| {
                layers::close(window, cx);
            })
        };
        if let Some(moved) = &self.moved {
            let (tone, words) = moved_words(moved);
            return stack().child(told("moved", tone, words, cx)).child(line().justify_end().child(close("Done")));
        }
        let help = format!("Leave it empty for the default ({}).", self.usual);
        let all = stack()
            .gap(u(12.))
            .child(small(help, cx))
            .child(small("Yoru has to restart to use the new folder.", cx))
            .child(
                line()
                    .child(div().flex_1().min_w(u(240.)).child(field(
                        "data-path",
                        &self.path,
                        "New folder for history and settings",
                    )))
                    .child(button("data-browse", "Browse…").off(busy.then(|| "Moving…".into())).on_click(cx.listener(
                        |_, _, window, cx| {
                            let view = cx.weak_entity();
                            let took = move |path: PathBuf, window: &mut Window, cx: &mut App| {
                                let path = path.to_string_lossy().into_owned();
                                let _ = view.update(cx, |mover, cx| mover.choose(path, window, cx));
                            };
                            pick(true, "Choose where Yoru keeps your history and settings", took, window, cx);
                        },
                    ))),
            );
        let own_folder = button("data-own", "Use Yoru's own folder")
            .plain()
            .on_click(cx.listener(|mover, _, window, cx| mover.choose("data".into(), window, cx)));
        let all = all.child(div().flex().child(own_folder));
        if let Some((_, modified)) = &self.taken {
            let day = clock().date(*modified).strftime("%b %-d, %Y").to_string();
            let when = if *modified > 0 { format!(", last changed {day}") } else { String::new() };
            let words = format!(
                "That folder already has a Yoru history{when}. Switching opens that one; what you have now stays \
                 where it is."
            );
            return all.child(told("data-taken", Tone::Wait, words, cx)).child(
                line().justify_end().child(close("Cancel")).child(
                    button("data-use", "Use that history")
                        .main()
                        .busy(busy)
                        .on_click(cx.listener(|mover, _, _, cx| mover.go(true, cx))),
                ),
            );
        }
        all.children(answer(MOVE, cx)).child(
            line().justify_end().child(close("Cancel")).child(
                button("data-go", if busy { "Moving…" } else { "Move here" })
                    .main()
                    .busy(busy)
                    .off(gone(cx))
                    .on_click(cx.listener(|mover, _, _, cx| mover.go(false, cx))),
            ),
        )
    }
}

fn cleared_words(got: &Cleared) -> Result<String, String> {
    let one = |number: i64, one: &str, many: &str| count(number, one, many);
    if got.failed > 0 {
        let failed = one(got.failed, "episode", "episodes");
        return Err(format!("{failed} couldn't be removed. Try again in a minute."));
    }
    Ok(match got.removed {
        ..=0 => "Nothing to clear: the rest is playing, still downloading, or kept".into(),
        removed => format!("Cleared {}, freed {}", one(removed, "download", "downloads"), size(got.freed_bytes)),
    })
}

pub fn clear_button(entry: &Entry, cx: &App) -> impl IntoElement + use<> {
    let away = entry.notes.is_empty().then(|| gone(cx)).unwrap_or_else(|| Some("Connect the drive first".into()));
    let words = if entry.busy { "Clearing…" } else { "Clear episodes not kept" };
    button("clear", words).busy(entry.busy).off(away).on_click(|_, window, cx| {
        let words = "Kept episodes, and what's playing or downloading, stay.";
        let run = |_: &mut Window, cx: &mut App| {
            let change = Change::new(|yoru| yoru.clear_downloads(true)).makes_old(Stale::after_download_change());
            let took = |got: &Cleared, cx: &mut App| match cleared_words(got) {
                Ok(words) => own::tell(IN_USE, words, cx),
                Err(words) => own::blame(IN_USE, words, cx),
            };
            act::send(IN_USE, change, took, cx);
        };
        act::sure("Clear episodes not kept?", words, "Clear episodes not kept", run, window, cx);
    })
}

pub struct Leftovers {
    found: Option<Orphans>,
    _ear: Subscription,
}

fn removed_words(got: &Orphans) -> String {
    let kept = if got.kept.is_empty() { String::new() } else { format!(" · kept {} now in use", got.kept.len()) };
    format!("Removed {} · freed {}{kept}", got.removed, size(got.freed_bytes))
}

impl Leftovers {
    pub fn new(ground: &Entity<Ground>, cx: &mut Context<Self>) -> Self {
        Self { found: None, _ear: ear(ground, cx) }
    }

    pub fn find_button(left: &Entity<Self>, cx: &App) -> Option<AnyElement> {
        if left.read(cx).found.is_some() {
            return None;
        }
        let (busy, left) = (own::busy(ORPHANS, cx), left.clone());
        let find = move |_: &gpui::ClickEvent, _: &mut Window, cx: &mut App| left.update(cx, |left, cx| left.find(cx));
        let words = if busy { "Looking…" } else { "Find" };
        Some(button("orphans-find", words).busy(busy).off(gone(cx)).on_click(find).into_any_element())
    }

    fn find(&mut self, cx: &mut Context<Self>) {
        self.found = None;
        let view = cx.weak_entity();
        let took = move |got: &Orphans, cx: &mut App| {
            if got.files.is_empty() {
                return own::tell(ORPHANS, "Nothing orphaned.", cx);
            }
            let got = got.clone();
            let _ = view.update(cx, |left, cx| {
                left.found = Some(got);
                cx.notify();
            });
        };
        act::ask_yoru(ORPHANS, |yoru| yoru.orphans(), took, cx);
    }

    fn delete(&mut self, cx: &mut Context<Self>) {
        let Some(found) = &self.found else { return };
        let names: Vec<String> = found.files.iter().map(|file| file.name.clone()).collect();
        let view = cx.weak_entity();
        let change = Change::new(move |yoru| yoru.remove_orphans(&names)).makes_old(Stale::after_download_change());
        let took = move |got: &Orphans, cx: &mut App| {
            own::tell(ORPHANS, removed_words(got), cx);
            let _ = view.update(cx, |left, cx| {
                left.found = None;
                cx.notify();
            });
        };
        act::send(ORPHANS, change, took, cx);
    }
}

impl Below for Leftovers {
    fn empty(&self, cx: &App) -> bool {
        self.found.is_none() && silent(ORPHANS, cx)
    }
}

impl Render for Leftovers {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (busy, off) = (own::busy(ORPHANS, cx), gone(cx));
        let Some(found) = &self.found else {
            return stack().children(answer(ORPHANS, cx));
        };
        let count = found.files.len();
        let bytes = found.files.iter().map(|file| file.bytes).sum();
        let rest = count.saturating_sub(ORPHANS_SHOWN);
        let rest = (rest > 0).then(|| div().py(u(8.)).child(small(format!("and {rest} more"), cx)));
        let rows = found.files.iter().enumerate().take(ORPHANS_SHOWN);
        let rows: Vec<_> =
            rows.map(|(at, file)| item(("orphan", at), file.name.clone(), size(file.bytes), cx)).collect();
        stack()
            .child(
                line()
                    .child(small(format!("{count} found · {}", size(bytes)), cx).flex_1())
                    .child(button("orphans-cancel", "Cancel").plain().on_click(cx.listener(|left, _, _, cx| {
                        left.found = None;
                        cx.notify();
                    })))
                    .child(
                        button("orphans-delete", if busy { "Deleting…".into() } else { format!("Delete {count}") })
                            .red()
                            .busy(busy)
                            .off(off)
                            .on_click(cx.listener(|left, _, _, cx| left.delete(cx))),
                    ),
            )
            .child(
                div()
                    .id("orphans")
                    .w_full()
                    .max_h(u(220.))
                    .overflow_y_scroll()
                    .restrict_scroll_to_axis()
                    .children(rows)
                    .children(rest),
            )
            .children(answer(ORPHANS, cx))
    }
}

fn imported_words(got: &Imported) -> String {
    let more = |number: i64, words: &str| if number > 0 { format!(", {number} {words}") } else { String::new() };
    format!(
        "Imported {}{}{}. Connected trackers get them on the next sync.",
        count(got.entries, "entry", "entries"),
        more(got.favourites, "favourited"),
        more(got.skipped, "skipped"),
    )
}

fn export(plain: bool, window: &mut Window, cx: &mut App) {
    let name = if plain { "yoru-library.txt" } else { "yoru-library.json" };
    let took = move |path: PathBuf, _: &mut Window, cx: &mut App| {
        let kept = path.clone();
        let run = move |yoru: &crate::server::Client| yoru.export_library(&path, plain);
        act::ask_yoru("export", run, move |_, cx| own::tell("export", saved(&kept), cx), cx);
    };
    save_as(name, took, window, cx);
}

fn import(path: PathBuf, _: &mut Window, cx: &mut App) {
    let run = move |yoru: &crate::server::Client| match std::fs::read(&path) {
        Ok(bytes) => yoru.import_library(&bytes),
        Err(_) => Err(Fault::words(crate::server::fault::Trouble::OwnFile, "That file couldn't be read.")),
    };
    let change = Change::new(run).makes_old(Stale::after_list_change());
    act::send("import", change, |got, cx| own::tell("import", imported_words(got), cx), cx);
}

fn back_up(window: &mut Window, cx: &mut App) {
    let handle = window.window_handle();
    let ask = move |_: &(), cx: &mut App| {
        let took = |path: PathBuf, _: &mut Window, cx: &mut App| {
            let kept = path.clone();
            let run = move |yoru: &crate::server::Client| yoru.back_up(&path, |_| true);
            act::ask_yoru("full-backup", run, move |_, cx| own::tell("full-backup", saved(&kept), cx), cx);
        };
        let _ = handle.update(cx, |_, window, cx| save_as("yoru-backup.db", took, window, cx));
    };
    act::ask_yoru("full-backup", |yoru| yoru.can_back_up(), ask, cx);
}

fn restore(path: PathBuf, window: &mut Window, cx: &mut App) {
    let name = path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
    let words = format!("{name} replaces everything here, then Yoru restarts. The current data is kept beside it.");
    let run = move |_: &mut Window, cx: &mut App| {
        let path = path.clone();
        let change = Change::new(move |yoru| yoru.restore(&path)).makes_old(Stale::everything());
        let took = |got: &crate::server::system::Restored, cx: &mut App| {
            if got.restart {
                restart::begin(Cause::Restore, cx);
            }
        };
        act::send("restore-backup", change, took, cx);
    };
    act::sure("Restore this backup?", words, "Replace everything", run, window, cx);
}

pub fn backup_buttons(entry: &Entry, cx: &App) -> impl IntoElement + use<> {
    let (busy, off) = (entry.busy, gone(cx));
    let made = |id: &'static str, words: &'static str| button(id, words).busy(busy).off(off.clone());
    match entry.id {
        "export" => line()
            .w_auto()
            .child(made("export-json", "JSON").on_click(|_, window, cx| export(false, window, cx)))
            .child(made("export-text", "Text").on_click(|_, window, cx| export(true, window, cx))),
        "import" => line().w_auto().child(
            made("import-file", if busy { "Importing…" } else { "Choose file" })
                .on_click(|_, window, cx| pick(false, "Choose a list to import", import, window, cx)),
        ),
        "full-backup" => line().w_auto().child(
            made("backup-save", if busy { "Saving…" } else { "Download" })
                .on_click(|_, window, cx| back_up(window, cx)),
        ),
        _ => line().w_auto().child(
            made("backup-pick", if busy { "Restoring…" } else { "Choose backup" })
                .on_click(|_, window, cx| pick(false, "Choose a full backup", restore, window, cx)),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clearing_says_what_happened() {
        let got = |removed, freed_bytes, failed| cleared_words(&Cleared { removed, freed_bytes, failed });
        assert_eq!(got(1, 1 << 30, 0), Ok("Cleared 1 download, freed 1.0 GB".into()));
        assert_eq!(got(0, 0, 0), Ok("Nothing to clear: the rest is playing, still downloading, or kept".into()));
        assert_eq!(got(3, 5, 1), Err("1 episode couldn't be removed. Try again in a minute.".into()));
    }

    #[test]
    fn an_import_names_only_what_there_was() {
        let got = |entries, favourites, skipped| imported_words(&Imported { entries, favourites, skipped });
        assert_eq!(got(1, 0, 0), "Imported 1 entry. Connected trackers get them on the next sync.");
        assert!(got(12, 3, 2).starts_with("Imported 12 entries, 3 favourited, 2 skipped."));
    }

    #[test]
    fn a_moved_history_says_what_is_next() {
        let moved = |copied, restart, same| Moved { data_dir: "D:\\x".into(), copied, restart, same };
        assert_eq!(moved_words(&moved(false, false, true)).1, "Already using that folder.");
        assert!(moved_words(&moved(true, true, false)).1.ends_with("Restarting Yoru…"));
        let (tone, words) = moved_words(&moved(true, false, false));
        assert!(tone == Tone::Wait && words.ends_with("Your history was copied there."));
    }
}
