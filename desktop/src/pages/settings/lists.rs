use gpui::prelude::*;
use gpui::{App, Context, Entity, FocusHandle, Focusable, Role, SharedString, Subscription, Window, div};
use gpui_kit::TestSupportExt as _;
use gpui_kit::component::input::{InputEvent, InputState};

use super::act;
use super::bits::{Below, ear, gone, input, item, line, small, stack, typed, write};
use super::facts::{Entry, Ground};
use super::own;
use crate::images::picture;
use crate::look::{self, Words, u};
use crate::nav;
use crate::parts::button::button;
use crate::parts::controls::{field, switch, toggle_pill};
use crate::parts::settle::settle;
use crate::parts::{layers, ring};
use crate::rules::options::{self, Amount};
use crate::server::live::Stale;
use crate::server::shows::Marks;
use crate::state::fetching::{HiddenShows, SubtitleKeySet};
use crate::state::places::Place;
use crate::state::store::{self, Change};

const FIRST: usize = 5;

pub struct ListField {
    id: &'static str,
    name: SharedString,
    ground: Entity<Ground>,
    input: Entity<InputState>,
    kept: String,
    _ears: [Subscription; 2],
}

impl ListField {
    pub fn new(entry: &Entry, ground: &Entity<Ground>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = input(entry.example, options::list_text(&entry.value), window, cx);
        let typing = cx.subscribe(&input, |list: &mut Self, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                list.save(cx);
            }
        });
        let heard = cx.observe_in(ground, window, Self::heard);
        cx.on_release(|list, cx| list.save(cx)).detach();
        Self {
            id: entry.id,
            name: entry.title.clone(),
            ground: ground.clone(),
            input,
            kept: entry.value.clone(),
            _ears: [typing, heard],
        }
    }

    fn heard(&mut self, ground: Entity<Ground>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(entry) = ground.read(cx).entry(self.id, cx) else { return };
        if entry.value == self.kept {
            return;
        }
        let untouched =
            options::list_text(&options::list_saved(&self.input.read(cx).value())) == options::list_text(&self.kept);
        self.kept = entry.value;
        if own::fault(self.id, cx).is_some() {
            return cx.notify();
        }
        if untouched || !self.input.focus_handle(cx).is_focused(window) {
            write(&self.input, options::list_text(&self.kept), window, cx);
        }
        cx.notify();
    }

    fn save(&mut self, cx: &mut App) {
        let next = options::list_saved(&self.input.read(cx).value());
        if options::list_text(&next) != options::list_text(&self.kept) {
            act::commit(self.id, &next, &self.ground, cx);
        }
    }
}

impl Render for ListField {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        field((self.id, 0usize), &self.input, self.name.clone()).off(gone(cx))
    }
}

pub fn languages(entry: &Entry, ground: &Entity<Ground>, cx: &App) -> impl IntoElement + use<> {
    let chosen = options::chosen_languages(&entry.value);
    let off = entry.off.clone().or_else(|| gone(cx));
    let pills: Vec<_> = entry
        .choices
        .iter()
        .map(|choice| {
            let place = chosen.iter().position(|code| *code == choice.value);
            let words = match place {
                Some(place) => format!("{} · {}", place + 1, choice.label),
                None => choice.label.clone(),
            };
            let (id, code, ground) = (entry.id, choice.value.clone(), ground.clone());
            let value = entry.value.clone();
            toggle_pill(SharedString::from(format!("language-{}", choice.value)), words, place.is_some())
                .off(off.clone())
                .on_change(move |_, _, cx| act::commit(id, &options::turn_language(&value, &code), &ground, cx))
        })
        .collect();
    line().children(pills)
}

const ACROSS: f32 = 220.;
const MOST_ACROSS: usize = 3;

pub fn home_rows(entry: &Entry, ground: &Entity<Ground>, cx: &App) -> impl IntoElement + use<> {
    let look = look::of(cx);
    let hidden = options::hidden_home_rows(&entry.value);
    let off = entry.off.clone().or_else(|| gone(cx));
    let rows: Vec<_> =
        options::HOME_ROWS
            .iter()
            .map(|(row, name)| {
                let on = !hidden.iter().any(|id| id == row);
                let (id, ground, value) = (entry.id, ground.clone(), entry.value.clone());
                div()
                    .flex_1()
                    .min_w(u(ACROSS))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(u(12.))
                    .child(div().body_words().text_color(look.body).child(*name))
                    .child(switch(SharedString::from(format!("home-{row}")), *name, on).off(off.clone()).on_change(
                        move |on, _, cx| act::commit(id, &options::turn_home_row(&value, row, on), &ground, cx),
                    ))
            })
            .collect();
    let fill = (1..MOST_ACROSS).map(|_| div().flex_1().min_w(u(ACROSS)).h_0());
    div().w_full().flex().flex_wrap().gap_x(u(32.)).children(rows).children(fill)
}

pub struct Jimaku {
    ground: Entity<Ground>,
    input: Entity<InputState>,
    _ears: [Subscription; 2],
}

const JIMAKU: &str = "jimaku";

