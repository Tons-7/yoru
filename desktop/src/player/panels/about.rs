use std::time::Duration;

use gpui::prelude::*;
use gpui::{App, Axis, ClickEvent, Context, Div, Entity, Role, ScrollHandle, SharedString, Task, Window, div};
use gpui_kit::TestSupportExt as _;

use super::bits::plain;
use super::chat::copy;
use super::copy_out::{self, Copying};
use super::desk::{Desk, Do, Playing, Words};
use super::room::session;
use super::work::{ask, language};
use crate::actions::{self, Action, Focus, Show, Thing, clock};
use crate::look::{self, Look, Words as _, u};
use crate::nav;
use crate::parts::button::{Button, button, icon_button};
use crate::parts::controls::skeleton;
use crate::parts::glide::Glide;
use crate::parts::layers::At;
use crate::parts::{icon, on_phone, ring_inside};
use crate::player::bars::{outside_settings, outside_words};
use crate::rules::activity::size;
use crate::rules::downloads::{self as pc, Growth, episode_rows};
use crate::rules::episodes::{Listed, Pull, Row, Scene, Stock, shown_number, title};
use crate::rules::show::{list_label, list_spoken, score_button, score_spoken};
use crate::server::downloads::{Piece, QueueState, Remove};
use crate::server::episodes::Episode;
use crate::server::live::Stale;
use crate::server::shows::Page;
use crate::state::fetching::{AccessNow, DownloadsNow, DriveFull, DriveSpace, EpisodeList, ShowPage, Traffic};
use crate::state::places::{Downloads, Place, Settings, Tab};
use crate::state::store::{Change, Watch, watch};
use crate::state::undo;
use crate::system::shell;

const LONG: usize = 160;
const COPIED_FOR: Duration = Duration::from_secs(2);
const NOTHING_REMOVED: &str = "Nothing could be removed. An episode may be open somewhere, or Yoru can't delete its \
                               files right now.";
const LINK_LASTS: &str = "The link works for 12 hours, or until Yoru restarts.";

#[derive(Clone, Copy, Debug, PartialEq)]
enum Got {
    Here,
    Local,
    Pulling(Pull, i64),
    Queued,
    None,
}

pub struct About {
    desk: Entity<Desk>,
    page: Watch<ShowPage>,
    list: Watch<EpisodeList>,
    traffic: Watch<DownloadsNow>,
    space: Watch<DriveSpace>,
    full: Watch<DriveFull>,
    access: Watch<AccessNow>,
    show: i64,
    scroll: ScrollHandle,
    glide: Glide,
    named: bool,
    more: bool,
    keeping: bool,
    clearing: bool,
    linking: bool,
    linked: bool,
    warned: SharedString,
    copying: Entity<Copying>,
    work: Task<()>,
    said: Task<()>,
}

fn copies(episode: i64, show: i64, traffic: &Traffic) -> Vec<pc::Row> {
    let rows = episode_rows(&traffic.downloads.items, &mut Growth::default(), clock().now_millis);
    let key = episode.to_string();
    rows.into_iter().filter(|row| row.anime_id == show && row.episodes.contains(&key)).collect()
}

fn got(local: bool, show: i64, episode: i64, traffic: Option<&Traffic>) -> Got {
    if local {
        return Got::Local;
    }
    let Some(traffic) = traffic else { return Got::None };
    let rows = copies(episode, show, traffic);
    if rows.iter().any(pc::Row::finished) {
        return Got::Here;
    }
    let lined = traffic.queue.items.iter().find(|item| item.anime_id == show && item.episode == episode);
    let waits = lined.is_some_and(|item| item.state != QueueState::Failed);
    match rows.first() {
        Some(row) if row.pinned || waits => {
            let pull = if row.paused { Pull::Paused } else { Pull::Downloading };
            Got::Pulling(pull, row.percent.floor() as i64)
        }
        _ if waits => Got::Queued,
        _ => Got::None,
    }
}

