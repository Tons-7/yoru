use std::path::{Path, PathBuf};
use std::rc::Rc;

use futures::channel::oneshot::Canceled;
use gpui::prelude::*;
use gpui::{
    AnyElement, App, ClipboardItem, Context, Div, ElementId, Entity, PathPromptOptions, Role, SharedString, Stateful,
    Subscription, Window, div, relative,
};
use gpui_kit::TestSupportExt as _;
use gpui_kit::component::input::InputState;

use super::facts::Ground;
use super::own;
use crate::look::{self, Words, u};
use crate::parts::button::{Button, button};
use crate::parts::card::Tone;
use crate::parts::icon;
use crate::rules::theme::Tone as Told;
use crate::server::live::Reach;
use crate::state::{store, undo};
use crate::system::shell;

pub const GONE: &str = "Yoru isn't answering";

pub fn ear<V: 'static>(ground: &Entity<Ground>, cx: &mut Context<V>) -> Subscription {
    cx.observe(ground, |_, _, cx| cx.notify())
}

pub fn input<V: 'static>(
    empty: impl Into<SharedString>,
    value: impl Into<SharedString>,
    window: &mut Window,
    cx: &mut Context<V>,
) -> Entity<InputState> {
    let (empty, value) = (empty.into(), value.into());
    cx.new(|cx| InputState::new(window, cx).placeholder(empty).default_value(value))
}

pub fn typed(input: &Entity<InputState>, cx: &App) -> String {
    input.read(cx).value().trim().to_string()
}

pub fn write(input: &Entity<InputState>, words: impl Into<SharedString>, window: &mut Window, cx: &mut App) {
    let words = words.into();
    input.update(cx, |input, cx| input.set_value(words, window, cx));
}

pub fn gone(cx: &App) -> Option<SharedString> {
    (*store::here(cx).read(cx).reach() != Reach::Fine).then(|| GONE.into())
}

pub fn small(words: impl Into<SharedString>, cx: &App) -> Div {
    div().small_words().text_color(look::of(cx).muted).child(words.into())
}

pub fn breaks(path: &str) -> String {
    path.replace('\\', "\\\u{200b}").replace('/', "/\u{200b}")
}

pub fn stack() -> Div {
    div().w_full().min_w_0().flex().flex_col().gap(u(8.))
}

pub fn line() -> Div {
    div().w_full().flex().flex_wrap().items_center().gap(u(8.))
}

pub fn tone(told: Told) -> Tone {
    match told {
        Told::Good => Tone::Good,
        Told::Waiting => Tone::Wait,
        Told::Bad => Tone::Bad,
    }
}

pub fn told(id: impl Into<ElementId>, tone: Tone, words: impl Into<SharedString>, cx: &App) -> AnyElement {
    let look = look::of(cx);
    let words = words.into();
    let (name, ink) = match tone {
        Tone::Good => ("circle-check", look.good),
        Tone::Wait => ("triangle-alert", look.wait),
        Tone::Bad => ("circle-alert", look.bad),
        _ => ("info", look.muted),
    };
    div()
        .id(id)
        .role(if tone == Tone::Bad { Role::Alert } else { Role::Status })
        .aria_label(words.clone())
        .w_full()
        .flex()
        .items_start()
        .gap(u(8.))
        .small_words()
        .text_color(ink)
        .child(icon(name).flex_none().size(u(16.)).mt(u(1.)).text_color(ink))
        .child(div().flex_1().min_w_0().child(words))
        .test_support()
        .into_any_element()
}

pub trait Below {
    fn empty(&self, cx: &App) -> bool;
}

pub fn silent(id: &str, cx: &App) -> bool {
    own::fault(id, cx).is_none() && own::told(id, cx).is_none()
}

pub fn answer(id: &str, cx: &App) -> Option<AnyElement> {
    let fault = own::fault(id, cx).map(|words| (Tone::Bad, words));
    let (tone, words) = fault.or_else(|| own::told(id, cx).map(|words| (Tone::Good, words)))?;
    Some(told(SharedString::from(format!("told-{id}")), tone, words, cx))
}

