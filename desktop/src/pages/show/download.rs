use std::collections::BTreeSet;
use std::rc::Rc;

use gpui::prelude::*;
use gpui::{
    App, Bounds, ClickEvent, Context, Entity, FocusHandle, Focusable, KeyDownEvent, Pixels, Role, SharedString, Window,
    div,
};
use gpui_kit::TestSupportExt as _;

use super::bits::{Where, held};
use super::filler;
use super::offers::{Offer, Supplied};
use super::whole::{Whole, clock};
use crate::actions::{Plan, Set, Show, open_device_list, plan_panel, switch_downloads};
use crate::look::{self, Words, u};
use crate::nav;
use crate::parts::button::{button, icon_button};
use crate::parts::controls::switch;
use crate::parts::layers::{self, At};
use crate::parts::settle::widens;
use crate::parts::{icon, ring_inside};
use crate::rules::choosing::{Get, Left, Press, episode_bytes, queued_words};
use crate::rules::downloads::{Growth, Sections, Tidy, episode_rows};
use crate::rules::episodes::{Listed, Mark, Scene, Stock, passed_over};
use crate::rules::show::ThisShow;
use crate::server::downloads::Remove;
use crate::server::live::Stale;
use crate::state::fetching::{AccessNow, DownloadsNow, DriveSpace};
use crate::state::places::Place;
use crate::state::saved;
use crate::state::store::{Change, Look, Watch, watch};
use crate::state::undo;

const MANY_TO_SAVE: usize = 24;

pub type Choose = Rc<dyn Fn(&mut Window, &mut App)>;

pub struct Download {
    whole: Entity<Whole>,
    traffic: Watch<DownloadsNow>,
    drive: Watch<DriveSpace>,
    access: Watch<AccessNow>,
    choose: Choose,
    sending: bool,
    small: bool,
    at: Where,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shape {
    Words,
    Icon,
}

impl Download {
    pub fn new(whole: Entity<Whole>, choose: Choose, cx: &mut Context<Self>) -> Self {
        cx.observe(&whole, |_, _, cx| cx.notify()).detach();
        Self {
            whole,
            traffic: watch(DownloadsNow, cx),
            drive: watch(DriveSpace, cx),
            access: watch(AccessNow, cx),
            choose,
            sending: false,
            small: false,
            at: Where::default(),
        }
    }

    pub fn shape(&mut self, shape: Shape, cx: &mut Context<Self>) {
        let small = shape == Shape::Icon;
        if self.small != small {
            self.small = small;
            cx.notify();
        }
    }

    pub fn stand_at(&self, place: Bounds<Pixels>) {
        self.at.set(place);
    }

    fn id(&self, cx: &App) -> i64 {
        self.whole.read(cx).id
    }

    fn guest(&self, cx: &App) -> bool {
        self.access.data(cx).is_some_and(|access| !access.host)
    }

    fn supplied(&self, cx: &App) -> Supplied {
        let whole = self.whole.read(cx);
        let page = whole.page(cx);
        let list = whole.episodes(cx);
        let failed = matches!(whole.episodes_look(cx), Look::Failed(_) | Look::Away);
        let traffic = self.traffic.data(cx).unwrap_or_default();
        let now = clock().now_millis;
        let rows = episode_rows(&traffic.downloads.items, &mut Growth::default(), now);
        let sections = Sections::sort(rows, &traffic.queue.items, &BTreeSet::new());
        Supplied {
            failed,
            list,
            unreleased: page.as_ref().is_some_and(|page| page.facts.status == "NOT_YET_RELEASED"),
            stock: Stock::of(whole.id, &sections, &traffic.queue, self.tidy(cx).kept_too),
            episode_bytes: episode_bytes(&traffic.downloads.items, whole.id),
            drive: self.drive.data(cx),
            progress: page.map_or(0, |page| page.progress),
            now,
        }
    }

    fn get(&self, cx: &App) -> Get {
        self.supplied(cx).get(filler::skips(self.id(cx), cx))
    }

    fn is_film(&self, cx: &App) -> bool {
        self.whole.read(cx).film(cx)
    }

    pub fn nothing_out(&self, cx: &App) -> bool {
        self.whole.read(cx).page(cx).is_some_and(|page| page.facts.status == "NOT_YET_RELEASED")
            && self.get(cx).nothing_out()
    }

    pub fn summary(&self, cx: &App) -> String {
        let get = self.get(cx);
        if self.is_film(cx) { get.film_label().into() } else { get.label() }
    }