fn sound_words(desk: &Desk) -> String {
    let tracks = &desk.tracks;
    let playing = tracks.sounds.iter().find(|track| Some(track.id) == tracks.sound);
    playing.and_then(|track| language(&track.language)).map(|name| format!("{name} audio")).unwrap_or_default()
}

fn subtitle_words(desk: &Desk) -> String {
    let tracks = &desk.tracks;
    let named = |name: Option<String>| name.map_or("Subtitles on".into(), |name| format!("{name} subtitles"));
    match tracks.shown {
        _ if !tracks.ready => String::new(),
        Words::Off if tracks.words.is_empty() => "No subtitles".into(),
        Words::Off => "Subtitles off".into(),
        Words::Track(id) => {
            named(tracks.words.iter().find(|track| track.id == id).and_then(|track| language(&track.language)))
        }
        Words::Jimaku(_) => named(Some("Japanese".into())),
        Words::Own => "Your subtitles".into(),
    }
}

fn no_link(playing: &Playing) -> Option<SharedString> {
    let why = if playing.saved { "Not while the saved copy plays" } else { "Once the episode is open" };
    playing.source.is_empty().then(|| why.into())
}

fn fact_line(desk: &Desk, minutes: Option<i64>) -> String {
    let length = desk.moment.length;
    let minutes = if length > 0. { Some((length / 60.).round() as i64) } else { minutes };
    let height = desk.facts.height;
    [
        minutes.filter(|all| *all > 0).map(|all| format!("{all} min")).unwrap_or_default(),
        sound_words(desk),
        subtitle_words(desk),
        if height > 0 { format!("{height}p") } else { String::new() },
    ]
    .into_iter()
    .filter(|part| !part.is_empty())
    .collect::<Vec<_>>()
    .join(" · ")
}

fn row_of(show: i64, episode: &Episode, page: Option<&Page>, all: &[Episode], traffic: Option<&Traffic>) -> Row {
    let clock = clock();
    let none = Default::default();
    let stock = traffic.map_or_else(Stock::default, |now| {
        let rows = episode_rows(&now.downloads.items, &mut Growth::default(), clock.now_millis);
        Stock::of(show, &pc::Sections::sort(rows, &now.queue.items, &none), &now.queue, false)
    });
    let unreleased = page.is_some_and(|page| page.facts.status == "NOT_YET_RELEASED");
    let listed = Listed::of(all, clock.now_millis, unreleased);
    let scene = Scene {
        listed: &listed,
        stock: &stock,
        clock: &clock,
        playing: Some(episode.number),
        next: None,
        lined_up: &Default::default(),
        revealed: &Default::default(),
        removal: Remove::Never,
        compact: false,
        guest: false,
    };
    scene.row(episode)
}

impl About {
    pub fn new(desk: Entity<Desk>, cx: &mut Context<Self>) -> Self {
        let show = desk.read(cx).playing.show;
        cx.observe(&desk, |about, _, cx| about.follow(cx)).detach();
        let scroll = ScrollHandle::new();
        let copying = copy_out::copying(cx);
        cx.observe(&copying, |_, _, cx| cx.notify()).detach();
        let (traffic, space) = (watch(DownloadsNow, cx), watch(DriveSpace, cx));
        cx.observe(traffic.slot(), |about, _, cx| about.warn_big(cx)).detach();
        cx.observe(space.slot(), |about, _, cx| about.warn_big(cx)).detach();
        Self {
            desk,
            page: watch(ShowPage(show), cx),
            list: watch(EpisodeList(show), cx),
            traffic,
            space,
            full: watch(DriveFull(show), cx),
            access: watch(AccessNow, cx),
            show,
            glide: Glide::new(scroll.clone(), Axis::Vertical),
            scroll,
            named: false,
            more: false,
            keeping: false,
            clearing: false,
            linking: false,
            linked: false,
            warned: SharedString::default(),
            copying,
            work: Task::ready(()),
            said: Task::ready(()),
        }
    }

