mod assign;
mod draw;
mod keys;
mod list;

use std::sync::Arc;
use std::time::Duration;

use gpui::prelude::*;
use gpui::{App, Context, Entity, FocusHandle, Focusable, Modifiers, Subscription, Task, Window};

use self::assign::{Assign, Over};
use self::list::{LAST, Line, MORE, ROW, TWO_LINES};
use super::Page;
use super::library::roll::{self, Roll, Tuck};
use super::library::views::{self, View};
use crate::actions::Picked;
use crate::nav::Spot;
use crate::parts::glide::Glide;
use crate::parts::moves::{Moves, Places};
use crate::parts::{NARROW, Space, below, layers, on_phone};
use crate::server::library::{LocalFile, LocalKind, Page as Paged};
use crate::server::live::Stale;
use crate::state::fetching::{AccessNow, LocalFiles as Files, LocalFolders};
use crate::state::places::Place;
use crate::state::store::{self, Change, Look, Watch, Why, watch};
use crate::state::tabs::Scroll;

const PER_PAGE: i64 = 100;
const MOST_PAGES: usize = 200;
const PICKING: f32 = 84.;
const DOUBT: Duration = Duration::from_secs(3);
const ASK_AGAIN: Duration = Duration::from_secs(10);
const LOOK_AGAIN: Duration = Duration::from_millis(400);

type Told = Vec<Option<Arc<Paged<LocalFile>>>>;

struct Open {
    file: i64,
    view: Entity<Assign>,
    _ear: Subscription,
}

pub struct LocalFiles {
    spot: Spot,
    focus: FocusHandle,
    kind: LocalKind,
    pages: Vec<Watch<Files>>,
    told: Told,
    folders: Watch<LocalFolders>,
    access: Watch<AccessNow>,
    files: Vec<LocalFile>,
    roll: Roll<Line>,
    lain: Places,
    moves: Moves,
    picked: Picked<i64>,
    bar: Option<(usize, usize)>,
    assign: Option<Open>,
    left: Option<Open>,
    many: Option<(u64, Subscription)>,
    at: Option<i64>,
    by_keys: bool,
    scanning: bool,
    space: Option<(Space, f32)>,
    below: f32,
    stale: bool,
    thaw: bool,
    waiting: Task<()>,
    restore: Option<f32>,
    scrolled: f32,
    tuck: Tuck,
    failed: bool,
    asking: bool,
    taking_all: bool,
    _doubt: Task<()>,
}

fn same(one: &Told, other: &Told) -> bool {
    let equal = |(one, other): (&Option<Arc<Paged<LocalFile>>>, &Option<Arc<Paged<LocalFile>>>)| match (one, other) {
        (Some(one), Some(other)) => Arc::ptr_eq(one, other),
        (None, None) => true,
        _ => false,
    };
    one.len() == other.len() && one.iter().zip(other).all(equal)
}

impl LocalFiles {
    pub fn new(place: &Place, spot: Spot, _: &mut Window, cx: &mut Context<Self>) -> Self {
        let (kind, page) = match place {
            Place::Local(place) => (place.kind, place.page),
            _ => (LocalKind::All, 0),
        };
        let doubt = cx.spawn(async move |page, cx| {
            let mut wait = DOUBT;
            loop {
                cx.background_executor().timer(wait).await;
                if !page.update(cx, |page: &mut Self, cx| page.ask_itself(cx)).unwrap_or(false) {
                    return;
                }
                wait = ASK_AGAIN;
            }
        });
        views::used(View::Local, cx);
        let kept = spot.note("pages", cx).parse::<usize>().unwrap_or(1);
        let pages = kept.max(usize::try_from(page).unwrap_or(1)).clamp(1, MOST_PAGES);
        Self {
            spot,
            focus: cx.focus_handle().tab_stop(true),
            kind,
            pages: (1..=pages as i64).map(|page| watch(Files(0, kind, page, PER_PAGE), cx)).collect(),
            told: Vec::new(),
            folders: watch(LocalFolders, cx),
            access: watch(AccessNow, cx),
            files: Vec::new(),
            roll: Roll::default(),
            lain: Places::new(),
            moves: Moves::default(),
            picked: Picked::default(),
            bar: None,
            assign: None,
            left: None,
            many: None,
            at: None,
            by_keys: false,
            scanning: false,
            space: None,
            below: 0.,
            stale: true,
            thaw: true,
            waiting: Task::ready(()),
            restore: Some(spot.scroll(cx).offset).filter(|offset| *offset > 0.),
            scrolled: 0.,
            tuck: Tuck::default(),
            failed: false,
            asking: false,
            taking_all: false,
            _doubt: doubt,
        }
    }

