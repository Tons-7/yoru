use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use gpui::prelude::*;
use gpui::{
    AnyElement, App, ClipboardItem, Context, Entity, FontWeight, HighlightStyle, SharedString, StyledText,
    Subscription, Window, div,
};

use super::act::{self, Ask};
use super::bits::{Below, answer, bar, ear, gone, item, line, save_as, saved, small, stack, told};
use super::facts::{Entry, Ground, clock};
use super::own;
use crate::here::alone;
use crate::look::{self, Look, Words, u};
use crate::nav;
use crate::pages::setup::part_name;
use crate::parts::button::{Button, button};
use crate::parts::card::Tone;
use crate::parts::controls::setting_row;
use crate::parts::on_phone;
use crate::parts::settle::{settle, slot};
use crate::rules::activity::size;
use crate::rules::options::{
    self, UpdateStep, newer_phone_app, restart_lines, restart_words, update_buttons, update_percent,
};
use crate::server::Client;
use crate::server::live::Stale;
use crate::server::system::{Component, Install, InstallStage, Notes, Setup, Update, UpdateStage};
use crate::state::fetching::{SetupNow, UpdateNow};
use crate::state::places::{Place, Step};
use crate::state::store::{self, Change};
use crate::state::undo;

const OWN_VERSION: &str = env!("YORU_APP_VERSION");
const UPDATE: &str = "update";
const LOG: &str = "log";
const JOBS: &str = "jobs";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Shape {
    Heading,
    Plain,
    Point,
    Step(usize),
}

#[derive(Clone, Debug, PartialEq)]
struct Block {
    shape: Shape,
    text: String,
}

fn after_mark(line: &str) -> Option<(bool, &str)> {
    let rest = |mark: &str| Some(line.strip_prefix(mark)?.strip_prefix([' ', '\t'])?.trim_start());
    if let Some(text) = ["-", "*", "+"].into_iter().find_map(rest) {
        return Some((false, text));
    }
    let end = line.find(|letter: char| !letter.is_ascii_digit()).filter(|end| *end > 0)?;
    let text = line[end..].strip_prefix(['.', ')'])?.strip_prefix([' ', '\t'])?;
    Some((true, text.trim_start()))
}

fn heading(line: &str) -> Option<&str> {
    let text = line.trim_start_matches('#');
    let marks = line.len() - text.len();
    (1..=6).contains(&marks).then_some(text)?.strip_prefix([' ', '\t']).map(str::trim_start)
}

