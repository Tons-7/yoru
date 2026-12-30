use std::ops::Range;
use std::sync::Arc;
use std::time::Duration;

use gpui::prelude::*;
use gpui::{
    App, Context, Div, FocusHandle, Focusable, FontWeight, Global, HighlightStyle, Role, SharedString, StyledText,
    Task, Window, div,
};
use gpui_kit::TestSupportExt as _;

use crate::actions::clock;
use crate::look::{self, Look, Words, u};
use crate::pages::settings::own;
use crate::parts::button::button;
use crate::parts::layers;
use crate::rules::options::whats_new;
use crate::server::schedule::{Note, Which};
use crate::server::system::{Notes, Update};
use crate::state::fetching::{AccessNow, UpdateNow};
use crate::state::store::{Change, Watch, watch};

pub const SEEN: &str = "yoru.whatsnew.seen";
const NEW_HERE: &str = "new";
const TITLE: &str = "What's new";
const WIDE: f32 = 720.;
const LOOK_AGAIN: Duration = Duration::from_secs(1);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Shape {
    Heading,
    Plain,
    Point,
    Step(usize),
}

type Line = (Shape, String);

fn heading(line: &str) -> Option<&str> {
    let text = line.trim_start_matches('#');
    let marks = line.len() - text.len();
    (1..=6).contains(&marks).then_some(text)?.strip_prefix(' ').map(str::trim)
}

fn listed(line: &str) -> Option<(bool, &str)> {
    let point = ["- ", "* ", "+ "].into_iter().find_map(|mark| line.strip_prefix(mark));
    if let Some(text) = point {
        return Some((false, text.trim()));
    }
    let digits = line.bytes().take_while(u8::is_ascii_digit).count();
    let text = line.get(digits..).filter(|_| digits > 0)?;
    text.strip_prefix(". ").or_else(|| text.strip_prefix(") ")).map(|text| (true, text.trim()))
}

fn lines(text: &str) -> Vec<Line> {
    let mut all: Vec<Line> = Vec::new();
    let mut open = false;
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() {
            open = false;
        } else if let Some(text) = heading(line) {
            all.push((Shape::Heading, text.into()));
            open = false;
        } else if let Some((numbered, text)) = listed(line) {
            let before = match all.last() {
                Some((Shape::Step(number), _)) => *number,
                _ => 0,
            };
            all.push((if numbered { Shape::Step(before + 1) } else { Shape::Point }, text.into()));
            open = true;
        } else if let Some((_, last)) = all.last_mut().filter(|_| open) {
            last.push(' ');
            last.push_str(line);
        } else {
            all.push((Shape::Plain, line.into()));
            open = true;
        }
    }
    all
}

fn inside<'a>(text: &'a str, start: &str, end: &str) -> Option<(&'a str, &'a str)> {
    text.strip_prefix(start)?.split_once(end).filter(|(words, _)| !words.is_empty())
}

fn spans(text: &str) -> (String, Vec<(Range<usize>, bool)>) {
    let (mut out, mut marks, mut rest) = (String::new(), Vec::new(), text);
    while let Some(at) = rest.find(['*', '`', '[']) {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let linked = inside(rest, "[", "](").and_then(|(words, after)| Some((words, after.split_once(')')?.1)));
        let (words, after, bold) = if let Some((words, after)) = inside(rest, "**", "**") {
            (words, after, Some(true))
        } else if let Some((words, after)) = inside(rest, "`", "`") {
            (words, after, Some(false))
        } else if let Some((words, after)) = linked {
            (words, after, None)
        } else {
            (&rest[..1], &rest[1..], None)
        };
        let start = out.len();
        out.push_str(words);
        marks.extend(bold.map(|bold| (start..out.len(), bold)));
        rest = after;
    }
    out.push_str(rest);
    (out, marks)
}

fn styled(text: &str, look: &Look) -> StyledText {
    let (words, marks) = spans(text);
    let styles = marks.into_iter().map(|(place, bold)| {
        let bold_style = HighlightStyle {
            font_weight: Some(FontWeight::SEMIBOLD),
            color: Some(look.text),
            ..HighlightStyle::default()
        };
        let code = HighlightStyle { background_color: Some(look.control), ..HighlightStyle::default() };
        (place, if bold { bold_style } else { code })
    });
    StyledText::new(words).with_highlights(styles.collect::<Vec<_>>())
}