    fn rebuild(&mut self, cx: &mut Context<Self>) {
        (self.stale, self.thaw) = (true, true);
        cx.notify();
    }

    fn loaded(&self) -> bool {
        self.told.first().is_some_and(Option::is_some)
    }

    fn more_there(&self) -> bool {
        self.told.last().is_some_and(|page| match page {
            Some(page) => page.has_more && self.pages.len() < MOST_PAGES,
            None => true,
        })
    }

    fn host(&self, cx: &App) -> bool {
        self.access.data(cx).is_none_or(|access| access.host)
    }

    fn missing(&self, cx: &App) -> i64 {
        self.folders.data(cx).map_or(0, |local| local.stats.missing)
    }

    fn may_scan(&self, cx: &App) -> bool {
        self.host(cx) && self.folders.data(cx).is_some_and(|local| !local.roots.is_empty())
    }

    fn width(&self) -> f32 {
        self.space.map_or(800., |(space, _)| space.content)
    }

    fn open_for(&self, file: i64) -> Option<&Entity<Assign>> {
        self.assign.as_ref().filter(|open| open.file == file).map(|open| &open.view)
    }

    fn row_tall(&self) -> f32 {
        if self.width() < NARROW { TWO_LINES } else { ROW }
    }

    fn take_all(&mut self, cx: &mut Context<Self>) {
        let ids = self.ids();
        self.picked.all(&ids);
        self.taking_all = self.more_there();
        self.want_more(cx);
        self.rebuild(cx);
    }

    fn take_more(&mut self, cx: &mut Context<Self>) {
        if !self.picked.on {
            self.taking_all = false;
            return;
        }
        let ids = self.ids();
        self.picked.all(&ids);
        self.taking_all = self.more_there();
        self.want_more(cx);
    }

    fn want_more(&mut self, cx: &mut Context<Self>) {
        let whole = self.told.last().and_then(|page| page.as_ref()).is_some_and(|page| page.has_more);
        if !whole || self.told.len() != self.pages.len() || self.pages.len() >= MOST_PAGES {
            return;
        }
        if self.taking_all || self.roll.scrolled() + self.roll.room() * 3. > self.roll.end() {
            self.pages.push(watch(self.ask_of(self.pages.len() + 1), cx));
            let (spot, pages) = (self.spot, self.pages.len().to_string());
            cx.defer(move |cx| spot.keep("pages", &pages, cx));
        }
    }

    fn see_scan(&mut self, cx: &mut Context<Self>) {
        let scanning = self.folders.data(cx).is_some_and(|local| local.scanning);
        if std::mem::replace(&mut self.scanning, scanning) && !scanning {
            cx.defer(|cx| store::make_old(Stale::after_local_change(), cx));
        }
    }

    fn settle(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.see_scan(cx);
        let stuck = self.pages.last().is_some_and(|page| matches!(page.look(cx), Look::Failed(_) | Look::Away));
        self.taking_all &= !stuck;
        self.want_more(cx);
        let told: Told = self.pages.iter().map(|page| page.data(cx)).collect();
        let space = (Space::of(window), f32::from(window.rem_size()));
        let resized = self.space != Some(space);
        let moved = std::mem::replace(&mut self.below, below(cx)) != below(cx);
        if !self.stale && !resized && !moved && same(&self.told, &told) {
            return;
        }
        let first = !self.loaded();
        if !std::mem::take(&mut self.thaw) && !resized && !moved && !first && layers::any(window, cx) {
            self.look_again(window, cx);
            return;
        }
        if !same(&self.told, &told) {
            self.told = told;
            self.learn();
            if self.taking_all {
                self.take_more(cx);
            }
        }
        self.space = Some(space);
        self.stale = false;
        self.lay_out(resized, window, cx);
        if self.loaded()
            && let Some(offset) = self.restore.take()
        {
            self.roll.see(offset);
        }
    }