    fn follow(&mut self, cx: &mut Context<Self>) {
        let show = self.desk.read(cx).playing.show;
        if self.show != show {
            (self.show, self.more, self.linked) = (show, false, false);
            self.page = watch(ShowPage(show), cx);
            self.list = watch(EpisodeList(show), cx);
            self.full = watch(DriveFull(show), cx);
        }
        cx.notify();
    }

    fn host(&self, cx: &App) -> bool {
        self.access.data(cx).is_none_or(|access| access.host)
    }

    fn episode(&self, cx: &App) -> Option<Episode> {
        let number = self.desk.read(cx).playing.episode;
        self.list.data(cx)?.items.iter().find(|own| own.number == number).cloned()
    }

    fn thing(&self, cx: &App) -> Option<Thing> {
        let (page, episode) = (self.page.data(cx), self.episode(cx)?);
        let list = self.list.data(cx)?;
        let traffic = self.traffic.data(cx);
        let row = row_of(self.show, &episode, page.as_deref(), &list.items, traffic.as_deref());
        let show = page.map_or_else(|| Show::named(self.show, &self.title(cx), None), |page| Show::from(&*page));
        let mut thing = actions::Episode::listed(&show, &episode, &row);
        thing.here |= self.got(cx) == Got::Here;
        Some(thing.into())
    }

    fn got(&self, cx: &App) -> Got {
        let playing = &self.desk.read(cx).playing;
        let local = playing.local || self.episode(cx).is_some_and(|own| own.local);
        got(local, playing.show, playing.episode, self.traffic.data(cx).as_deref())
    }

    fn title(&self, cx: &App) -> String {
        let own = self.desk.read(cx).playing.title.to_string();
        if own.is_empty() { self.page.data(cx).map(|page| page.title.clone()).unwrap_or_default() } else { own }
    }

    fn label(&self, cx: &App) -> String {
        let number = self.desk.read(cx).playing.episode;
        match self.episode(cx) {
            Some(own) => match title(&own) {
                Some(name) => format!("{}. {name}", shown_number(&own)),
                None => format!("Episode {}", shown_number(&own)),
            },
            None => format!("Episode {number}"),
        }
    }

    fn order(&self, order: Do, cx: &mut Context<Self>) {
        self.desk.update(cx, |desk, cx| desk.asked(order, cx));
    }

    fn act(
        &self,
        id: &'static str,
        action: Action,
        sign: &'static str,
        thing: &Thing,
        cx: &mut Context<Self>,
    ) -> Option<Button> {
        let offer = actions::offer(action, thing, cx)?;
        let own = thing.clone();
        let run = move |_: &ClickEvent, window: &mut Window, cx: &mut App| actions::run(action, &own, window, cx);
        let off = offer.off.clone().map(SharedString::from);
        Some(button(id, offer.words).icon(sign).off(off).on_click(run))
    }

    fn big(&self, cx: &App) -> Option<(pc::Row, i64)> {
        let playing = &self.desk.read(cx).playing;
        let budget = self.space.data(cx)?.budget;
        let traffic = self.traffic.data(cx)?;
        let rows = copies(playing.episode, playing.show, &traffic);
        let row = rows.into_iter().find(|row| row.info_hash.eq_ignore_ascii_case(&playing.hash))?;
        (!playing.local && budget > 0 && !row.kept && row.total_bytes > budget).then_some((row, budget))
    }

    fn warn_big(&mut self, cx: &mut Context<Self>) {
        let hash = self.desk.read(cx).playing.hash.clone();
        if hash.is_empty() || self.warned.as_ref() == hash {
            return;
        }
        let Some((row, budget)) = self.big(cx) else { return };
        self.warned = hash.into();
        let words = format!("{} Keep it under This episode.", big_words(&row, budget));
        self.desk.update(cx, |_, cx| cx.emit(Do::Say(words.into())));
    }