    fn tidy(&self, cx: &App) -> Tidy {
        let Some(prefs) = self.whole.read(cx).prefs(cx) else {
            return Tidy { mode: Remove::Never, kept_too: false };
        };
        Tidy::new(prefs.word("cache.autodelete"), prefs.word("cache.autodelete_downloads"))
    }

    pub fn film(&self, cx: &App) -> Option<(Mark, Option<String>)> {
        self.with_scene(cx, |scene| {
            let only = scene.listed.out().next()?;
            let talk = only.forum_url.clone().filter(|link| link.starts_with("https://"));
            Some((scene.mark(only), talk))
        })
    }

    pub fn film_unfound(&self, cx: &App) -> Option<String> {
        if !self.is_film(cx) {
            return None;
        }
        self.with_scene(cx, |scene| scene.unfound(scene.listed.out().next()?))
    }

    fn with_scene<T>(&self, cx: &App, run: impl FnOnce(&Scene) -> T) -> T {
        let supplied = self.supplied(cx);
        let none = BTreeSet::new();
        let listed = Listed::of(supplied.episodes(), supplied.now, supplied.unreleased);
        let scene = Scene {
            listed: &listed,
            stock: &supplied.stock,
            clock: &clock(),
            playing: None,
            next: None,
            lined_up: &none,
            revealed: &none,
            removal: self.tidy(cx).mode,
            compact: false,
            guest: self.guest(cx),
        };
        run(&scene)
    }

    fn send(&mut self, numbers: Vec<i64>, cx: &mut Context<Self>) {
        if numbers.is_empty() || std::mem::replace(&mut self.sending, true) {
            return;
        }
        let (id, asked) = (self.id(cx), numbers.len());
        let title = self.whole.read(cx).page(cx).map(|page| page.title.clone()).unwrap_or_default();
        let paused = self.traffic.data(cx).is_some_and(|now| now.queue.paused);
        let (done, again) = (cx.weak_entity(), cx.weak_entity());
        let sent = numbers.clone();
        let film = self.is_film(cx).then(|| title.clone());
        let words = format!("Couldn't download {title}");
        let failed = words.clone();
        Change::new(move |yoru| yoru.queue_episodes(id, 0, &sent))
            .in_line("downloads")
            .makes_old(Stale::after_download_change())
            .failing(words)
            .then(move |told, cx| {
                done.update(cx, |download, cx| download.settled(cx)).ok();
                let words = match &film {
                    Some(title) if told.queued > 0 => {
                        format!("Queued {title}{}", if paused { ". Downloads are paused." } else { "" })
                    }
                    _ => queued_words(told.queued, asked, paused),
                };
                said(id, words, told.added.clone(), cx);
            })
            .otherwise(move |fault, cx| {
                again.update(cx, |download, cx| download.settled(cx)).ok();
                undo::warn(format!("{failed}: {}", fault.words), None, cx);
            })
            .send(cx);
        cx.notify();
    }

    fn settled(&mut self, cx: &mut Context<Self>) {
        self.sending = false;
        cx.notify();
    }

    fn stop(&self, cx: &mut Context<Self>) {
        let id = self.id(cx);
        Change::new(move |yoru| yoru.cancel_queued(id, &[]))
            .in_line("downloads")
            .makes_old(Stale::after_download_change())
            .failing("Couldn't stop the downloads")
            .send(cx);
    }

    pub fn open(&mut self, step: Step, window: &mut Window, cx: &mut Context<Self>) {
        let (own, choose, at) = (cx.entity(), self.choose.clone(), self.at.get());
        window.defer(cx, move |window, cx| {
            let panel = cx.new(|cx| Panel::new(own, choose, step, cx));
            let id = layers::panel("Download", panel.clone(), At::Under(at), 340., window, cx);
            panel.update(cx, |panel, _| panel.layer = id);
        });
    }