    fn learn(&mut self) {
        let before = self.at.and_then(|id| self.files.iter().position(|file| file.id == id));
        let pages: Vec<&[LocalFile]> = self.told.iter().flatten().map(|page| page.items.as_slice()).collect();
        self.files = list::without_doubles(&pages);
        let files = &self.files;
        let there = |id: i64| files.iter().any(|file| file.id == id);
        if self.at.is_some_and(|id| !there(id)) {
            let next = before.unwrap_or(0).min(files.len().saturating_sub(1));
            self.at = files.get(next).map(|file| file.id);
        }
        if self.assign.as_ref().is_some_and(|open| !there(open.file)) {
            self.assign = None;
        }
        let ids: std::collections::HashSet<i64> = files.iter().map(|file| file.id).collect();
        if !self.told.iter().any(Option::is_none) {
            self.picked.keep_only(|id| ids.contains(id));
        }
    }

    fn key_of(&self, line: &Line) -> String {
        match line {
            Line::File(at) => self.files.get(*at).map_or_else(String::new, |file| file.id.to_string()),
            Line::More => "more".into(),
            Line::End => "end".into(),
        }
    }

    fn lay_out(&mut self, resized: bool, window: &Window, cx: &App) {
        let mut lines: Vec<Line> = (0..self.files.len()).map(Line::File).collect();
        if self.loaded() && self.more_there() {
            lines.push(Line::More);
        } else if !lines.is_empty() {
            lines.push(Line::End);
        }
        let open = self.assign.as_ref().map(|open| (open.file, open.view.read(cx).tall() + 1.));
        let row = self.row_tall();
        let tall = |line: &Line| match line {
            Line::File(at) => {
                let id = self.files.get(*at).map(|file| file.id);
                row + open.filter(|(file, _)| Some(*file) == id).map_or(0., |(_, tall)| tall)
            }
            Line::More => MORE,
            Line::End => LAST + self.below + if self.picked.on { PICKING } else { 0. },
        };
        let heights: Vec<f32> = lines.iter().map(tall).collect();
        let seen = self.roll.scrolled();
        self.roll.fill(lines, &heights, roll::unit(window));
        let placed = |(at, line): (usize, &Line)| (self.key_of(line), self.roll.top(at));
        let lain: Places = self.roll.lines.iter().enumerate().map(placed).collect();
        if resized || cx.reduce_motion() || window.last_input_was_keyboard() {
            self.moves.stop();
        } else {
            self.moves.start(&self.lain, &lain, self.roll.scrolled() - seen);
        }
        self.lain = lain;
    }

    fn look_again(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.waiting = cx.spawn_in(window, async move |page, cx| {
            loop {
                cx.background_executor().timer(LOOK_AGAIN).await;
                let done = page.update_in(cx, |page, window, cx| {
                    let free = !layers::any(window, cx);
                    if free {
                        page.stale = true;
                        cx.notify();
                    }
                    free
                });
                if done.unwrap_or(true) {
                    return;
                }
            }
        });
    }

    fn pressed(&mut self, id: i64, held: Modifiers, _: &mut Window, cx: &mut Context<Self>) {
        self.at = Some(id);
        let ids = self.ids();
        if self.picked.click(&id, held.control || held.platform, held.shift, &ids) {
            self.taking_all = false;
            self.rebuild(cx);
        }
        cx.notify();
    }

    fn assign(&mut self, id: i64, window: &mut Window, cx: &mut Context<Self>) {
        if self.open_for(id).is_some() {
            return self.stop_assigning(window, cx);
        }
        let Some(file) = self.file(id).cloned() else { return };
        let view = cx.new(|cx| Assign::new(vec![file], window, cx));
        let ear = cx.subscribe_in(&view, window, |page, _, over: &Over, window, cx| match over {
            Over::Done | Over::Left => page.stop_assigning(window, cx),
            Over::Taller => page.rebuild(cx),
        });
        view.read(cx).focus_handle(cx).focus(window, cx);
        self.at = Some(id);
        self.assign = Some(Open { file: id, view, _ear: ear });
        self.stale = true;
        self.lay_out(false, window, cx);
        if let Some(at) = self.files.iter().position(|file| file.id == id) {
            self.bring(at, window, cx);
        }
        self.rebuild(cx);
    }