    fn keep(&mut self, row: &pc::Row, cx: &mut Context<Self>) {
        self.keeping = true;
        let (hash, file) = (row.info_hash.clone(), row.file);
        let (done, failed) = (cx.weak_entity(), cx.weak_entity());
        Change::new(move |yoru| {
            let piece = file.map_or(Piece::Whole(&hash), |file| Piece::File(&hash, file));
            yoru.keep_download(piece, true)
        })
        .in_line("downloads")
        .makes_old(Stale::after_download_change())
        .then(move |_, cx| {
            done.update(cx, |about, _| about.keeping = false).ok();
        })
        .otherwise(move |fault, cx| {
            failed.update(cx, |about, _| about.keeping = false).ok();
            undo::warn(fault.words.clone(), None, cx);
        })
        .send(cx);
        cx.notify();
    }

    fn clear(&mut self, cx: &mut Context<Self>) {
        self.clearing = true;
        let show = self.show;
        let (done, failed) = (cx.weak_entity(), cx.weak_entity());
        Change::new(move |yoru| yoru.make_room(show))
            .in_line("downloads")
            .makes_old(Stale::after_download_change())
            .then(move |removed, cx| {
                done.update(cx, |about, _| about.clearing = false).ok();
                if *removed == 0 {
                    undo::warn(NOTHING_REMOVED, None, cx);
                }
            })
            .otherwise(move |fault, cx| {
                failed.update(cx, |about, _| about.clearing = false).ok();
                undo::warn(fault.words.clone(), None, cx);
            })
            .send(cx);
        cx.notify();
    }

    fn elsewhere(&mut self, cx: &mut Context<Self>) {
        let playing = self.desk.read(cx).playing.clone();
        if self.linking || playing.source.is_empty() {
            return;
        }
        self.linking = true;
        let title = match playing.film {
            true => playing.title.to_string(),
            false => format!("{} · Episode {}", playing.title, playing.episode),
        };
        self.work = ask(
            cx,
            move |yoru| yoru.outside_link(&playing.source),
            move |about, reply, cx| {
                about.linking = false;
                match reply {
                    Ok(link) => {
                        if !session(cx).read(cx).inside() {
                            about.order(Do::Pause, cx);
                        }
                        shell::play_elsewhere(&link.url, &title);
                    }
                    Err(fault) => drop(undo::warn(fault.words.clone(), None, cx)),
                }
                cx.notify();
            },
        );
        cx.notify();
    }

    fn link(&mut self, cx: &mut Context<Self>) {
        let source = self.desk.read(cx).playing.source.clone();
        if self.linking || source.is_empty() {
            return;
        }
        self.linking = true;
        self.work = ask(
            cx,
            move |yoru| yoru.outside_link(&source),
            |about, reply, cx| {
                about.linking = false;
                match reply {
                    Ok(link) => {
                        copy(link.url, cx);
                        about.linked = true;
                        about.said = cx.spawn(async move |about, cx| {
                            cx.background_executor().timer(COPIED_FOR).await;
                            about
                                .update(cx, |about, cx| {
                                    about.linked = false;
                                    cx.notify();
                                })
                                .ok();
                        });
                    }
                    Err(fault) => {
                        undo::warn(fault.words, None, cx);
                    }
                }
                cx.notify();
            },
        );
        cx.notify();
    }