fn blocks(text: &str) -> Vec<Block> {
    let mut all: Vec<Block> = Vec::new();
    let mut open = false;
    for raw in text.lines() {
        let line = raw.trim();
        let listed = all.last().is_some_and(|last| matches!(last.shape, Shape::Point | Shape::Step(_)));
        if line.is_empty() {
            open = false;
        } else if let Some(text) = heading(line) {
            open = false;
            all.push(Block { shape: Shape::Heading, text: text.into() });
        } else if let Some((numbered, text)) = after_mark(line) {
            open = false;
            let shape = match (numbered, all.last().map(|last| last.shape)) {
                (false, _) => Shape::Point,
                (_, Some(Shape::Step(before))) => Shape::Step(before + 1),
                _ => Shape::Step(1),
            };
            all.push(Block { shape, text: text.into() });
        } else if let Some(last) = all.last_mut().filter(|_| open || listed && raw.starts_with(' ')) {
            last.text.push(' ');
            last.text.push_str(line);
        } else {
            open = true;
            all.push(Block { shape: Shape::Plain, text: line.into() });
        }
    }
    all
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Ink {
    Bold,
    Code,
}

type Marks = Vec<(std::ops::Range<usize>, Ink)>;

fn spans(text: &str) -> (String, Marks) {
    let (mut out, mut marks, mut rest) = (String::new(), Vec::new(), text);
    while let Some(at) = rest.find(['*', '`', '[']) {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let inside = |start: &str, end: &str| {
            let body = rest.strip_prefix(start)?;
            let stop = body.find(end).filter(|stop| *stop > 0)?;
            Some((&body[..stop], &body[stop + end.len()..]))
        };
        let bold = inside("**", "**").filter(|(words, _)| !words.contains('*'));
        let linked = inside("[", "](").and_then(|(words, after)| {
            let end = after.find(')').filter(|end| *end > 0 && !after[..*end].contains(char::is_whitespace))?;
            (!words.contains(']')).then_some((words, &after[end + 1..]))
        });
        let found = bold
            .map(|found| (found, Some(Ink::Bold)))
            .or_else(|| inside("`", "`").map(|found| (found, Some(Ink::Code))))
            .or_else(|| linked.map(|found| (found, None)));
        match found {
            Some(((words, after), ink)) => {
                let start = out.len();
                out.push_str(words);
                marks.extend(ink.map(|ink| (start..out.len(), ink)));
                rest = after;
            }
            None => {
                let mark = rest.chars().next().map_or(rest.len(), char::len_utf8);
                out.push_str(&rest[..mark]);
                rest = &rest[mark..];
            }
        }
    }
    out.push_str(rest);
    (out, marks)
}

fn styled(text: &str, look: &Look) -> StyledText {
    let (words, marks) = spans(text);
    let styles = marks.into_iter().map(|(place, ink)| {
        let style = match ink {
            Ink::Bold => HighlightStyle {
                font_weight: Some(FontWeight::SEMIBOLD),
                color: Some(look.text),
                ..HighlightStyle::default()
            },
            Ink::Code => HighlightStyle { background_color: Some(look.control), ..HighlightStyle::default() },
        };
        (place, style)
    });
    StyledText::new(words).with_highlights(styles.collect::<Vec<_>>())
}

fn notes_body(notes: &str, look: &Look) -> impl IntoElement + use<> {
    let made = blocks(notes).into_iter().map(|block| {
        let words = styled(&block.text, look);
        let base = div().w_full().body_words().text_color(look.body);
        let marked = |mark: String| {
            let mark = div().flex_none().min_w(u(16.)).text_color(look.muted).child(mark);
            base.flex().gap(u(8.)).child(mark).child(div().flex_1().min_w_0().child(styled(&block.text, look)))
        };
        match block.shape {
            Shape::Heading => div().w_full().pt(u(8.)).strong_words().text_color(look.text).child(words),
            Shape::Plain => div().w_full().body_words().text_color(look.body).child(words),
            Shape::Point => marked("•".into()),
            Shape::Step(number) => marked(format!("{number}.")),
        }
    });
    stack().gap(u(6.)).pb(u(12.)).children(made.collect::<Vec<_>>())
}

fn day(published: &str) -> String {
    let at = published.parse::<jiff::Timestamp>().ok();
    at.map(|at| clock().date(at.as_second()).strftime("%b %-d, %Y").to_string()).unwrap_or_default()
}

fn pending(update: &Update) -> Vec<Notes> {
    if !update.available {
        return Vec::new();
    }
    if !update.pending.is_empty() {
        return update.pending.clone();
    }
    let latest = update.latest.iter().filter(|latest| !latest.notes.is_empty());
    let latest = latest.map(|latest| (latest.version.clone(), latest.notes.clone()));
    latest.map(|(version, notes)| Notes { version, notes, ..Notes::default() }).collect()
}

fn pending_words(count: usize) -> String {
    match count {
        0 | 1 => "What the update brings".into(),
        _ => format!("What the update brings: {count} releases since yours"),
    }
}

fn told_by(version: &str, published: &str) -> String {
    let when = day(published);
    if when.is_empty() { format!("Yoru {version}") } else { format!("Yoru {version} · {when}") }
}

pub struct Versions {
    ground: Entity<Ground>,
    brings: bool,
    open: Option<bool>,
    turned: Vec<String>,
    _ear: Subscription,
}

impl Versions {
    pub fn new(ground: &Entity<Ground>, brings: bool, cx: &mut Context<Self>) -> Self {
        Self { ground: ground.clone(), brings, open: None, turned: Vec::new(), _ear: ear(ground, cx) }
    }

    pub fn is_open(&self, cx: &App) -> bool {
        let update = || self.ground.read(cx).update.as_ref().and_then(|update| update.data(cx));
        self.open.unwrap_or_else(|| update().is_some_and(|update| !update.updated_from.is_empty()))
    }

    pub fn about(&self, cx: &App) -> String {
        match &self.notes(cx)[..] {
            [] => String::new(),
            [only] => told_by(&only.version, &only.published),
            several => format!("{} releases", several.len()),
        }
    }

    pub fn turn(&mut self, cx: &mut Context<Self>) {
        self.open = Some(!self.is_open(cx));
        cx.notify();
        self.ground.update(cx, |_, cx| cx.notify());
    }

    fn turn_one(&mut self, version: &String, cx: &mut Context<Self>) {
        match self.turned.iter().position(|one| one == version) {
            Some(at) => drop(self.turned.remove(at)),
            None => self.turned.push(version.clone()),
        }
        cx.notify();
    }

    fn notes(&self, cx: &App) -> Vec<Notes> {
        let update = self.ground.read(cx).update.as_ref().and_then(|update| update.data(cx));
        let Some(update) = update else { return Vec::new() };
        let notes = if self.brings { pending(&update) } else { update.whats_new.clone() };
        notes.into_iter().filter(|notes| !notes.notes.trim().is_empty()).collect()
    }
}

impl Below for Versions {
    fn empty(&self, cx: &App) -> bool {
        self.notes(cx).is_empty()
    }
}

impl Render for Versions {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = look::of(cx).clone();
        let notes = self.notes(cx);
        let count = notes.len();
        let part = if self.brings { "pending" } else { "since" };
        if let ([only], false) = (&notes[..], self.brings) {
            return stack().child(notes_body(&only.notes, &look));
        }
        let made: Vec<_> = notes
            .into_iter()
            .enumerate()
            .map(|(at, notes)| {
                let open = (at == 0) != self.turned.contains(&notes.version);
                let (version, versions) = (notes.version.clone(), cx.weak_entity());
                let id = SharedString::from(format!("notes-{part}-{version}"));
                let row = setting_row(id, format!("Yoru {version}")).help(day(&notes.published)).under(true);
                let row = row.folds(open, move |_, cx| {
                    let _ = versions.update(cx, |versions, cx| versions.turn_one(&version, cx));
                });
                stack().gap(u(0.)).child(div().mx(u(-16.)).child(row)).child(settle(("notes-fold", at), open, {
                    div().children(open.then(|| notes_body(&notes.notes, &look)))
                }))
            })
            .collect();
        stack()
            .gap(u(0.))
            .when(self.brings && count > 0, |all| all.child(small(pending_words(count), cx).pb(u(8.))))
            .children(made)
    }
}