    pub fn press(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let get = self.get(cx);
        if self.nothing_out(cx) {
            undo::say("Nothing is out yet", cx);
            return;
        }
        match get.press(self.guest(cx)) {
            Press::Send => self.send(get.numbers, cx),
            Press::AskFirst => self.open(Step::Space(None), window, cx),
            Press::Open => self.open(Step::Choose, window, cx),
        }
    }
}

fn said(id: i64, words: String, numbers: Vec<i64>, cx: &mut App) {
    if numbers.is_empty() {
        undo::say(words, cx);
        return;
    }
    let back = move |cx: &mut App| {
        Change::new(move |yoru| yoru.cancel_queued(id, &numbers))
            .in_line("downloads")
            .makes_old(Stale::after_download_change())
            .failing("Couldn't take it out of the queue")
            .send(cx);
    };
    undo::offer(words, &format!("queued:{id}"), back, cx);
}

pub fn spoken(label: &str) -> String {
    if label.starts_with("Download") {
        return label.into();
    }
    let mut letters = label.chars();
    let first = letters.next().map(|letter| letter.to_lowercase().to_string()).unwrap_or_default();
    format!("Download, {first}{}", letters.as_str())
}

impl Render for Download {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = look::of(cx);
        let good = look.good;
        let get = self.get(cx);
        let here = get.left == Left::Nothing;
        let space = crate::parts::Space::of(window);
        let full = space.page >= 1500.;
        let film = self.is_film(cx);
        let coming = get.left == Left::NoList && self.whole.read(cx).episodes(cx).is_none();
        let label = match (self.sending, full) {
            (true, _) => "Queuing…".to_string(),
            _ if coming => "Download".into(),
            _ if film => get.film_label().into(),
            _ if get.left == Left::ToGet => "Download".into(),
            (_, true) => get.label(),
            _ => get.short_label(),
        };
        let name = spoken(&if self.sending || film || coming { label.clone() } else { get.label() });
        let words = label.clone();
        let press =
            cx.listener(
                move |download: &mut Self, _: &ClickEvent, window, cx| {
                    if film { download.press(window, cx) } else { download.open(Step::Choose, window, cx) }
                },
            );
        let sign = if here { "circle-check" } else { "download" };
        let main = if self.small {
            icon_button("download", sign, name).backed().busy(self.sending)
        } else {
            let main = button("download", label).icon(sign).name(name.clone()).tip(name).busy(self.sending);
            if film { main } else { main.after("chevron-down") }
        };
        let ticked = here.then(|| div().absolute().right_0().top_0().size(u(8.)).rounded_full().bg(good));
        let whole = div().relative().child(main.on_click(press)).children(ticked.filter(|_| self.small));
        held(&self.at, widens("download-wide", &words, whole))
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Step {
    Choose,
    Space(Option<Vec<i64>>),
    Stop,
    Save(Vec<i64>),
}

fn left_to_save(out: &[(i64, bool)], has: impl Fn(i64) -> bool) -> Vec<i64> {
    let all_seen = out.iter().all(|(_, watched)| *watched);
    let wanted = out.iter().filter(|(number, watched)| (all_seen || !watched) && !has(*number));
    wanted.map(|(number, _)| *number).collect()
}

fn choice(title: &'static str, line: String, control: impl IntoElement, cx: &App) -> gpui::Div {
    let look = look::of(cx);
    let words = div()
        .flex_1()
        .min_w_0()
        .child(div().label_words().text_color(look.text).child(title))
        .child(div().small_words().text_color(look.muted).child(line));
    div().min_h(u(56.)).px(u(12.)).py(u(6.)).flex().items_center().gap(u(12.)).child(words).child(control)
}

pub struct Panel {
    download: Entity<Download>,
    choose: Choose,
    step: Step,
    layer: u64,
    focus: FocusHandle,
}

impl Focusable for Panel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Panel {
    fn new(download: Entity<Download>, choose: Choose, step: Step, cx: &mut Context<Self>) -> Self {
        cx.observe(&download, |_, _, cx| cx.notify()).detach();
        if let Some(own) = saved::own(cx) {
            cx.observe(&own, |_, _, cx| cx.notify()).detach();
        }
        Self { download, choose, step, layer: 0, focus: cx.focus_handle() }
    }

    fn close(&self, window: &mut Window, cx: &mut Context<Self>) {
        let layer = self.layer;
        window.defer(cx, move |window, cx| {
            layers::close_one(layer, window, cx);
        });
    }

    fn turn(&mut self, step: Step, window: &mut Window, cx: &mut Context<Self>) {
        self.step = step;
        self.focus.focus(window, cx);
        cx.notify();
    }

    fn take(&mut self, numbers: Vec<i64>, window: &mut Window, cx: &mut Context<Self>) {
        if self.download.read(cx).supplied(cx).only(&numbers).asks {
            return self.turn(Step::Space(Some(numbers)), window, cx);
        }
        self.download.update(cx, |download, cx| download.send(numbers, cx));
        self.close(window, cx);
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event.keystroke.key.as_str() {
            "down" => window.focus_next(cx),
            "up" => window.focus_prev(cx),
            _ => return,
        }
        cx.stop_propagation();
    }