    pub fn name_line(&self, look: &Look, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let (over, ring) = (look.control, ring_inside(look));
        let name = self.title(cx);
        let lone = self.desk.read(cx).playing.lone;
        div()
            .id("about-show")
            .role(Role::Link)
            .aria_label(format!("Go to {name}"))
            .tab_index(0)
            .flex()
            .items_center()
            .gap(u(4.))
            .min_h(u(44.))
            .rounded(u(8.))
            .px(u(12.))
            .cursor_pointer()
            .hover(move |row| row.bg(over))
            .focus_visible(move |row| row.shadow(ring))
            .on_click(cx.listener(|about, _: &ClickEvent, _, cx| about.order(Do::ToShow, cx)))
            .child(
                div()
                    .min_w_0()
                    .map(|it| if lone { it.section_words() } else { it.strong_words() })
                    .text_color(if lone { look.text } else { look.accent_text })
                    .line_clamp(2)
                    .child(if name.is_empty() { "Go to the show".to_string() } else { name }),
            )
            .child(icon("chevron-right").size(u(16.)).flex_none().text_color(look.accent_text))
            .test_support()
    }

    pub fn name_above(&mut self, above: bool) {
        self.named = above;
    }

    fn head(&self, look: &Look, cx: &mut Context<Self>) -> Div {
        let minutes = self.page.data(cx).and_then(|page| page.facts.minutes);
        let facts = fact_line(self.desk.read(cx), minutes);
        let lone = self.desk.read(cx).playing.lone;
        div().flex().flex_col().when(!self.named, |all| all.child(self.name_line(look, cx))).child(
            div()
                .px(u(12.))
                .flex()
                .flex_col()
                .gap(u(4.))
                .when(!lone, |all| all.child(div().section_words().text_color(look.text).child(self.label(cx))))
                .when(!facts.is_empty(), |all| all.child(div().small_words().text_color(look.muted).child(facts))),
        )
    }

    fn synopsis(&self, look: &Look, cx: &mut Context<Self>) -> Option<Div> {
        let words = self.episode(cx).and_then(|own| own.overview).unwrap_or_default();
        let release = self.desk.read(cx).playing.release.clone();
        if words.trim().is_empty() && release.is_empty() {
            return None;
        }
        let long = words.chars().count() > LONG;
        let more = self.more;
        let turn = cx.listener(|about, _: &ClickEvent, _, cx| {
            about.more = !about.more;
            cx.notify();
        });
        let words = (!words.trim().is_empty()).then(|| {
            let text = div().w_full().min_w_0().body_words().text_color(look.body);
            if long && !more { text.line_clamp(3).text_ellipsis().child(words) } else { text.child(words) }
        });
        let release = (!release.is_empty() && (more || !long))
            .then(|| div().small_words().text_color(look.muted).child(format!("Release: {release}")));
        Some(div().px(u(12.)).flex().flex_col().gap(u(6.)).children(words).children(release).when(long, |all| {
            let words = if more { "Show less" } else { "Show more" };
            let turn = button("about-more", words).plain().on_click(turn);
            all.child(div().flex().ml(u(-16.)).child(turn))
        }))
    }