fn keep_update(got: &Update, cx: &mut App) {
    let got = got.clone();
    store::amend::<UpdateNow>(move |_, now| *now = got.clone(), cx);
}

fn restart(cx: &mut App) {
    act::ask_yoru(UPDATE, |yoru| yoru.restart_into_update(), keep_update, cx);
}

fn ask_restart(window: &mut Window, cx: &mut App) {
    let handle = window.window_handle();
    let fresh = move |got: Option<&Update>, cx: &mut App| {
        if let Some(got) = got {
            keep_update(got, cx);
            if got.busy.is_empty() {
                return restart(cx);
            }
        }
        let update = got.cloned().or_else(|| store::known(&UpdateNow, cx).map(|known| (*known).clone()));
        let (title, words) = restart_words(&update.unwrap_or_default());
        let note = restart_lines(got).into_iter().map(|line| format!("• {line}")).collect::<Vec<_>>().join("\n");
        let run = Rc::new(|_: &mut Window, cx: &mut App| restart(cx));
        let buttons: Vec<(SharedString, bool, act::Run)> = vec![("Restart now".into(), false, run)];
        let _ = handle.update(cx, |_, window, cx| {
            act::ask(Ask { title, words: words.into(), note: note.into(), buttons }, window, cx);
        });
    };
    let failed = fresh.clone();
    own::begin(UPDATE, cx);
    Change::new(|yoru| yoru.update())
        .then(move |got, cx| {
            own::done(UPDATE, cx);
            fresh(Some(got), cx);
        })
        .otherwise(move |_, cx| {
            own::done(UPDATE, cx);
            failed(None, cx);
        })
        .send(cx);
}