    fn to_downloads(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.close(window, cx);
        window.defer(cx, |window, cx| {
            nav::open(Place::Downloads(Default::default()), window, cx);
        });
    }

    fn row(
        &self,
        id: &'static str,
        sign: &'static str,
        words: impl Into<SharedString>,
        note: impl Into<SharedString>,
        click: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let look = look::of(cx);
        let (words, note) = (words.into(), note.into());
        let name = if note.is_empty() { words.clone() } else { SharedString::from(format!("{words}, {note}")) };
        let (over, ring) = (look.hover_row, ring_inside(look));
        let ink = if sign == "circle-check" { look.good } else { look.muted };
        div()
            .id(id)
            .role(Role::Button)
            .aria_label(name)
            .tab_index(0)
            .min_h(u(48.))
            .px(u(12.))
            .py(u(6.))
            .flex()
            .items_center()
            .gap(u(12.))
            .rounded(u(8.))
            .cursor_pointer()
            .hover(move |row| row.bg(over))
            .focus_visible(move |row| row.shadow(ring))
            .on_click(cx.listener(move |panel, _, window, cx| {
                cx.stop_propagation();
                click(panel, window, cx);
            }))
            .child(icon(sign).size(u(18.)).text_color(ink))
            .child(div().flex_1().min_w_0().label_words().text_color(look.text).child(words))
            .when(!note.is_empty(), |row| row.child(div().flex_none().small_words().text_color(look.muted).child(note)))
            .test_support()
            .into_any_element()
    }

    fn offer(&self, offer: Offer, cx: &mut Context<Self>) -> gpui::AnyElement {
        let numbers = offer.numbers;
        self.row(
            offer.id,
            "download",
            offer.words,
            format!("About {}", offer.size),
            move |panel, window, cx| panel.take(numbers.clone(), window, cx),
            cx,
        )
    }

    fn no_filler(&self, get: &Get, cx: &mut Context<Self>) -> Option<gpui::Div> {
        let id = self.download.read(cx).id(cx);
        get.can_skip.then(|| {
            let made =
                switch("no-filler", "No filler", get.no_filler).on_change(move |on, _, cx| filler::choose(id, on, cx));
            choice("No filler", get.filler_line(), made, cx)
        })
    }

    fn new_ones(&self, cx: &mut Context<Self>) -> Option<gpui::Div> {
        let whole = self.download.read(cx).whole.read(cx);
        let (page, prefs, id) = (whole.page(cx)?, whole.prefs(cx)?, whole.id);
        let comes = matches!(page.facts.status.as_str(), "RELEASING" | "HIATUS" | "NOT_YET_RELEASED");
        let own = ThisShow { follow: &page.notify, status: page.list_status, prefs: Some(&prefs), alerts_off: false };
        if !comes || whole.film(cx) || own.never_downloads() {
            return None;
        }
        let made = switch("new-ones", "Auto-download new episodes", own.downloads()).on_change(move |on, _, cx| {
            switch_downloads(id, on, cx);
        });
        Some(choice("Auto-download new episodes", own.download_words(), made, cx))
    }

    fn waiting(&self, get: &Get, cx: &mut Context<Self>) -> Option<gpui::Div> {
        let look = look::of(cx);
        let (text, wait) = (look.text, look.wait);
        let line = get.queued_line()?;
        Some(
            div()
                .px(u(12.))
                .py(u(8.))
                .flex()
                .flex_col()
                .gap(u(8.))
                .child(div().label_words().text_color(text).child(line))
                .when(get.paused, |it| it.child(div().small_words().text_color(wait).child("Downloads are paused")))
                .child(
                    div()
                        .flex()
                        .gap(u(8.))
                        .child(
                            button("open-downloads", "Open Downloads")
                                .on_click(cx.listener(|panel, _, window, cx| panel.to_downloads(window, cx))),
                        )
                        .child(button("stop", "Stop").on_click(cx.listener(|panel, _, window, cx| {
                            panel.turn(Step::Stop, window, cx);
                        }))),
                ),
        )
    }

