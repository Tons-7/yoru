use std::cell::Cell;
use std::ops::Range;
use std::rc::Rc;

use gpui::prelude::*;
use gpui::{
    AnyElement, App, Bounds, ClickEvent, Context, Entity, MouseButton, Pixels, Role, SharedString, Window, canvas, div,
    px,
};
use gpui_kit::TestSupportExt as _;
use gpui_kit::base::v_virtual_list;
use gpui_kit::component::live_region::LiveRegion;
use gpui_kit::component::scroll::Scrollbar;

use super::assign::Assign;
use super::keys::{ask_to_forget, open_folders, plays, scan};
use super::list::{
    Line, State, Under, episode_words, forget_words, heading, kind_of, picked_words, quality, under_name,
};
use super::{LocalFiles, PICKING};
use crate::frame::CloseTop;
use crate::look::{self, Look as Colours, Words, u};
use crate::nav;
use crate::pages::library::views::{self, HEAD, View};
use crate::parts::button::{button, icon_button};
use crate::parts::card::Tone;
use crate::parts::controls::{notice, page_tabs, skeleton};
use crate::parts::empty::{BROKEN, empty};
use crate::parts::layers::{self, At};
use crate::parts::menu::Item;
use crate::parts::rows::episode::tick_box;
use crate::parts::settle::{arrives, settle, slot};
use crate::parts::{BAR, NARROW, Space, icon, on_phone, ring_inside, tip, toast};
use crate::rules::activity::size;
use crate::rules::storage::{file_row, no_files_words};
use crate::server::library::{LocalFile, LocalKind};
use crate::state::places::Place;
use crate::state::store::Look;

const GAP: f32 = 16.;
const RISES: f32 = 12.;
const HEADER: f32 = 36.;
const SHOW: f32 = 340.;
const SIZE: f32 = 76.;
const QUALITY: f32 = 148.;
const ACT: f32 = 152.;
const MORE: f32 = 44.;
const WIDE: f32 = 1480.;
const MIDDLE: f32 = 1080.;
const TICK: f32 = 24.;
const VERY_WIDE: f32 = 1700.;
const BESIDE_NAMES: f32 = 24. + SIZE + QUALITY + ACT + MORE + 5. * GAP;

fn show_width(width: f32) -> f32 {
    if width < VERY_WIDE { SHOW } else { (width - BESIDE_NAMES) / 2. }
}

type Seat = Rc<Cell<Bounds<Pixels>>>;

fn measured(seat: &Seat) -> impl IntoElement + use<> {
    let seat = seat.clone();
    canvas(move |bounds, _, _| seat.set(bounds), |_, _, _, _| {}).absolute().inset_0()
}

fn mark(state: State, look: &Colours, worded: bool) -> AnyElement {
    let ink = match state {
        State::Matched | State::Waiting => look.muted,
        State::NoNumber | State::Unmatched => look.wait,
        State::Missing => look.bad,
    };
    div()
        .flex()
        .items_center()
        .gap(u(6.))
        .small_words()
        .text_color(ink)
        .child(icon(state.icon()).size(u(16.)).text_color(ink))
        .when(worded, |all| all.child(div().min_w_0().truncate().child(state.words())))
        .into_any_element()
}

impl LocalFiles {
    fn shows_apart(&self) -> bool {
        self.width() >= MIDDLE
    }

    fn all_apart(&self) -> bool {
        self.width() >= WIDE
    }

    fn head(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let seat: Seat = Rc::default();
        let place = seat.clone();
        let more = div().relative().flex_none().mr(u(-12.)).child(measured(&seat)).child(
            icon_button("page-more", "ellipsis", "More for local files").opens(false).on_click(
                cx.listener(move |page, _, window, cx| page.page_menu(At::UnderRight(place.get()), window, cx)),
            ),
        );
        div()
            .h(u(HEAD))
            .flex_none()
            .flex()
            .items_center()
            .child(views::title("Library, Local files", window, cx))
            .child(views::switcher(View::Local))
            .child(more)
    }