fn step(step: UpdateStep, window: &mut Window, cx: &mut App) {
    match step {
        UpdateStep::Check => act::ask_yoru(UPDATE, |yoru| yoru.check_update(), keep_update, cx),
        UpdateStep::Download => act::ask_yoru(UPDATE, |yoru| yoru.download_update(), keep_update, cx),
        UpdateStep::Restart => ask_restart(window, cx),
        UpdateStep::Fetch => {
            let link = store::known(&UpdateNow, cx).and_then(|update| newer_phone_app(&update, OWN_VERSION));
            if let Some((_, link)) = link {
                cx.open_url(&link);
            }
        }
    }
}

fn own_update(ground: &Entity<Ground>, cx: &App) -> Option<Arc<Update>> {
    let ground = ground.read(cx);
    let update = ground.update.as_ref()?.data(cx)?;
    (!update.fixed && ground.host(cx)).then_some(update)
}

pub fn update_control(entry: &Entry, ground: &Entity<Ground>, cx: &App) -> Option<AnyElement> {
    let Some(update) = own_update(ground, cx) else {
        let update = ground.read(cx).update.as_ref()?.data(cx).filter(|_| on_phone() && !alone())?;
        newer_phone_app(&update, OWN_VERSION)?;
        let get = button("update-phone", "Update this app").main();
        return Some(get.on_click(|_, window, cx| step(UpdateStep::Fetch, window, cx)).into_any_element());
    };
    let off = gone(cx);
    let buttons = update_buttons(&update).into_iter().enumerate().map(|(at, (which, words, ready))| {
        let check = which == UpdateStep::Check;
        let words = if check && entry.busy { "Checking…".into() } else { words };
        let why = (!ready).then(|| SharedString::from("The update is on its way"));
        let made = button(("update-step", at), words).busy(entry.busy && check).off(off.clone().or(why));
        let made = if check { made } else { made.main() };
        made.on_click(move |_, window, cx| step(which, window, cx))
    });
    Some(line().w_auto().children(buttons.collect::<Vec<_>>()).into_any_element())
}

pub fn update_progress(ground: &Entity<Ground>, cx: &App) -> Option<AnyElement> {
    let update = own_update(ground, cx).filter(|update| update.stage == UpdateStage::Downloading)?;
    let share = update_percent(&update)? as f32 / 100.;
    Some(bar(share, false, "Downloading the update", cx).into_any_element())
}

pub fn setup_guide() -> AnyElement {
    let open = |_: &gpui::ClickEvent, window: &mut Window, cx: &mut App| {
        nav::open(Place::Setup(Step::Welcome), window, cx);
    };
    button("setup-guide-open", "Open").on_click(open).into_any_element()
}

const FITS_A_PHONE: usize = 200_000;

fn newest(log: &str, most: usize) -> &str {
    let from = log.ceil_char_boundary(log.len().saturating_sub(most));
    let cut = &log[from..];
    if from == 0 { cut } else { cut.find('\n').map_or(cut, |at| &cut[at + 1..]) }
}