    fn told(&self, get: &Get, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        let line = match self.download.read(cx).is_film(cx) {
            true => get.film_line()?.to_string(),
            false => get.line()?,
        };
        if matches!(get.left, Left::Unfinished | Left::Nothing) {
            let sign = if get.left == Left::Nothing { "circle-check" } else { "download" };
            let open = |panel: &mut Self, window: &mut Window, cx: &mut Context<Self>| panel.to_downloads(window, cx);
            return Some(self.row("open-downloads", sign, line, "Open Downloads", open, cx));
        }
        let look = look::of(cx);
        let whole = self.download.read(cx).whole.clone();
        let words = div().px(u(12.)).py(u(8.)).body_words().text_color(look.body).child(line);
        Some(if get.left == Left::Failed {
            let again = button("again", "Try again").on_click(move |_, _, cx| {
                whole.update(cx, |whole, cx| whole.episodes_again(cx));
            });
            words.child(div().pt(u(8.)).child(again)).into_any_element()
        } else {
            words.into_any_element()
        })
    }

    fn choices(&self, cx: &mut Context<Self>) -> gpui::Div {
        let download = self.download.read(cx);
        let supplied = download.supplied(cx);
        let skips = filler::skips(download.id(cx), cx);
        let get = supplied.get(skips);
        let film = download.is_film(cx);
        let mut offers = supplied.offers(skips);
        if film {
            offers.truncate(1);
            offers.iter_mut().for_each(|offer| offer.words = "Download the film".into());
        }
        let listed = !film && !supplied.episodes().is_empty();
        let told = if offers.is_empty() || get.numbers.is_empty() { self.told(&get, cx) } else { None };
        let waiting = self.waiting(&get, cx);
        let switch = self.no_filler(&get, cx);
        let set = |offer: &Offer| Set {
            words: offer.words.clone().into(),
            note: format!("About {}", offer.size).into(),
            numbers: offer.numbers.clone(),
        };
        let sets: Vec<Set> = offers.iter().map(set).collect();
        let rows: Vec<_> = offers.into_iter().map(|offer| self.offer(offer, cx)).collect();
        let choose = self.choose.clone();
        let pick = listed.then(|| {
            let run = move |panel: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
                panel.close(window, cx);
                let choose = choose.clone();
                window.defer(cx, move |window, cx| choose(window, cx));
            };
            self.row("choose-episodes", "list", "Choose episodes", "", run, cx)
        });
        let later = self.later_row(sets, cx);
        let save = self.save_row(film, cx);
        let all = div().flex().flex_col().children(waiting).children(told).children(rows);
        all.children(pick).children(later).children(save).children(switch).children(self.new_ones(cx))
    }

    fn later_row(&self, sets: Vec<Set>, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        if sets.is_empty() {
            return None;
        }
        let download = self.download.read(cx);
        let (id, at) = (download.id(cx), download.at.get());
        let show = Show::from(&*download.whole.read(cx).page(cx)?);
        let traffic = download.traffic.data(cx).unwrap_or_default();
        let planned: usize =
            traffic.queue.later.iter().filter(|later| later.anime_id == id).map(|later| later.episodes.len()).sum();
        let note = if planned == 0 { "Pick a day and time".into() } else { format!("{planned} scheduled") };
        let plan = Plan { sets, ..Plan::of(&show, 0, Vec::new()) };
        let run = move |panel: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
            panel.close(window, cx);
            let (plan, own) = (plan.clone(), panel.download.downgrade());
            let back = move |window: &mut Window, cx: &mut App| {
                own.update(cx, |download, cx| download.open(Step::Choose, window, cx)).ok();
            };
            window.defer(cx, move |window, cx| plan_panel(plan, At::Under(at), Some(Rc::new(back)), window, cx));
        };
        Some(self.row("download-later", "calendar-clock", "Later…", note, run, cx))
    }

    fn to_save(&self, cx: &App) -> Option<Vec<i64>> {
        let here = saved::on_device(cx).filter(|_| saved::takes_more(cx))?;
        let download = self.download.read(cx);
        let (id, supplied) = (download.id(cx), download.supplied(cx));
        let listed = Listed::of(supplied.episodes(), supplied.now, supplied.unreleased);
        let lean = filler::skips(id, cx) && listed.has_both();
        let wanted = listed.out().filter(|one| !lean || !passed_over(one));
        let out: Vec<(i64, bool)> = wanted.map(|one| (one.number, one.watched)).collect();
        let has = |number: i64| here.saved.contains(&(id, number)) || here.saving.contains(&(id, number));
        (!out.is_empty()).then(|| left_to_save(&out, has))
    }