    fn stop_assigning(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(open) = self.assign.take() {
            self.left = Some(open);
            self.focus.focus(window, cx);
            self.rebuild(cx);
        }
    }

    fn assign_picked(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let files: Vec<LocalFile> = self.files.iter().filter(|file| self.picked.has(&file.id)).cloned().collect();
        if files.is_empty() {
            return;
        }
        let title = format!("Match {}", crate::rules::library::count_of(files.len() as i64, "file"));
        let view = cx.new(|cx| Assign::new(files, window, cx));
        let ear = cx.subscribe_in(&view, window, |page, _, over: &Over, window, cx| match over {
            Over::Taller => {}
            Over::Left => page.close_many(window, cx),
            Over::Done => {
                page.close_many(window, cx);
                page.picked.stop();
                page.rebuild(cx);
            }
        });
        let id = layers::dialog(title, view, 520., window, cx);
        self.many = Some((id, ear));
    }

    fn close_many(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((id, _ear)) = self.many.take() {
            layers::close_one(id, window, cx);
        }
    }

    fn ask_itself(&mut self, cx: &mut Context<Self>) -> bool {
        if self.loaded() {
            return false;
        }
        if std::mem::replace(&mut self.asking, true) {
            return true;
        }
        let page = cx.weak_entity();
        let tell = move |failed: bool, cx: &mut App| {
            let _ = page.update(cx, |page, cx| {
                (page.failed, page.asking) = (failed, false);
                cx.notify();
            });
        };
        let fine = tell.clone();
        Change::new(|yoru| yoru.local())
            .then(move |_, cx| {
                fine(false, cx);
                store::try_again(cx);
            })
            .otherwise(move |_, cx| tell(true, cx))
            .send(cx);
        true
    }

    fn try_again(&mut self, cx: &mut Context<Self>) {
        self.failed = false;
        self.ask_itself(cx);
        self.pages.iter().for_each(|page| page.again(cx));
        self.folders.again(cx);
        cx.notify();
    }

    fn not_refreshed(&self, cx: &App) -> Option<bool> {
        self.pages.iter().find_map(|page| match page.look(cx) {
            Look::Old(_, Why::Away) => Some(true),
            Look::Old(_, Why::Failed(_)) => Some(false),
            _ => None,
        })
    }

    fn tell_scroll(&mut self, cx: &mut Context<Self>) {
        let seen = self.roll.scrolled().max(0.);
        let last = (self.roll.end() - self.roll.room()).max(0.);
        let folds = on_phone() && self.loaded() && !self.picked.on;
        self.tuck = if folds { self.tuck.follow(seen, last) } else { Tuck::open(seen) };
        if self.restore.is_none() && self.loaded() && (self.scrolled - seen).abs() > 0.5 {
            self.scrolled = seen;
            let spot = self.spot;
            cx.defer(move |cx| spot.scrolled_to(Scroll { row: 0, offset: seen }, cx));
        }
    }
}

impl Focusable for LocalFiles {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Page for LocalFiles {
    fn rolls(&self) -> Vec<Glide> {
        vec![self.roll.glide.clone()]
    }

    fn changed(&mut self, place: &Place, _: &mut Window, cx: &mut Context<Self>) {
        let Place::Local(place) = place else { return };
        if place.kind == self.kind {
            return;
        }
        self.kind = place.kind;
        self.pages = vec![watch(self.ask_of(1), cx)];
        self.told.clear();
        self.files.clear();
        (self.assign, self.at, self.restore) = (None, None, None);
        self.picked.stop();
        self.roll.see(0.);
        let spot = self.spot;
        cx.defer(move |cx| spot.keep("pages", "1", cx));
        self.rebuild(cx);
    }

    fn shown_again(&mut self, place: &Place, window: &mut Window, cx: &mut Context<Self>) {
        views::used(View::Local, cx);
        self.changed(place, window, cx);
        self.rebuild(cx);
    }

    fn refresh(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.try_again(cx);
    }

    fn to_top(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.roll.to_top(cx.entity_id(), window, cx)
    }
}