pub fn log_buttons(entry: &Entry, cx: &App) -> AnyElement {
    let (busy, off) = (entry.busy, gone(cx));
    let made = |id: &'static str, words: &'static str| button(id, words).busy(busy).off(off.clone());
    let copy = |_: &gpui::ClickEvent, _: &mut Window, cx: &mut App| {
        own::begin(LOG, cx);
        Change::new(|yoru| yoru.log())
            .then(|words, cx| {
                own::done(LOG, cx);
                let part = if on_phone() { newest(words, FITS_A_PHONE) } else { words };
                cx.write_to_clipboard(ClipboardItem::new_string(part.to_string()));
                if part.len() < words.len() {
                    undo::say("Copied the newest part of the log", cx);
                } else {
                    undo::copied("Copied", cx);
                }
            })
            .otherwise(|_, cx| own::blame(LOG, "Couldn't copy the log; Save log keeps it as a file.", cx))
            .send(cx);
    };
    let save = |_: &gpui::ClickEvent, window: &mut Window, cx: &mut App| {
        let took = |path: PathBuf, _: &mut Window, cx: &mut App| {
            let kept = path.clone();
            let run = move |yoru: &Client| {
                let words = yoru.log()?;
                std::fs::write(&path, words).map_err(|_| {
                    let trouble = crate::server::fault::Trouble::OwnFile;
                    crate::server::fault::Fault::words(trouble, "The log couldn't be saved there.")
                })
            };
            act::ask_yoru(LOG, run, move |_, cx| own::tell(LOG, saved(&kept), cx), cx);
        };
        save_as("yoru-log.txt", took, window, cx);
    };
    let show = |_: &gpui::ClickEvent, _: &mut Window, cx: &mut App| {
        act::ask_yoru(LOG, |yoru| yoru.show_log(), |_, _| {}, cx);
    };
    line()
        .w_auto()
        .child(made("log-copy", "Copy log").on_click(copy))
        .child(made("log-save", "Save log").on_click(save))
        .children((!alone()).then(|| made("log-show", "Show in folder").on_click(show)))
        .into_any_element()
}

#[derive(Clone, Debug, PartialEq)]
enum State {
    Fine,
    Said(Tone, String),
    ByHand(String),
    Moving(String, Option<f32>),
    Offer(String, String),
}

fn state(part: &Component, progress: Option<&Install>) -> State {
    let stage = progress.map(|progress| progress.stage);
    let done = stage == Some(InstallStage::Done);
    let failed = stage == Some(InstallStage::Failed);
    let newer = part.present && !part.latest.is_empty() && !part.version.is_empty() && part.latest != part.version;
    let current = !newer || progress.is_some_and(|progress| progress.version == part.latest);
    if part.present && done && progress.is_some_and(|progress| progress.unchecked) && current {
        return State::Said(Tone::Wait, "Installed, but not checked: no checksum was published.".into());
    }
    if part.present && !failed && !newer {
        return State::Fine;
    }
    if part.present && done && current {
        return State::Said(Tone::Good, "Installed".into());
    }
    if !part.manual.is_empty() {
        return State::ByHand(part.manual.clone());
    }
    if let Some(progress) = progress.filter(|_| !done && !failed) {
        let share = (progress.total > 0).then(|| progress.bytes as f32 / progress.total as f32);
        let words = match progress.stage {
            InstallStage::Downloading if progress.total > 0 => {
                format!("Downloading {} of {}", size(progress.bytes), size(progress.total))
            }
            InstallStage::Downloading => format!("Downloading {}", size(progress.bytes)),
            InstallStage::Extracting => "Unpacking…".into(),
            _ => "Looking up the current version…".into(),
        };
        return State::Moving(words, share);
    }
    let words = match (failed, newer) {
        (true, _) => "Try again".into(),
        (_, true) => format!("Update to {}", part.latest),
        _ => "Install".into(),
    };
    let why = match progress {
        Some(progress) if !progress.error.is_empty() => progress.error.clone(),
        _ if done => "It was installed, but the file is gone. Antivirus may have removed it.".into(),
        _ => String::new(),
    };
    State::Offer(words, why)
}

fn install(name: &str, cx: &mut App) {
    let (asked, id) = (name.to_string(), format!("install-{name}"));
    let change = Change::new(move |yoru| yoru.install(&asked)).makes_old(Stale::everything());
    act::send(&id, change, |_, _| {}, cx);
}

fn offer(part: &Component, words: String, why: String, cx: &App) -> (Button, Vec<AnyElement>) {
    let (id, name) = (format!("install-{}", part.name), part.name.clone());
    let made = button(SharedString::from(format!("{id}-go")), words.clone())
        .name(format!("{words} {}", part.label))
        .busy(own::busy(&id, cx))
        .off(gone(cx))
        .on_click(move |_, _, cx| install(&name, cx));
    let why = (!why.is_empty()).then(|| told(SharedString::from(format!("{id}-why")), Tone::Bad, why, cx));
    (made, why.into_iter().chain(answer(&id, cx)).collect())
}