    fn save_row(&self, film: bool, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        let left = self.to_save(cx)?;
        if left.is_empty() {
            let open = |panel: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
                panel.close(window, cx);
                window.defer(cx, open_device_list);
            };
            return Some(self.row("open-saved", "circle-check", "On this device", "Open Downloads", open, cx));
        }
        let words = if film { "Save to this device".into() } else { format!("Save {} to this device", left.len()) };
        let run = move |panel: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
            if left.len() > MANY_TO_SAVE {
                return panel.turn(Step::Save(left.clone()), window, cx);
            }
            panel.save(&left, window, cx);
        };
        Some(self.row("save-here", "save", words, "Watch with the PC off", run, cx))
    }

    fn save(&self, numbers: &[i64], window: &mut Window, cx: &mut Context<Self>) {
        let download = self.download.read(cx);
        let id = download.id(cx);
        let title = download.whole.read(cx).page(cx).map(|page| page.title.clone()).unwrap_or_default();
        saved::save(id, &title, numbers, cx);
        undo::say(format!("Saving {title} to this device"), cx);
        self.close(window, cx);
    }

    fn many_to_save(&self, numbers: Vec<i64>, cx: &mut Context<Self>) -> gpui::Div {
        let yes = format!("Save {}", numbers.len());
        let note = "The PC downloads the ones it doesn't have. This device needs room for all of them.";
        let run = move |panel: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
            panel.save(&numbers, window, cx);
        };
        self.question(note.into(), yes, false, run, cx)
    }

    fn question(
        &self,
        note: String,
        yes: String,
        red: bool,
        run: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let look = look::of(cx);
        let yes = button("yes", yes);
        let yes = if red { yes.full_red() } else { yes.main() };
        div().p(u(12.)).flex().flex_col().gap(u(12.)).child(div().body_words().text_color(look.body).child(note)).child(
            div()
                .flex()
                .gap(u(8.))
                .child(yes.on_click(cx.listener(move |panel, _, window, cx| run(panel, window, cx))))
                .child(button("cancel", "Cancel").on_click(cx.listener(|panel, _, window, cx| {
                    panel.turn(Step::Choose, window, cx);
                }))),
        )
    }

    fn space(&self, numbers: Option<Vec<i64>>, cx: &mut Context<Self>) -> gpui::Div {
        let download = self.download.read(cx);
        let supplied = download.supplied(cx);
        let (get, switch) = match &numbers {
            Some(numbers) => (supplied.only(numbers), None),
            None => {
                let get = supplied.get(filler::skips(download.id(cx), cx));
                let switch = self.no_filler(&get, cx);
                (get, switch)
            }
        };
        if get.numbers.is_empty() {
            return self.choices(cx);
        }
        let ask = get.ask();
        let numbers = get.numbers;
        let run = move |panel: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
            let numbers = numbers.clone();
            panel.download.update(cx, |download, cx| download.send(numbers, cx));
            panel.close(window, cx);
        };
        div().flex().flex_col().children(switch).child(self.question(ask.note, ask.yes, false, run, cx))
    }

    fn stopping(&self, cx: &mut Context<Self>) -> gpui::Div {
        let get = self.download.read(cx).get(cx);
        if get.waiting == 0 {
            return self.choices(cx);
        }
        let ask = get.stop();
        let run = |panel: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
            panel.download.update(cx, |download, cx| download.stop(cx));
            panel.close(window, cx);
        };
        self.question(ask.note, ask.yes, true, run, cx)
    }
}

impl Render for Panel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let inside = match self.step.clone() {
            Step::Choose => self.choices(cx),
            Step::Space(numbers) => self.space(numbers, cx),
            Step::Stop => self.stopping(cx),
            Step::Save(numbers) => self.many_to_save(numbers, cx),
        };
        div()
            .id("download-panel")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|panel, event, window, cx| panel.key(event, window, cx)))
            .p(u(8.))
            .child(inside)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_unwatched_episodes_are_saved_unless_all_were_watched() {
        let some = [(1, true), (2, false), (3, false)];
        assert_eq!(left_to_save(&some, |_| false), [2, 3]);
        assert_eq!(left_to_save(&some, |number| number == 2), [3]);
        assert!(left_to_save(&some, |number| number > 1).is_empty());
        let seen = [(1, true), (2, true)];
        assert_eq!(left_to_save(&seen, |number| number == 1), [2]);
    }

    #[test]
    fn the_button_is_always_spoken_as_download() {
        assert_eq!(spoken("Download 27 unwatched"), "Download 27 unwatched");
        assert_eq!(spoken("All on the PC"), "Download, all on the PC");
        assert_eq!(spoken("3 queued"), "Download, 3 queued");
    }
}