fn body(text: &str, look: &Look) -> Div {
    let made = lines(text).into_iter().map(|(shape, text)| {
        let words = styled(&text, look);
        let row = div().w_full().text_size(u(15.)).line_height(u(22.)).text_color(look.body);
        let mark = match shape {
            Shape::Heading => return div().pt(u(8.)).strong_words().text_color(look.text).child(words),
            Shape::Plain => return row.child(words),
            Shape::Point => "•".to_string(),
            Shape::Step(number) => format!("{number}."),
        };
        row.flex()
            .gap(u(8.))
            .child(div().flex_none().min_w(u(16.)).text_color(look.muted).child(mark))
            .child(div().flex_1().min_w_0().child(words))
    });
    div().flex().flex_col().gap(u(6.)).children(made.collect::<Vec<_>>())
}

fn day(published: &str) -> String {
    let at = published.parse::<jiff::Timestamp>().ok();
    at.map(|at| clock().date(at.as_second()).strftime("%b %-d, %Y").to_string()).unwrap_or_default()
}

fn told(update: &Update) -> Vec<Notes> {
    update.whats_new.iter().filter(|notes| !notes.notes.trim().is_empty()).cloned().collect()
}

pub fn any(update: Option<&Update>) -> bool {
    update.is_some_and(|update| !told(update).is_empty())
}

struct News {
    version: String,
    from: String,
    notes: Vec<Notes>,
    focus: FocusHandle,
}

impl Focusable for News {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

pub fn open(window: &mut Window, cx: &mut App) {
    let handle = window.window_handle();
    Change::new(|yoru| yoru.update())
        .failing("Couldn't load what's new")
        .then(move |update, cx| {
            let update = update.clone();
            let _ = handle.update(cx, |_, window, cx| show(&update, window, cx));
        })
        .send(cx);
}

fn show(update: &Update, window: &mut Window, cx: &mut App) {
    let version = update.current.clone();
    let view = cx.new(|cx| News {
        version: version.clone(),
        from: update.updated_from.clone(),
        notes: told(update),
        focus: cx.focus_handle(),
    });
    let id = layers::dialog(TITLE, view, WIDE, window, cx);
    layers::when_closed(id, move |_, cx| seen(&version, cx), window, cx);
}

fn seen(version: &str, cx: &mut App) {
    if version.is_empty() {
        return;
    }
    let _ = own::set(SEEN, version, cx);
    let version = version.to_string();
    Change::new(move |yoru| {
        let notes = yoru.notes(100, true)?;
        let ours = notes.items.iter().find(|note| tells(note, &version));
        ours.map_or(Ok(()), |note| yoru.read_notes(&Which::These(vec![note.id])))
    })
    .makes_old(crate::server::live::Stale::after_notes())
    .otherwise(|_, _| {})
    .send(cx);
}

fn tells(note: &Note, version: &str) -> bool {
    let update = note.kind == crate::server::schedule::Notice::Update;
    update && !note.read && note.payload.updated && note.payload.version == version
}

impl Render for News {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = look::of(cx).clone();
        let many = self.notes.len() > 1;
        let sections = self.notes.iter().map(|notes| {
            let title = many.then(|| {
                div()
                    .pb(u(8.))
                    .flex()
                    .items_baseline()
                    .gap(u(8.))
                    .child(div().strong_words().text_color(look.text).child(notes.version.clone()))
                    .child(div().small_words().text_color(look.muted).child(day(&notes.published)))
            });
            div().children(title).child(body(&notes.notes, &look))
        });
        div()
            .id("whats-new")
            .track_focus(&self.focus)
            .flex()
            .flex_col()
            .gap(u(24.))
            .child(
                div()
                    .child(
                        div()
                            .id("news-version")
                            .role(Role::Heading)
                            .aria_label(SharedString::from(format!("Yoru {}", self.version)))
                            .title_words()
                            .text_color(look.text)
                            .child(format!("Yoru {}", self.version)),
                    )
                    .when(!self.from.is_empty(), |all| {
                        let words = format!("Updated from {}", self.from);
                        all.child(div().body_words().text_color(look.muted).child(words))
                    }),
            )
            .children(sections.collect::<Vec<_>>())
            .child(button("got-it", "Got it").main().tall().wide().on_click(|_, window, cx| {
                layers::close(window, cx);
            }))
            .test_support()
    }
}