fn beside(name: &str, setup: &Setup, cx: &App) -> Vec<AnyElement> {
    let Some(own) = setup.components.iter().find(|part| part.name == name) else { return Vec::new() };
    let progress = setup.progress.iter().find(|progress| progress.component == name);
    let sign = |key: &str, tone: Tone, words: &'static str| {
        let sign = told(SharedString::from(format!("{key}-{name}")), tone, words, cx);
        div().flex_none().child(sign).into_any_element()
    };
    let there = || sign("there", Tone::Good, if own.system { "On this system" } else { "Installed" });
    match state(own, progress) {
        State::Fine if !own.problem.is_empty() => vec![sign("trouble", Tone::Wait, "Needs attention")],
        State::Fine | State::Said(Tone::Good, _) => vec![there()],
        State::Offer(words, why) if !setup.config_path.is_empty() => {
            let updates = own.present && why.is_empty();
            let (made, below) = offer(own, if updates { "Update".into() } else { words }, why, cx);
            updates.then(there).into_iter().chain([made.into_any_element()]).chain(below).collect()
        }
        _ => part(name, setup, cx).into_iter().collect(),
    }
}

pub fn part(name: &str, setup: &Setup, cx: &App) -> Option<AnyElement> {
    let part = setup.components.iter().find(|part| part.name == name)?;
    let progress = setup.progress.iter().find(|progress| progress.component == name);
    let here = !setup.config_path.is_empty();
    let id = format!("install-{name}");
    let look = look::of(cx);
    let whole = |all: gpui::Div| Some(all.w_full().pb(u(8.)).into_any_element());
    match state(part, progress) {
        State::Fine => {
            let ready = told(SharedString::from(id), Tone::Good, "Ready", cx);
            Some(div().flex_none().child(ready).into_any_element())
        }
        State::Said(tone, words) => Some(told(SharedString::from(id), tone, words, cx)),
        State::ByHand(command) if here => {
            let last = if name == "ffmpeg" { "restart Yoru" } else { "check again" };
            let then = format!("Install it, then {last}:");
            whole(stack().child(small(then, cx)).child(div().label_words().text_color(look.text).child(command)))
        }
        State::Moving(words, share) => {
            whole(stack().child(small(words, cx)).children(share.map(|share| bar(share, false, "Downloading", cx))))
        }
        State::Offer(words, why) if here => {
            let (made, below) = offer(part, words, why, cx);
            if below.is_empty() {
                return Some(div().flex().flex_none().child(made).into_any_element());
            }
            whole(stack().child(line().child(made)).children(below))
        }
        _ => {
            let newer = part.present && !part.latest.is_empty() && part.latest != part.version;
            let words = match (newer, part.present) {
                (true, _) => format!("{} is available", part.latest),
                (_, true) => "Installed".into(),
                _ => "Not installed".into(),
            };
            Some(small(words, cx).into_any_element())
        }
    }
}

pub fn programs(entry: &Entry, cx: &App) -> AnyElement {
    let Some(setup) = store::known(&SetupNow, cx) else { return div().into_any_element() };
    let rows = entry.lines.iter().enumerate().map(|(at, line)| {
        let title = part_name(&line.id).map_or_else(|| line.title.clone(), Into::into);
        let parts = beside(&line.id, &setup, cx);
        let progress = setup.progress.iter().find(|progress| progress.component == line.id);
        let own = setup.components.iter().find(|part| part.name == line.id);
        let moving = own.is_some_and(|own| matches!(state(own, progress), State::Moving(..)));
        let key = parts.len() as u64 * 2 + u64::from(moving);
        let row = item(SharedString::from(format!("part-{}", line.id)), title, line.about.clone(), cx)
            .when(at == 0, |row| row.border_t_0())
            .children(parts);
        settle(SharedString::from(format!("part-slot-{}", line.id)), key, row)
    });
    stack().gap(u(0.)).children(rows.collect::<Vec<_>>()).into_any_element()
}