    fn mine(&self, cx: &mut Context<Self>) -> Div {
        let row = div().px(u(12.)).flex().flex_wrap().gap(u(8.));
        let Some(page) = self.page.data(cx) else {
            return row.child(skeleton("about-list").block(220., 44.));
        };
        let panel = |focus: Focus| {
            let show = Show::from(&*page);
            move |event: &ClickEvent, window: &mut Window, cx: &mut App| {
                actions::list_panel(&show, At::Point(event.position()), focus, window, cx);
            }
        };
        let thing = Thing::Show(Show::from(&*page));
        let loved = actions::offer(Action::Favourite, &thing, cx).and_then(|offer| offer.ticked) == Some(true);
        let love = move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
            actions::run(Action::Favourite, &thing, window, cx);
        };
        let sign = if page.list_status.is_some() { "bookmark" } else { "plus" };
        row.child(
            button("about-status", list_label(page.list_status))
                .icon(sign)
                .after("chevron-down")
                .name(list_spoken(page.list_status, &page.title))
                .on_click(panel(Focus::Status)),
        )
        .child(
            button("about-score", score_button(page.score))
                .icon("star")
                .name(format!("Your score: {}", score_spoken(page.score)))
                .on_click(panel(Focus::Score)),
        )
        .child(
            icon_button("about-love", if loved { "heart-fill" } else { "heart" }, "Favourite")
                .usual()
                .on(loved)
                .on_click(love),
        )
    }

    fn state(&self, look: &Look, cx: &mut Context<Self>) -> Div {
        let row = div().px(u(12.)).flex().flex_wrap().gap(u(8.));
        let thing = self.thing(cx);
        let release = {
            let off = self.desk.read(cx).cannot.release.clone();
            let choose = cx.listener(|about, _: &ClickEvent, _, cx| about.order(Do::ChooseRelease, cx));
            button("about-release", "Choose release").icon("arrow-left-right").off(off).on_click(choose)
        };
        let row = row.child(release);
        let still = |sign: &'static str, words: String| {
            div()
                .flex()
                .items_center()
                .gap(u(8.))
                .h(u(44.))
                .px(u(8.))
                .label_words()
                .text_color(look.good)
                .child(icon(sign).size(u(18.)).text_color(look.good))
                .child(words)
        };
        let waits = |words: String| {
            button("about-queue", words).icon("download").on_click(|_, window, cx| {
                nav::open(Place::Downloads(Downloads::default()), window, cx);
            })
        };
        match self.got(cx) {
            Got::Here => row.child(still("circle-check", "Downloaded".into())),
            Got::Local => row.child(still("circle-check", "Local file".into())),
            Got::Queued => row.child(waits("Queued".into())),
            Got::Pulling(pull, percent) => row.child(waits(format!("{} {percent}%", pull.word()))),
            Got::None => {
                let get =
                    thing.as_ref().and_then(|thing| self.act("about-get", Action::Download, "download", thing, cx));
                row.children(get)
            }
        }
    }

    fn rows(&self, cx: &mut Context<Self>) -> Div {
        let list = div().px(u(4.)).flex().flex_col();
        let thing = self.thing(cx);
        let from = |id: &'static str, action: Action, sign: &'static str, cx: &mut Context<Self>| {
            let thing = thing.clone()?;
            let offer = actions::offer(action, &thing, cx)?;
            let off = offer.off.map(SharedString::from);
            let run = move |window: &mut Window, cx: &mut App| actions::run(action, &thing, window, cx);
            Some(plain(id, offer.words, Some(sign)).off(off).does(run))
        };
        let keep = from("about-keep", Action::Keep, "save", cx);
        let folder = from("about-folder", Action::ShowInFolder, "folder-open", cx);
        let discuss = from("about-discuss", Action::Discuss, "message-circle", cx);
        let chosen = self.desk.read(cx).prefs(cx).word("playback.player").to_string();
        let (outside, inside) = outside_words(&chosen);
        let desk = self.desk.clone();
        let outside = plain("about-outside", outside, Some("external-link")).does(move |window, cx| match inside {
            true => outside_settings(window, cx),
            false => desk.update(cx, |desk, cx| desk.asked(Do::Outside, cx)),
        });
        let about = cx.weak_entity();
        let no_link = no_link(&self.desk.read(cx).playing);
        let words = match (self.linking, self.linked) {
            (true, _) => "Making the link…",
            (_, true) => "Copied",
            _ => "Link for other apps",
        };
        let link = plain("about-link", words, Some(if self.linked { "check" } else { "link" }))
            .under(LINK_LASTS)
            .off(no_link.clone())
            .does(move |_, cx| {
                about.update(cx, |about, cx| about.link(cx)).ok();
            });
        let about = cx.weak_entity();
        let elsewhere = shell::get().is_some().then(|| {
            plain("about-elsewhere", "Open in another app", Some("external-link"))
                .under("Plays the original file in VLC, mpv or another player.")
                .off(no_link.clone())
                .does(move |_, cx| {
                    about.update(cx, |about, cx| about.elsewhere(cx)).ok();
                })
        });
        let copying = self.copying.clone();
        let save = match copying.read(cx).now() {
            Some((name, far)) => plain("about-save", "Stop saving the copy", Some("x"))
                .under(format!("{name}: {far}"))
                .does(move |_, cx| copying.update(cx, |copying, cx| copying.stop(cx))),
            None => {
                let playing = self.desk.read(cx).playing.clone();
                plain("about-save", "Save a copy", Some("download"))
                    .under("The original file with its subtitles, to watch without Yoru.")
                    .off(no_link.clone())
                    .does(move |window, cx| {
                        let name = copy_out::named(&playing.release, &playing.title, playing.episode);
                        copy_out::choose(playing.source.clone(), &name, playing.size, window, cx);
                    })
            }
        };
        list.children(keep)
            .children(folder)
            .children((!on_phone()).then_some(outside))
            .children(elsewhere)
            .child(link)
            .child(save)
            .children(discuss)
    }

    fn notes(&self, look: &Look, cx: &mut Context<Self>) -> Option<Div> {
        let note = |words: String| {
            div()
                .mx(u(12.))
                .p(u(12.))
                .rounded(u(8.))
                .bg(look.card)
                .border_1()
                .border_color(look.line)
                .flex()
                .flex_col()
                .gap(u(10.))
                .child(
                    div()
                        .flex()
                        .gap(u(8.))
                        .small_words()
                        .text_color(look.wait)
                        .child(icon("circle-alert").size(u(16.)).flex_none().text_color(look.wait))
                        .child(div().min_w_0().child(words)),
                )
        };
        if let Some((row, budget)) = self.big(cx) {
            let words = big_words(&row, budget);
            let keep = cx.listener(move |about, _: &ClickEvent, _, cx| about.keep(&row, cx));
            let keep = button("about-keep-big", "Keep this episode").main().busy(self.keeping).on_click(keep);
            return Some(note(words).child(div().flex().child(keep)));
        }
        let full = self.full.data(cx).filter(|_| !self.desk.read(cx).playing.local)?;
        if !full.full && full.free_bytes <= 0 {
            return None;
        }
        let words = full_words(&full, self.host(cx));
        let watched = full.watched;
        let label = match (self.clearing, watched) {
            (true, _) => "Removing…".to_string(),
            (_, 1) => "Remove watched episode".into(),
            (_, all) => format!("Remove {all} watched"),
        };
        let clear = cx.listener(|about, _: &ClickEvent, _, cx| about.clear(cx));
        let (words_to, place) = match full.free_bytes {
            0 => ("Storage limit", Place::Settings(Settings::on(Tab::Storage))),
            _ => ("Free space", Place::Downloads(Downloads { this_device: false, free_up: true })),
        };
        let go = move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
            nav::open(place.clone(), window, cx);
        };
        Some(
            note(words).child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(u(8.))
                    .when(watched > 0, |row| {
                        row.child(button("about-clear", label).main().busy(self.clearing).on_click(clear))
                    })
                    .child(button("about-space", words_to).plain().on_click(go)),
            ),
        )
    }
}