impl Jimaku {
    pub fn new(ground: &Entity<Ground>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = input("API key", "", window, cx);
        input.update(cx, |input, cx| input.set_masked(true, window, cx));
        let typing = cx.subscribe(&input, |jimaku: &mut Self, _, event: &InputEvent, cx| match event {
            InputEvent::PressEnter { .. } => jimaku.save(cx),
            InputEvent::Change => cx.notify(),
            _ => {}
        });
        Self { ground: ground.clone(), input, _ears: [typing, ear(ground, cx)] }
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        let key = typed(&self.input, cx);
        if !key.is_empty() && !own::busy(JIMAKU, cx) {
            keep_key(key, cx);
        }
    }
}

fn keep_key(key: String, cx: &mut App) {
    let run = move |yoru: &crate::server::Client| yoru.set_jimaku_key(&key);
    let then = |set: &bool, cx: &mut App| {
        let set = *set;
        store::amend::<SubtitleKeySet>(move |_, now| *now = set, cx);
    };
    act::ask_yoru(JIMAKU, run, then, cx);
}

impl Jimaku {
    fn has_key(&self, cx: &App) -> Option<bool> {
        let ground = self.ground.read(cx);
        let set = ground.jimaku.as_ref()?.data(cx)?;
        ground.host(cx).then_some(*set)
    }
}

impl Below for Jimaku {
    fn empty(&self, cx: &App) -> bool {
        self.has_key(cx).is_none()
    }
}

impl Render for Jimaku {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (busy, off) = (own::busy(JIMAKU, cx), gone(cx));
        let Some(set) = self.has_key(cx) else { return div() };
        if set {
            if !self.input.read(cx).value().is_empty() {
                write(&self.input, "", window, cx);
            }
            return line().child(button("jimaku-remove", "Remove key").busy(busy).off(off).on_click(
                |_, window, cx| {
                    let words = "Japanese subtitles from Jimaku leave the player until you add a key again.";
                    let run = |_: &mut Window, cx: &mut App| keep_key(String::new(), cx);
                    act::sure("Remove the Jimaku key?", words, "Remove key", run, window, cx);
                },
            ));
        }
        let empty = typed(&self.input, cx).is_empty();
        let off = off.or_else(|| empty.then(|| "Paste a key first".into()));
        let save = button("jimaku-save", if busy { "Checking…" } else { "Save" }).busy(busy).off(off);
        line()
            .child(field("jimaku-key", &self.input, "Jimaku API key").width(300.))
            .child(save.on_click(cx.listener(|jimaku, _, _, cx| jimaku.save(cx))))
    }
}

pub struct Hidden {
    ground: Entity<Ground>,
    all: bool,
    _ear: Subscription,
}

impl Hidden {
    pub fn new(ground: &Entity<Ground>, cx: &mut Context<Self>) -> Self {
        Self { ground: ground.clone(), all: false, _ear: ear(ground, cx) }
    }
}

fn show_again(show: i64, cx: &mut App) {
    let marks = Marks { hidden: Some(false), ..Marks::default() };
    let change = Change::new(move |yoru| yoru.set_marks(show, &marks))
        .show::<HiddenShows>(move |_, shows| shows.retain(|hidden| hidden.anime_id != show))
        .makes_old(Stale::after_not_interested());
    act::send("not-interested", change, |_, _| {}, cx);
}

impl Below for Hidden {
    fn empty(&self, cx: &App) -> bool {
        let shows = self.ground.read(cx).hidden.as_ref().and_then(|hidden| hidden.data(cx));
        shows.is_none_or(|shows| shows.is_empty())
    }
}

impl Render for Hidden {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = look::of(cx).clone();
        let shows = self.ground.read(cx).hidden.as_ref().and_then(|hidden| hidden.data(cx));
        let Some(shows) = shows.filter(|shows| !shows.is_empty()) else { return stack() };
        let count = if self.all { shows.len() } else { FIRST };
        let off = gone(cx);
        let rows: Vec<_> = shows
            .iter()
            .take(count)
            .map(|show| {
                let id = show.anime_id;
                let title = if show.title.is_empty() { format!("Show {id}") } else { show.title.clone() };
                let ring = ring(&look);
                div()
                    .w_full()
                    .min_h(u(56.))
                    .flex()
                    .items_center()
                    .gap(u(12.))
                    .border_t_1()
                    .border_color(look.line)
                    .child(
                        div()
                            .id(("hidden", id.unsigned_abs()))
                            .role(Role::Link)
                            .aria_label(title.clone())
                            .tab_index(0)
                            .flex_1()
                            .min_w_0()
                            .min_h(u(52.))
                            .flex()
                            .items_center()
                            .gap(u(12.))
                            .rounded(u(8.))
                            .cursor_pointer()
                            .focus_visible(move |all| all.shadow(ring))
                            .on_click(move |_, window, cx| {
                                nav::open(Place::Show(id), window, cx);
                            })
                            .child(
                                div()
                                    .flex_none()
                                    .w(u(32.))
                                    .h(u(48.))
                                    .rounded(u(6.))
                                    .overflow_hidden()
                                    .bg(look.control)
                                    .child(
                                        picture(show.cover.clone().map(SharedString::from)).size_full().rounded(u(6.)),
                                    ),
                            )
                            .child(div().min_w_0().truncate().body_words().text_color(look.text).child(title.clone()))
                            .test_support(),
                    )
                    .child(
                        button(("show-again", id.unsigned_abs()), "Show again")
                            .plain()
                            .name(format!("Show {title} again"))
                            .off(off.clone())
                            .on_click(move |_, _, cx| show_again(id, cx)),
                    )
            })
            .collect();
        let words = if self.all { "Show fewer".to_string() } else { format!("Show all {}", shows.len()) };
        let rows = stack().gap(u(0.)).children(rows);
        stack().gap(u(0.)).child(settle("hidden-rows", self.all, rows)).when(shows.len() > FIRST, |all| {
            all.child(div().flex().child(button("hidden-all", words).plain().opens(self.all).on_click(cx.listener(
                |hidden, _, _, cx| {
                    hidden.all = !hidden.all;
                    cx.notify();
                },
            ))))
        })
    }
}