pub fn encoder(ground: &Entity<Ground>, cx: &App) -> Option<AnyElement> {
    let setup = ground.read(cx).setup.data(cx).filter(|setup| !setup.encoder.is_empty())?;
    let ink = look::of(cx).body;
    Some(div().label_words().text_color(ink).child(options::encoder_name(&setup.encoder)).into_any_element())
}

fn run_job(name: &str, ground: &Entity<Ground>, cx: &mut App) {
    let (asked, ground, id) = (name.to_string(), ground.downgrade(), format!("job-{name}"));
    let after = move |cx: &mut App| {
        let _ = ground.update(cx, |ground, cx| {
            if let Some(jobs) = &ground.jobs {
                jobs.again(cx);
            }
        });
    };
    let failed = (id.clone(), after.clone());
    own::begin(&id, cx);
    Change::new(move |yoru| yoru.run_job(&asked))
        .then(move |_, cx| {
            own::done(&id, cx);
            after(cx);
        })
        .otherwise(move |fault, cx| {
            let (id, after) = &failed;
            match fault.status {
                409 => own::done(id, cx),
                _ => own::blame(id, format!("Didn't start: {}", fault.words), cx),
            }
            after(cx);
        })
        .send(cx);
}

pub struct Jobs {
    ground: Entity<Ground>,
    _ear: Subscription,
}

impl Jobs {
    pub fn new(ground: &Entity<Ground>, cx: &mut Context<Self>) -> Self {
        Self { ground: ground.clone(), _ear: ear(ground, cx) }
    }
}

impl Render for Jobs {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let ground = self.ground.read(cx);
        let Some(entry) = ground.entry(JOBS, cx) else { return stack() };
        let jobs = ground.jobs.as_ref().and_then(|jobs| jobs.data(cx));
        let failed: Vec<&str> = jobs
            .iter()
            .flat_map(|jobs| jobs.iter())
            .filter(|job| !job.last_error.is_empty())
            .filter_map(|job| entry.lines.iter().find(|line| line.id == job.name).map(|line| line.title.as_str()))
            .collect();
        let trouble = failed_words(&failed).map(|words| told("jobs-failed", Tone::Wait, words, cx));
        let list = jobs_list(&entry, &self.ground, cx);
        stack().gap(u(0.)).child(slot("trouble", trouble.map(|trouble| div().pb(u(8.)).child(trouble)))).child(list)
    }
}

fn failed_words(failed: &[&str]) -> Option<String> {
    match failed {
        [] => None,
        [only] => Some(format!("One failed: {only}")),
        many => Some(format!("{} failed: {}", many.len(), many.join(", "))),
    }
}