fn big_words(row: &pc::Row, budget: i64) -> String {
    let what = if row.file.is_some() { "episode" } else { "release" };
    let (whole, budget) = (size(row.total_bytes), size(budget));
    format!(
        "This {what} is {whole}, bigger than the {budget} of room for watched episodes. It goes once you finish it, \
         unless you keep it."
    )
}

fn full_words(full: &crate::server::downloads::Full, host: bool) -> String {
    let first = match full.free_bytes {
        0 => "Storage is full, so the next episodes aren't loaded ahead.".to_string(),
        free => {
            let named = host && !full.drive.is_empty();
            let where_to =
                crate::rules::activity::capital(if named { crate::here::drive(&full.drive) } else { "the PC" });
            format!("{where_to} has only {} free. When that runs out, episodes stop loading.", size(free))
        }
    };
    let rest = match full.watched {
        0 => return first,
        1 => "the episode".to_string(),
        all => format!("the {all} episodes"),
    };
    format!("{first} Removing {rest} you've watched here frees {}.", size(full.bytes))
}

impl Render for About {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = look::of(cx).clone();
        let failed = self.list.look(cx).words().map(str::to_string);
        let sad = failed.filter(|_| self.list.data(cx).is_none()).map(|words| {
            let again = cx.listener(|about, _: &ClickEvent, _, cx| {
                about.list.again(cx);
                about.page.again(cx);
            });
            div()
                .px(u(12.))
                .flex()
                .items_center()
                .gap(u(8.))
                .child(div().flex_1().min_w_0().body_words().text_color(look.bad).child(words))
                .child(button("about-again", "Try again").on_click(again))
        });
        let body = div()
            .flex()
            .flex_col()
            .gap(u(16.))
            .py(u(8.))
            .child(self.head(&look, cx))
            .children(sad)
            .children(self.synopsis(&look, cx))
            .children(self.notes(&look, cx))
            .child(self.mine(cx))
            .child(self.state(&look, cx))
            .child(self.rows(cx));
        div()
            .relative()
            .size_full()
            .child(
                div()
                    .id("about-scroll")
                    .size_full()
                    .overflow_y_scroll()
                    .restrict_scroll_to_axis()
                    .track_scroll(&self.scroll)
                    .child(body),
            )
            .child(self.glide.wheel())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::server::downloads::{Download, Downloads as Items, Full, Queue, Queued};