pub struct Custom {
    id: &'static str,
    amount: Amount,
    ground: Entity<Ground>,
    input: Entity<InputState>,
    _typing: Subscription,
}

impl Focusable for Custom {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.input.focus_handle(cx)
    }
}

impl Custom {
    pub fn open(entry: &Entry, ground: &Entity<Ground>, window: &mut Window, cx: &mut App) {
        let Some(amount) = entry.amount.clone() else { return };
        let (id, ground) = (entry.id, ground.clone());
        let view = cx.new(|cx| {
            let input = input("", amount.start.clone(), window, cx);
            let typing = cx.subscribe_in(&input, window, |custom: &mut Self, _, event, window, cx| match event {
                InputEvent::PressEnter { .. } => custom.save(window, cx),
                InputEvent::Change => cx.notify(),
                _ => {}
            });
            Self { id, amount, ground, input, _typing: typing }
        });
        layers::dialog(entry.title.clone(), view, 480., window, cx);
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(value) = self.amount.value(&typed(&self.input, cx)) else { return };
        let (id, ground) = (self.id, self.ground.clone());
        window.defer(cx, move |window, cx| {
            layers::close(window, cx);
            act::set(id, &value, &ground, window, cx);
        });
    }
}

impl Render for Custom {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let words = typed(&self.input, cx);
        let fits = self.amount.value(&words).is_some();
        let limits = SharedString::from(self.amount.limits());
        let wrong = (!words.is_empty() && !fits).then(|| SharedString::from(format!("Use {limits}.")));
        let name = format!("Custom value in {}", self.amount.unit);
        stack()
            .gap(u(16.))
            .child(
                field("custom", &self.input, name)
                    .help(limits.clone())
                    .error(wrong)
                    .width(220.)
                    .after(div().pr(u(14.)).child(small(self.amount.unit, cx))),
            )
            .child(
                line()
                    .justify_end()
                    .child(button("cancel", "Cancel").plain().on_click(|_, window, cx| {
                        layers::close(window, cx);
                    }))
                    .child(
                        button("save", "Save")
                            .main()
                            .off((!fits).then_some(limits))
                            .on_click(cx.listener(|custom, _, window, cx| custom.save(window, cx))),
                    ),
            )
    }
}

pub fn subtitle_look(value: &str) -> impl IntoElement + use<> {
    let yellow = matches!(value, "yellow" | "yellow-box");
    let boxed = matches!(value, "box" | "yellow-box");
    let ink = if yellow { gpui::rgb(0xffff00) } else { gpui::rgb(0xffffff) };
    let words = "Where to next?";
    let edge =
        |x: f32, y: f32| div().absolute().left(u(x)).top(u(y)).label_words().text_color(gpui::black()).child(words);
    let line = div().relative().label_words().text_color(ink);
    let line = if boxed {
        line.px(u(6.)).py(u(2.)).rounded(u(2.)).bg(gpui::black().opacity(0.62)).child(words)
    } else {
        let edges = [(-1., 0.), (1., 0.), (0., -1.), (0., 1.), (1., 1.)];
        line.children(edges.map(|(x, y)| edge(x, y))).child(div().relative().child(words))
    };
    let ground = gpui::linear_gradient(
        135.,
        gpui::linear_color_stop(gpui::rgb(0x384868), 0.),
        gpui::linear_color_stop(gpui::rgb(0x6e5546), 1.),
    );
    div().w(u(176.)).h(u(44.)).rounded(u(8.)).bg(ground).flex().items_center().justify_center().child(line)
}

pub fn sources(entry: &Entry, cx: &App) -> impl IntoElement + use<> {
    let link = || button("thetvdb", "thetvdb.com").plain().after("external-link");
    let rows: Vec<_> = entry
        .lines
        .iter()
        .map(|line| {
            let row = item(SharedString::from(line.id.clone()), line.title.clone(), line.about.clone(), cx);
            row.when(line.id.starts_with("TheTVDB"), |row| {
                row.child(link().on_click(|_, _, cx| cx.open_url(options::TVDB_LINK)))
            })
        })
        .collect();
    stack().gap(u(0.)).children(rows)
}