fn jobs_list(entry: &Entry, ground: &Entity<Ground>, cx: &App) -> AnyElement {
    let running = ground.read(cx).jobs.as_ref().and_then(|jobs| jobs.data(cx));
    let off = gone(cx);
    let rows = entry.lines.iter().map(|line| {
        let id = format!("job-{}", line.id);
        let mut jobs = running.iter().flat_map(|jobs| jobs.iter());
        let on = own::busy(&id, cx) || jobs.any(|job| job.name == line.id && job.running);
        let words = if on { "Running" } else { "Run" };
        let (name, ground) = (line.id.clone(), ground.clone());
        let answer = answer(&id, cx);
        let (slot, there) = (SharedString::from(format!("{id}-slot")), answer.is_some());
        let row = item(SharedString::from(id), line.title.clone(), line.about.clone(), cx)
            .child(
                button(SharedString::from(format!("run-{}", line.id)), words)
                    .name(format!("{words} {}", line.title))
                    .busy(on)
                    .off(off.clone())
                    .on_click(move |_, _, cx| run_job(&name, &ground, cx)),
            )
            .children(answer);
        settle(slot, there, row)
    });
    let made: Vec<_> = rows.collect();
    stack().id(JOBS).gap(u(0.)).children(made).into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(text: &str) -> Vec<(Shape, String)> {
        blocks(text).into_iter().map(|block| (block.shape, block.text)).collect()
    }

    #[test]
    fn a_long_log_is_cut_to_its_newest_whole_lines() {
        assert_eq!(newest("one\ntwo\nthree", 100), "one\ntwo\nthree");
        assert_eq!(newest("one\ntwo\nthree", 7), "three");
        assert_eq!(newest("日本日本", 4), "本");
    }

    #[test]
    fn release_notes_become_headings_points_and_paragraphs() {
        let got = read(concat!(
            "## New\r\n- **One** thing\r\n  goes on\n* Two\n\n",
            "Plain words\nover two lines\n\n1. First\n2) Second"
        ));
        let want = [
            (Shape::Heading, "New"),
            (Shape::Point, "**One** thing goes on"),
            (Shape::Point, "Two"),
            (Shape::Plain, "Plain words over two lines"),
            (Shape::Step(1), "First"),
            (Shape::Step(2), "Second"),
        ];
        assert_eq!(got, want.map(|(shape, text)| (shape, text.to_string())));
        assert_eq!(read("#hashtag and -dash"), [(Shape::Plain, "#hashtag and -dash".to_string())]);
        assert!(read("\n \n").is_empty());
    }

    #[test]
    fn marks_inside_a_line_leave_only_their_words() {
        let (words, marks) = spans("**Player**: press `K`, see [the page](https://x.y/z).");
        assert_eq!(words, "Player: press K, see the page.");
        assert_eq!(marks, [(0..6, Ink::Bold), (14..15, Ink::Code)]);
        for odd in ["a * b", "**open", "`", "[no link] here", "[a](b c)", "2 ** 3"] {
            assert_eq!(spans(odd).0, odd);
        }
        assert_eq!(spans("é **ü** ñ"), ("é ü ñ".into(), vec![(3..5, Ink::Bold)]));
    }

    fn part(present: bool, version: &str, latest: &str) -> Component {
        Component { present, version: version.into(), latest: latest.into(), ..Component::default() }
    }

    fn at(stage: InstallStage) -> Install {
        Install { stage, version: "7".into(), ..Install::default() }
    }

    #[test]
    fn a_program_says_what_can_be_done() {
        let offer = |words: &str, why: &str| State::Offer(words.into(), why.into());
        assert_eq!(state(&part(true, "7", "7"), None), State::Fine);
        assert_eq!(state(&part(true, "6", "7"), None), offer("Update to 7", ""));
        assert_eq!(state(&part(false, "", "7"), None), offer("Install", ""));
        let gone = "It was installed, but the file is gone. Antivirus may have removed it.";
        assert_eq!(state(&part(false, "", ""), Some(&at(InstallStage::Done))), offer("Install", gone));
        let failed = Install { error: "no room".into(), ..at(InstallStage::Failed) };
        assert_eq!(state(&part(false, "", ""), Some(&failed)), offer("Try again", "no room"));
        let half = Install { bytes: 1 << 30, total: 2 << 30, ..at(InstallStage::Downloading) };
        let moving = State::Moving("Downloading 1.0 GB of 2.0 GB".into(), Some(0.5));
        assert_eq!(state(&part(false, "", ""), Some(&half)), moving);
        let unchecked = Install { unchecked: true, ..at(InstallStage::Done) };
        assert!(matches!(state(&part(true, "7", "7"), Some(&unchecked)), State::Said(Tone::Wait, _)));
        let by_hand = Component { manual: "brew install ffmpeg".into(), ..part(false, "", "") };
        assert_eq!(state(&by_hand, None), State::ByHand("brew install ffmpeg".into()));
    }

    #[test]
    fn jobs_speak_up_only_when_one_failed() {
        assert_eq!(failed_words(&[]), None);
        assert_eq!(failed_words(&["Sync"]).as_deref(), Some("One failed: Sync"));
        assert_eq!(failed_words(&["Sync", "Corpus"]).as_deref(), Some("2 failed: Sync, Corpus"));
    }

    #[test]
    fn what_an_update_brings_is_counted() {
        assert_eq!(pending_words(1), "What the update brings");
        assert_eq!(pending_words(3), "What the update brings: 3 releases since yours");
        assert!(pending(&Update::default()).is_empty());
    }
}