    fn traffic(percent: f64, pinned: bool, queued: bool) -> Traffic {
        let row = Download {
            info_hash: "ab".into(),
            anime_id: 7,
            episodes: vec!["3".into()],
            percent,
            pinned,
            files: 1,
            ..Download::default()
        };
        let wish = Queued { anime_id: 7, episode: 3, ep_key: "3".into(), ..Queued::default() };
        Traffic {
            downloads: Items { items: vec![row], ..Items::default() }.into(),
            queue: Queue { items: if queued { vec![wish] } else { Vec::new() }, ..Queue::default() }.into(),
        }
    }

    #[test]
    fn a_saved_copy_gives_its_own_reason() {
        let playing = |source: &str, saved| Playing { source: source.into(), saved, ..Playing::default() };
        assert_eq!(no_link(&playing("/stream/1", false)), None);
        assert_eq!(no_link(&playing("", false)).unwrap(), "Once the episode is open");
        assert_eq!(no_link(&playing("", true)).unwrap(), "Not while the saved copy plays");
    }

    #[test]
    fn the_episode_says_whether_it_is_on_the_pc() {
        assert_eq!(got(true, 7, 3, None), Got::Local);
        assert_eq!(got(false, 7, 3, None), Got::None);
        assert_eq!(got(false, 7, 3, Some(&traffic(100., true, false))), Got::Here);
        assert_eq!(got(false, 7, 4, Some(&traffic(100., true, false))), Got::None);
        assert_eq!(got(false, 7, 3, Some(&traffic(40.7, true, false))), Got::Pulling(Pull::Downloading, 40));
        assert_eq!(got(false, 7, 3, Some(&traffic(40.7, false, false))), Got::None);
    }

    #[test]
    fn a_full_drive_is_told_as_today() {
        let none = Full { full: true, ..Full::default() };
        assert_eq!(full_words(&none, true), "Storage is full, so the next episodes aren't loaded ahead.");
        let few = Full { free_bytes: 1 << 30, drive: "D:".into(), watched: 1, bytes: 1 << 30, ..Full::default() };
        assert!(full_words(&few, true).starts_with("D: has only "));
        assert!(full_words(&few, false).starts_with("The PC has only "));
        assert!(full_words(&few, true).contains(" Removing the episode you've watched here frees "));
    }
}