pub fn item(
    id: impl Into<ElementId>,
    title: impl Into<SharedString>,
    about: impl Into<SharedString>,
    cx: &App,
) -> Stateful<Div> {
    let look = look::of(cx);
    let (title, about) = (title.into(), about.into());
    div()
        .id(id)
        .role(Role::ListItem)
        .aria_label(title.clone())
        .w_full()
        .min_h(u(52.))
        .py(u(4.))
        .flex()
        .flex_wrap()
        .items_center()
        .gap_x(u(12.))
        .gap_y(u(4.))
        .border_t_1()
        .border_color(look.line)
        .child(
            div()
                .flex_1()
                .min_w(u(180.))
                .child(div().label_words().text_color(look.text).child(title))
                .when(!about.is_empty(), |all| all.child(div().small_words().text_color(look.muted).child(about))),
        )
}

pub fn bar(share: f32, warns: bool, name: &'static str, cx: &App) -> impl IntoElement + use<> {
    let look = look::of(cx);
    let share = share.clamp(0., 1.);
    let ink = if warns { look.wait_mark } else { look.accent };
    div()
        .id("share")
        .role(Role::ProgressIndicator)
        .aria_label(name)
        .aria_numeric_value(f64::from(share * 100.).round())
        .w_full()
        .h(u(6.))
        .rounded_full()
        .bg(look.control)
        .child(div().h_full().w(relative(share)).rounded_full().bg(ink))
}

pub fn copy(id: impl Into<ElementId>, name: &'static str, words: String) -> Button {
    let id = id.into();
    let place = SharedString::from(format!("copied-{id}"));
    button(id, name).icon("copy").on_click(move |_, _, cx| {
        cx.write_to_clipboard(ClipboardItem::new_string(words.clone()));
        crate::state::undo::copied("Copied", cx);
        own::done(&place, cx);
    })
}

pub fn pick(
    folders: bool,
    words: &'static str,
    then: impl Fn(PathBuf, &mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    let options =
        PathPromptOptions { files: !folders, directories: folders, multiple: false, prompt: Some(words.into()) };
    let asked = cx.prompt_for_paths(options);
    window
        .spawn(cx, async move |cx| {
            let paths = asked.await;
            let _ = cx.update(|window, cx| {
                if let Some(path) = chosen(paths, cx).and_then(|paths| paths.into_iter().next()) {
                    then(path, window, cx);
                }
            });
        })
        .detach();
}

pub fn chosen<T>(answer: Result<anyhow::Result<Option<T>>, Canceled>, cx: &mut App) -> Option<T> {
    match answer.ok()? {
        Ok(chosen) => chosen,
        Err(why) => {
            let portal = cfg!(target_os = "linux") && why.to_string().contains("portal");
            let words = match portal {
                true => "Your desktop has no file picker. Install xdg-desktop-portal-gtk and open Yoru again.".into(),
                false => format!("No file could be chosen: {why}"),
            };
            undo::warn(words, None, cx);
            None
        }
    }
}

pub fn saved(path: &Path) -> String {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    if shell::save(path) {
        format!("{name} is ready. Choose where to keep it.")
    } else {
        format!("Saved: {}", path.display())
    }
}

pub fn save_as(name: &str, then: impl Fn(PathBuf, &mut Window, &mut App) + 'static, window: &mut Window, cx: &mut App) {
    let folder = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from);
    let folder = folder.map(|home| home.join("Downloads")).filter(|folder| folder.is_dir()).unwrap_or_default();
    let asked = cx.prompt_for_new_path(&folder, Some(name));
    window
        .spawn(cx, async move |cx| {
            let path = asked.await;
            let _ = cx.update(|window, cx| {
                if let Some(path) = chosen(path, cx) {
                    then(path, window, cx);
                }
            });
        })
        .detach();
}

pub type Press = Rc<dyn Fn(&mut Window, &mut App)>;

pub fn count(number: i64, one: &str, many: &str) -> String {
    format!("{number} {}", if number == 1 { one } else { many })
}