    fn page_menu(&self, at: At, window: &mut Window, cx: &mut Context<Self>) {
        let page = cx.weak_entity();
        let select = Item::run("Select", move |_, cx| {
            page.update(cx, |page, cx| {
                page.picked.start(None);
                page.rebuild(cx);
            })
            .ok();
        });
        let none = self.files.is_empty().then(|| SharedString::from("No files here"));
        let mut items = vec![select.icon("square-check").off(none)];
        let missing = self.missing(cx);
        if missing > 0 && self.kind != LocalKind::Missing {
            items.push(Item::line());
            let forget = move |window: &mut Window, cx: &mut App| ask_to_forget(missing, window, cx);
            items.push(Item::run(forget_words(missing), forget).icon("trash").red());
        }
        layers::menu("Local files", items, at, window, cx);
    }

    fn tools(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let missing = self.missing(cx);
        let page = cx.weak_entity();
        let mut kinds = page_tabs("kind", "Which files", self.kind);
        for (kind, words) in kind_of(self.kind, missing) {
            kinds = kinds.tab(kind, words);
        }
        let kinds = kinds.on_change(move |kind, window, cx| {
            page.update(cx, |page, cx| page.show_kind(kind, window, cx)).ok();
        });
        let words = heading(self.folders.data(cx).as_deref());
        let forget = (missing > 0 && self.kind == LocalKind::Missing).then(|| {
            button("forget-missing", forget_words(missing))
                .plain()
                .on_click(move |_, window, cx| ask_to_forget(missing, window, cx))
        });
        let narrow = self.width() < NARROW;
        let made = |id: &'static str, sign: &'static str, words: &'static str| {
            if narrow { icon_button(id, sign, words).usual() } else { button(id, words).icon(sign) }
        };
        let again = self.may_scan(cx).then(|| {
            made("scan", "refresh-cw", if self.scanning { "Scanning…" } else { "Scan again" })
                .busy(self.scanning)
                .on_click(|_, _, cx| scan(cx))
        });
        let folders = (!self.asks_for_a_folder(cx))
            .then(|| made("folders", "folder", "Folders").on_click(|_, window, cx| open_folders(window, cx)));
        let note = (!words.is_empty()).then(|| views::note(words, cx));
        let (beside, under) = if narrow { (None, note) } else { (note, None) };
        div()
            .flex_none()
            .pb(u(8.))
            .flex()
            .flex_wrap()
            .items_center()
            .gap(u(12.))
            .child(div().flex_1().min_w(u(if narrow { 160. } else { 260. })).child(kinds))
            .child(
                div()
                    .ml_auto()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(u(8.))
                    .children(beside.map(|note| note.mr(u(4.))))
                    .children(forget)
                    .children(again)
                    .children(folders),
            )
            .children(under.map(|note| note.w_full()))
    }

    fn header(&self, cx: &App) -> Option<AnyElement> {
        if !self.shows_apart() || self.files.is_empty() {
            return None;
        }
        let all = self.all_apart();
        let look = look::of(cx);
        let cell =
            |words: &'static str| div().id(words).role(Role::ColumnHeader).aria_label(words).truncate().child(words);
        let fixed = |words: &'static str, width: f32| cell(words).flex_none().w(u(width));
        Some(
            div()
                .flex_none()
                .h(u(HEADER))
                .px(u(12.))
                .flex()
                .items_center()
                .gap(u(GAP))
                .label_words()
                .text_color(look.muted)
                .when(self.picked.on, |line| line.child(div().flex_none().w(u(TICK))))
                .child(cell("File").flex_1().min_w_0())
                .child(fixed("Show and episode", show_width(self.width())))
                .when(all, |line| line.child(fixed("Size", SIZE)).child(fixed("Quality", QUALITY)))
                .child(div().flex_none().w(u(ACT + MORE + GAP)))
                .into_any_element(),
        )
    }

    fn free_under(&self, at: usize) -> Option<f32> {
        let far = |at: usize| self.roll.lines.get(at).map(|line| self.moves.at(&self.key_of(line)).0);
        let more = far(at + 1)? - far(at)?;
        let row = self.row_tall();
        let (opens, closes) = (more < 0. && self.roll.tall(at) > row, more > 0. && self.left_at(at).is_some());
        (opens || closes).then(|| (self.roll.tall(at) + more).max(row) - 4.)
    }

    fn left_at(&self, at: usize) -> Option<&Entity<Assign>> {
        let Some(Line::File(file)) = self.roll.lines.get(at) else { return None };
        let id = self.files.get(*file)?.id;
        self.left.as_ref().filter(|left| left.file == id).map(|left| &left.view)
    }

    fn draw(&mut self, range: Range<usize>, _: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let look = look::of(cx).clone();
        if !self.moves.running() {
            self.left = None;
        }
        let keys: Vec<String> = range
            .clone()
            .map(|at| self.roll.lines.get(at).map_or_else(String::new, |line| self.key_of(line)))
            .collect();
        range
            .map(|at| match self.roll.lines.get(at) {
                Some(Line::File(file)) => match self.files.get(*file) {
                    Some(file) => {
                        let row = self.row(file, &look, cx);
                        match self.free_under(at) {
                            Some(free) => div().w_full().h(u(free)).overflow_hidden().child(row).into_any_element(),
                            None => row,
                        }
                    }
                    None => div().into_any_element(),
                },
                Some(Line::More) => {
                    div().w(u(self.width())).child(skeleton("more-files").rows(56., (0., 0.), 1)).into_any_element()
                }
                Some(Line::End) | None => div().into_any_element(),
            })
            .zip(keys)
            .map(|(row, key)| self.moves.put(&key, row))
            .collect()
    }

    fn play_button(&self, file: &LocalFile, words: String, note: &'static str) -> Option<AnyElement> {
        let watch = plays(file)?;
        let missing = file.missing;
        let name = if missing {
            format!("Find online: {} episode {}", file.show_title, file.episode)
        } else {
            format!("{words} of {}", file.show_title)
        };
        let sign = if missing { "globe" } else { "play" };
        let made = if self.width() < NARROW {
            icon_button("play", sign, name)
        } else {
            button("play", words).icon(sign).name(name).wide()
        };
        let why = if missing { "The file is gone, so this plays a release found online" } else { note };
        let made = if why.is_empty() { made } else { made.tip(why) };
        Some(
            made.on_click(move |_, window, cx| {
                cx.stop_propagation();
                nav::play(watch.clone(), window, cx);
            })
            .into_any_element(),
        )
    }

    fn show_cell(&self, file: &LocalFile, look: &Colours) -> AnyElement {
        if file.anime_id == 0 {
            let guess = &file.parsed_title;
            let words = if guess.is_empty() { "No show yet".into() } else { format!("Looks like {guess}") };
            return div().small_words().text_color(look.muted).truncate().child(words).into_any_element();
        }
        let id = file.anime_id;
        let name = if file.show_title.is_empty() { format!("Anime {id}") } else { file.show_title.clone() };
        let name = SharedString::from(name);
        let episode = Some(episode_words(file)).filter(|words| !words.is_empty());
        div()
            .child(
                div().flex().child(
                    div()
                        .id("show")
                        .role(Role::Link)
                        .aria_label(name.clone())
                        .min_w_0()
                        .label_words()
                        .text_color(look.text)
                        .truncate()
                        .cursor_pointer()
                        .hover(|name| name.underline())
                        .on_click(move |event: &ClickEvent, window, cx| {
                            cx.stop_propagation();
                            nav::open_as(Place::Show(id), nav::how(event, cx), window, cx);
                        })
                        .child(name)
                        .test_support(),
                ),
            )
            .children(episode.map(|words| div().small_words().text_color(look.muted).truncate().child(words)))
            .into_any_element()
    }

    fn row(&self, file: &LocalFile, look: &Colours, cx: &mut Context<Self>) -> AnyElement {
        let id = file.id;
        let told = file_row(file);
        let (apart, all) = (self.shows_apart(), self.all_apart());
        let local = self.folders.data(cx);
        let state = State::of(file, local.as_deref().is_some_and(|local| local.titles_pending));
        let open = self.open_for(id).cloned();
        let left = self.left.as_ref().filter(|left| left.file == id).map(|left| left.view.clone());
        let here = self.by_keys && self.at == Some(id);
        let name = SharedString::from(told.name.clone());
        let small = self.width() < NARROW;
        let under = match (apart, all) {
            (_, true) => Under::Folder(local.as_deref().map_or(&[][..], |local| &local.roots[..])),
            (true, _) => Under::Quality,
            _ => Under::Everything,
        };
        let under = under_name(file, under);
        let mut spoken = vec![told.name.clone(), told.line.clone(), state.words().to_string(), told.note.to_string()];
        spoken.retain(|words| !words.is_empty());
        let shown = if open.is_some() { "Cancel" } else { told.change };
        let change = button("change", shown).wide().name(format!("{shown}: {}", told.name)).opens(open.is_some());
        let change = change.on_click(cx.listener(move |page, _, window, cx| {
            cx.stop_propagation();
            page.assign(id, window, cx);
        }));
        let seat: Seat = Rc::default();
        let place = seat.clone();
        let more = div().relative().flex_none().child(measured(&seat)).child(
            icon_button("more", "ellipsis", format!("More for {}", told.name)).on_click(cx.listener(
                move |page, _, window, cx| {
                    cx.stop_propagation();
                    page.row_menu(id, At::UnderRight(place.get()), window, cx);
                },
            )),
        );
        let play = if open.is_some() { None } else { self.play_button(file, told.play, told.note) };
        let act = play.unwrap_or_else(|| match state {
            State::Waiting if open.is_none() => div().into_any_element(),
            _ => change.into_any_element(),
        });
        let fixed = |width: f32| div().flex_none().w(u(width)).min_w_0().small_words().text_color(look.muted);
        let picked = self.picked.on.then(|| self.picked.has(&id));
        let over = look.hover_row;
        let tip_words = if file.path.is_empty() { told.name.clone() } else { file.path.clone() };
        let row = div()
            .id("line")
            .role(Role::Row)
            .aria_label(SharedString::from(spoken.join(", ")))
            .when_some(picked, |row, on| row.aria_selected(on))
            .when(here, |row| row.aria_active_descendant().shadow(ring_inside(look)))
            .w_full()
            .h(u(self.row_tall() - 4.))
            .px(u(12.))
            .flex()
            .items_center()
            .gap(u(GAP))
            .rounded(u(10.))
            .when(open.is_none(), |row| row.hover(move |row| row.bg(over)))
            .on_click(cx.listener(move |page, event: &ClickEvent, window, cx| {
                page.pressed(id, event.modifiers(), window, cx);
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |page, event: &gpui::MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    page.row_menu(id, At::Point(event.position), window, cx);
                }),
            )
            .children(picked.map(|on| tick_box(on, look)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .id("name")
                            .label_words()
                            .text_color(look.text)
                            .map(|name| if small { name.line_clamp(2).text_ellipsis() } else { name.truncate() })
                            .tooltip(tip(tip_words))
                            .child(name),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(u(8.))
                            .small_words()
                            .text_color(look.muted)
                            .when(state != State::Matched, |line| {
                                line.child(div().flex_none().child(mark(state, look, !small || under.is_empty())))
                            })
                            .when(!under.is_empty() && state != State::Matched && !small, |line| {
                                line.child(div().flex_none().child("·"))
                            })
                            .when(!under.is_empty(), |line| {
                                line.child(div().flex_1().min_w_0().truncate().child(under))
                            }),
                    ),
            )
            .when(apart, |row| row.child(fixed(show_width(self.width())).child(self.show_cell(file, look))))
            .when(all, |row| {
                row.child(fixed(SIZE).child(size(file.size)))
                    .child(fixed(QUALITY).child(div().truncate().child(quality(file))))
            })
            .child(div().flex_none().when(self.width() >= NARROW, |place| place.w(u(ACT))).child(act))
            .child(more)
            .test_support();
        div()
            .id(("file", id as u64))
            .w(u(self.width()))
            .rounded(u(10.))
            .bg(if picked == Some(true) { look.tint } else { look.float })
            .when(look.outline > 0., |all| all.border_1().border_color(look.line))
            .child(row)
            .children(open.or(left).map(|open| div().border_t_1().border_color(look.line).child(open)))
            .into_any_element()
    }

    fn others_there(&self, cx: &App) -> bool {
        let some = self.folders.data(cx).is_some_and(|local| local.stats.files + local.stats.missing > 0);
        self.kind != LocalKind::All && some
    }

    fn asks_for_a_folder(&self, cx: &App) -> bool {
        let none = self.loaded() && self.files.is_empty() && !self.more_there();
        none && !on_phone() && !self.others_there(cx) && !self.scanning && self.host(cx)
    }

    fn nothing(&self, cx: &mut Context<Self>) -> AnyElement {
        let (title, line) = no_files_words(self.kind, self.folders.data(cx).as_deref(), self.host(cx));
        let made = empty("folder", title).line(line);
        if self.others_there(cx) {
            let all = cx.listener(|page, _: &ClickEvent, window, cx| page.show_kind(LocalKind::All, window, cx));
            return made.button(button("show-all", "Show all files").main().on_click(all)).into_any_element();
        }
        if !self.asks_for_a_folder(cx) {
            return made.into_any_element();
        }
        let add = button("add-folder", "Add a folder").main().on_click(|_, window, cx| open_folders(window, cx));
        made.button(add).into_any_element()
    }

    fn body(&self, cx: &mut Context<Self>) -> AnyElement {
        if !self.loaded() {
            let seen = self.pages.first().map(|page| page.look(cx));
            let away = self.failed || matches!(seen, Some(Look::Away));
            if !away && !matches!(seen, Some(Look::Failed(_))) {
                let above = if self.shows_apart() { HEADER } else { 0. };
                let rows = skeleton("loading").rows(self.row_tall(), (0., 0.), 10);
                return div().pt(u(above)).child(rows).into_any_element();
            }
            let line = if away { "Yoru isn't answering." } else { "Something went wrong while loading." };
            return empty(BROKEN, "Couldn't load your files")
                .line(line)
                .button(
                    button("try-again", "Try again").main().on_click(cx.listener(|page, _, _, cx| page.try_again(cx))),
                )
                .into_any_element();
        }
        if self.files.is_empty() && !self.more_there() {
            return self.nothing(cx);
        }
        let list = v_virtual_list(cx.entity(), "files", self.roll.sizes.clone(), |page, range, window, cx| {
            page.draw(range, window, cx)
        })
        .track_scroll(&self.roll.scroll)
        .size_full();
        div()
            .id("file-list")
            .role(Role::Table)
            .aria_label("Local files")
            .relative()
            .size_full()
            .child(list)
            .child(self.roll.glide.wheel())
            .child(Scrollbar::vertical(&self.roll.scroll))
            .test_support()
            .into_any_element()
    }

    fn bar(&mut self, space: Space, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let on = self.picked.on;
        let part = arrives("picking", on, window, cx);
        if on {
            self.bar = Some((self.picked.keys.len(), self.picked.hidden(&self.ids())));
        } else if part == 0. {
            self.bar = None;
        }
        let (count, hidden) = self.bar?;
        toast::raise(PICKING + 8., cx);
        let look = look::of(cx).clone();
        let words = SharedString::from(picked_words(count, hidden));
        let none = (count == 0).then(|| SharedString::from("Select something first"));
        let line = || div().flex_none().w(px(1.)).h(u(28.)).mx(u(6.)).bg(look.line);
        let bar = div()
            .id("selection")
            .role(Role::Toolbar)
            .aria_label(words.clone())
            .occlude()
            .min_h(u(PICKING - 24.))
            .max_w_full()
            .pl(u(20.))
            .pr(u(10.))
            .py(u(8.))
            .flex()
            .flex_wrap()
            .items_center()
            .gap_x(u(4.))
            .rounded(u(16.))
            .bg(look.float)
            .border_1()
            .border_color(look.line)
            .shadow(look.lifted())
            .child(
                div()
                    .id("selected")
                    .role(Role::Status)
                    .aria_label(words.clone())
                    .pr(u(8.))
                    .label_words()
                    .whitespace_nowrap()
                    .child(words),
            )
            .child(button("select-all", "Select all").plain().busy(self.taking_all).on_click(cx.listener(
                |page, _, _, cx| {
                    page.take_all(cx);
                },
            )))
            .when(count > 0, |bar| {
                bar.child(button("clear-selection", "Clear").plain().on_click(cx.listener(|page, _, _, cx| {
                    page.taking_all = false;
                    page.picked.clear();
                    page.rebuild(cx);
                })))
            })
            .child(line())
            .child(
                button("match-many", "Match to a show")
                    .icon("pencil")
                    .off(none)
                    .on_click(cx.listener(|page, _, window, cx| page.assign_picked(window, cx))),
            )
            .child(div().pl(u(6.)).child(button("done-selecting", "Done").on_click(cx.listener(|page, _, _, cx| {
                page.picked.stop();
                page.rebuild(cx);
            }))))
            .test_support();
        let made = div()
            .absolute()
            .left(u(space.left()))
            .right(u(space.class.side()))
            .bottom(u(20. - RISES * (1. - part)))
            .opacity(part)
            .flex()
            .justify_center()
            .text_color(look.text)
            .child(bar)
            .when(!on, |all| all.child(div().absolute().inset_0().occlude()));
        Some(made.into_any_element())
    }
}