#[derive(Default)]
struct Told(bool);

impl Global for Told {}

pub struct Teller {
    update: Watch<UpdateNow>,
    access: Watch<AccessNow>,
    busy: bool,
    waits: Option<Task<()>>,
}

fn due(update: &Update, seen: &str) -> bool {
    whats_new(update, seen).is_some()
}

impl Teller {
    pub fn new(cx: &mut Context<Self>) -> Self {
        own::install(cx);
        Self { update: watch(UpdateNow, cx), access: watch(AccessNow, cx), busy: false, waits: None }
    }

    pub fn hold(&mut self, busy: bool, cx: &mut Context<Self>) {
        if self.busy != busy {
            self.busy = busy;
            cx.notify();
        }
    }

    fn ready(&self, cx: &App) -> Option<Arc<Update>> {
        let update = self.update.data(cx).filter(|update| due(update, &own::get(SEEN, cx)))?;
        let host = self.access.data(cx).is_some_and(|access| access.host);
        (host && !cx.try_global::<Told>().is_some_and(|told| told.0)).then_some(update)
    }
}

impl Render for Teller {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(current) = self.update.data(cx).map(|update| update.current.clone())
            && !current.is_empty()
            && [NEW_HERE, ""].contains(&own::get(SEEN, cx).as_str())
            && self.update.data(cx).is_some_and(|update| update.updated_from.is_empty())
        {
            cx.defer(move |cx| {
                let _ = own::set(SEEN, &current, cx);
            });
        }
        if let Some(update) = self.ready(cx) {
            if self.busy || layers::any(window, cx) {
                let wait = cx.background_executor().timer(LOOK_AGAIN);
                self.waits = Some(cx.spawn(async move |teller, cx| {
                    wait.await;
                    let _ = teller.update(cx, |_, cx| cx.notify());
                }));
            } else {
                cx.set_global(Told(true));
                window.defer(cx, move |window, cx| show(&update, window, cx));
            }
        }
        div()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::server::schedule::{Notice, Payload};

    #[test]
    fn notes_become_lines() {
        let text = "## New\n\n- **Search**: finds\n  more\n* two\n\nPlain words\ngo on\n1. a\n2) b\n#not";
        let expected = [
            (Shape::Heading, "New"),
            (Shape::Point, "**Search**: finds more"),
            (Shape::Point, "two"),
            (Shape::Plain, "Plain words go on"),
            (Shape::Step(1), "a"),
            (Shape::Step(2), "b #not"),
        ];
        assert_eq!(lines(text), expected.map(|(shape, text)| (shape, text.to_string())));
    }

    #[test]
    fn links_show_only_their_words() {
        let (words, marks) = spans("**Ünder** `x` [here](https://a.b) 2 * 3 [no");
        assert_eq!(words, "Ünder x here 2 * 3 [no");
        assert_eq!(marks, [(0..6, true), (7..8, false)]);
    }

    #[test]
    fn it_comes_once_for_each_version() {
        let notes = vec![Notes { version: "2".into(), notes: "- a".into(), ..Notes::default() }];
        let update = Update { current: "2".into(), updated_from: "1".into(), whats_new: notes, ..Update::default() };
        assert!(due(&update, "") && due(&update, "1"));
        assert!(!due(&update, "2") && !due(&update, NEW_HERE));
        assert!(any(Some(&update)) && !any(Some(&Update::default())) && !any(None));
    }

    #[test]
    fn only_the_same_version_is_read_in_the_bell() {
        let payload = Payload { updated: true, version: "2".into(), ..Payload::default() };
        let note = Note { kind: Notice::Update, payload, ..Note::default() };
        assert!(tells(&note, "2") && !tells(&note, "3"));
        assert!(!tells(&Note { read: true, ..note }, "2"));
    }
}