impl Render for LocalFiles {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.settle(window, cx);
        self.tell_scroll(cx);
        if self.moves.running() {
            window.request_animation_frame();
        }
        views::land(&self.focus, window, cx);
        self.by_keys = self.focus.is_focused(window) && window.last_input_was_keyboard();
        if self.at.is_none() && self.by_keys {
            self.at = self.first_file();
        }
        let space = Space::of(window);
        let stale = self.not_refreshed(cx).map(|away| {
            let words = if away {
                "Yoru can't be reached. This is how your files were the last time."
            } else {
                "Couldn't refresh your files. This is how they were the last time."
            };
            notice("not-refreshed", Tone::Wait, words)
                .button(button("refresh", "Try again").on_click(cx.listener(|page, _, _, cx| page.try_again(cx))))
        });
        let first = self.pages.first().map(|page| page.look(cx));
        let waits = !self.failed && !matches!(first, Some(Look::Away | Look::Failed(_)));
        let spoken = if self.scanning { "Scanning your folders" } else { "" };
        let body = self.body(cx);
        let listed = self.loaded() && (!self.files.is_empty() || self.more_there());
        let edge = if listed { space.class.side() } else { 0. };
        let folded = self.tuck.on;
        let top = div().when(!folded, |top| {
            top.child(self.head(window, cx)).when(self.loaded() || waits, |all| all.child(self.tools(cx)))
        });
        div()
            .id("local-page")
            .absolute()
            .inset_0()
            .track_focus(&self.focus)
            .on_action(cx.listener(|page, _: &CloseTop, window, cx| page.escape(window, cx)))
            .on_key_down(cx.listener(Self::key))
            .child(
                div()
                    .size_full()
                    .pt(u(BAR + 8.))
                    .pl(u(space.left()))
                    .pr(u(space.class.side()))
                    .flex()
                    .flex_col()
                    .child(
                        div().relative().flex_none().child(self.roll.glide.wheel()).child(settle("top", folded, top)),
                    )
                    .child(div().flex_none().child(slot("stale", stale.map(|stale| div().pb(u(8.)).child(stale)))))
                    .children(self.header(cx))
                    .child(div().flex_1().min_h_0().mr(u(-edge)).child(body)),
            )
            .children(self.bar(space, window, cx))
            .child(LiveRegion::new("local-spoken", spoken))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_file_and_its_show_share_a_very_wide_row() {
        assert_eq!((show_width(1200.), show_width(1627.)), (SHOW, SHOW));
        for width in [1700., 1772., 2432.] {
            let show = show_width(width);
            assert!(show > SHOW && (width - BESIDE_NAMES - 2. * show).abs() < 0.1, "{width}");
        }
    }
}
