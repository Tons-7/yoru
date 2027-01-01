use std::rc::Rc;
use std::time::Duration;

use gpui::prelude::*;
use gpui::{
    AnyElement, App, ClickEvent, Context, Div, Entity, FocusHandle, Focusable, Global, Role, SharedString,
    Subscription, Task, Window, div, px,
};
use gpui_kit::TestSupportExt as _;
use gpui_kit::base::input::TextareaState;
use gpui_kit::component::input::{InputEvent, InputState, Textarea};
use serde_json::Value;

use super::send;
use super::things::Show;
use crate::look::{self, Look, Words, u};
use crate::nav;
use crate::pages::episodes::leave_out_filler;
use crate::parts::button::button;
use crate::parts::card::Tone;
use crate::parts::controls::{Choice, field, notice, select, setting_group, setting_row, skeleton};
use crate::parts::{icon, layers, on_phone};
use crate::rules::show::{GroupList, ThisShow, has_filler, note_to_save, sync_line, waits, words_in, words_to_save};
use crate::rules::skipping::Mode;
use crate::server::live::Stale;
use crate::server::settings::Prefs;
use crate::server::shows::Page;
use crate::server::{Client, Fault};
use crate::state::fetching::{AccountList, EpisodeList, PrefsOf, ShowPage};
use crate::state::places::{Place, Settings, Tab};
use crate::state::store::{self, Change, Look as Known, Watch};
use crate::state::undo;

const NOTE: usize = 3;
const NOTE_HINT: &str = "Your note (stays in Yoru)";
const SAY_SAVED: Duration = Duration::from_secs(2);
const AUDIO: &str = "audio.prefer";
const OPENINGS: &str = "playback.autoskip_op";
const ENDINGS: &str = "playback.autoskip_ed";
const DELAY: &str = "subtitle.delay";
const OWN: [(&str, &str); 4] =
    [(AUDIO, "Audio"), (OPENINGS, "Openings"), (ENDINGS, "Endings"), (DELAY, "Subtitle delay")];

type Told = Rc<dyn Fn(i64, &mut App)>;

#[derive(Default)]
struct FillerTold(Vec<Told>);

impl Global for FillerTold {}

pub fn when_filler_changes(run: impl Fn(i64, &mut App) + 'static, cx: &mut App) {
    cx.default_global::<FillerTold>().0.push(Rc::new(run));
}

pub fn this_show(show: &Show, window: &mut Window, cx: &mut App) -> u64 {
    let sheet = cx.new(|cx| Sheet::new(show.clone(), window, cx));
    let id = layers::sheet("This show", sheet.clone(), window, cx);
    sheet.update(cx, |sheet, _| sheet.layer = id);
    let left = sheet.clone();
    layers::when_closed(id, move |_, cx| left.update(cx, Sheet::leave), window, cx);
    id
}

#[derive(Clone, Debug, Default, PartialEq)]
enum Hint {
    #[default]
    Quiet,
    Saving,
    Saved,
    Failed(String),
}

#[derive(Clone, Debug, Default, PartialEq)]
struct Draft {
    saved: String,
    sent: Option<String>,
    lost: bool,
    hint: Hint,
}

impl Draft {
    fn incoming(&mut self, saved: &str, focused: bool) -> Option<String> {
        if focused || self.saved == saved {
            return None;
        }
        self.saved = saved.into();
        (!self.lost && self.sent.is_none()).then(|| saved.into())
    }

    fn goes(&mut self, value: &str) -> bool {
        if self.sent.as_deref() == Some(value) {
            return false;
        }
        (self.sent, self.lost, self.hint) = (Some(value.into()), false, Hint::Saving);
        true
    }

    fn settled(&mut self, fault: Option<String>) {
        self.sent = None;
        self.lost = fault.is_some();
        self.hint = fault.map_or(Hint::Saved, Hint::Failed);
    }

    fn typed(&mut self) {
        self.lost = false;
        if self.hint != Hint::Saving {
            self.hint = Hint::Quiet;
        }
    }
}

struct Sheet {
    show: Show,
    page: Watch<ShowPage>,
    prefs: Watch<PrefsOf>,
    general: Watch<PrefsOf>,
    episodes: Watch<EpisodeList>,
    accounts: Watch<AccountList>,
    drafts: [Draft; 4],
    quiet: [Option<Task<()>>; 4],
    lists: [Entity<InputState>; 3],
    note: Entity<TextareaState>,
    groups_open: bool,
    note_open: bool,
    left: bool,
    layer: u64,
    focus: FocusHandle,
    _keys: Subscription,
}

impl Focusable for Sheet {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

fn own_words(prefs: &Prefs, key: &str) -> Option<String> {
    let set = prefs.overrides.get(key).filter(|set| !set.is_empty())?;
    match key {
        DELAY => delay_words(set),
        AUDIO => Some(match set.as_str() {
            "dub" => "Dubbed".into(),
            "either" => "Either".into(),
            _ => "Subbed".into(),
        }),
        _ => Some(Mode::read(set).label().into()),
    }
}

fn delay_words(saved: &str) -> Option<String> {
    let kept: Value = serde_json::from_str(saved).ok()?;
    let delay = kept.get("delay")?.as_f64().filter(|delay| delay.is_finite())?;
    let group = kept.get("group").and_then(Value::as_str).unwrap_or_default();
    let words = format!("{delay:+.1} s");
    Some(if group.is_empty() { words } else { format!("{words} for {group}") })
}

fn own_choices(prefs: &Prefs) -> Vec<(&'static str, &'static str, String)> {
    OWN.into_iter().filter_map(|(key, name)| Some((key, name, own_words(prefs, key)?))).collect()
}

fn set_all(id: i64, all: Vec<(String, String)>, cx: &App) -> Change<()> {
    let general = store::known(&PrefsOf(0), cx);
    let shown = all.clone();
    let stale = all.iter().fold(Stale::default(), |stale, (key, _)| stale.and(Stale::after_pref(key, id)));
    Change::new(move |yoru: &Client| all.iter().try_for_each(|(key, value)| yoru.set_pref(id, key, value)))
        .show::<PrefsOf>(move |ask, prefs| {
            for (key, value) in shown.iter().filter(|_| ask.0 == id) {
                let usual = general.as_ref().and_then(|general| general.effective.get(key));
                send::write_pref(prefs, id, key, value, usual.map(String::as_str));
            }
        })
        .in_line("prefs")
        .makes_old(stale)
        .failing("Couldn't save that")
}

impl Sheet {
    fn new(show: Show, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let id = show.id;
        let lists = GroupList::ALL.map(|_| cx.new(|cx| InputState::new(window, cx)));
        for (at, input) in lists.iter().enumerate() {
            let wrote = move |sheet: &mut Self, _: &_, event: &InputEvent, _: &mut Window, cx: &mut Context<Self>| {
                sheet.wrote(at, event, cx);
            };
            cx.subscribe_in(input, window, wrote).detach();
        }
        let note = cx
            .new(|cx| TextareaState::new(window, cx).placeholder(NOTE_HINT).auto_grow(2, 8).context_menu(!on_phone()));
        cx.subscribe_in(&note, window, |sheet, _, event: &InputEvent, _, cx| {
            if !matches!(event, InputEvent::PressEnter { .. }) {
                sheet.wrote(NOTE, event, cx);
            }
        })
        .detach();
        let sheet = cx.weak_entity();
        Self {
            page: store::watch(ShowPage(id), cx),
            prefs: store::watch(PrefsOf(id), cx),
            general: store::watch(PrefsOf(0), cx),
            episodes: store::watch(EpisodeList(id), cx),
            accounts: store::watch(AccountList, cx),
            show,
            drafts: Default::default(),
            quiet: Default::default(),
            lists,
            note,
            groups_open: false,
            note_open: false,
            left: false,
            layer: 0,
            focus: cx.focus_handle(),
            _keys: cx.intercept_keystrokes(move |event, window, cx| {
                if event.keystroke.key == "escape" {
                    sheet.update(cx, |sheet, cx| sheet.leave_note(window, cx)).ok();
                }
            }),
        }
    }

    fn leave_note(&self, window: &mut Window, cx: &mut App) {
        if self.typing(NOTE, window, cx) {
            cx.stop_propagation();
            self.focus.focus(window, cx);
        }
    }

    fn typed(&self, at: usize, cx: &App) -> String {
        match self.lists.get(at) {
            Some(input) => input.read(cx).value().to_string(),
            None => self.note.read(cx).value().to_string(),
        }
    }

    fn write(&self, at: usize, words: String, window: &mut Window, cx: &mut App) {
        match self.lists.get(at) {
            Some(input) => input.update(cx, |input, cx| input.set_value(words, window, cx)),
            None => self.note.update(cx, |note, cx| note.set_value(words, window, cx)),
        }
    }

    fn typing(&self, at: usize, window: &Window, cx: &App) -> bool {
        match self.lists.get(at) {
            Some(input) => input.focus_handle(cx).is_focused(window),
            None => self.note.focus_handle(cx).is_focused(window),
        }
    }

    fn own(&self, list: GroupList, cx: &App) -> Vec<String> {
        words_in(self.prefs.data(cx).as_ref().and_then(|prefs| prefs.overrides.get(list.key())))
    }

    fn saved_note(&self, cx: &App) -> String {
        self.page.data(cx).map(|page| page.bookmark.note.clone()).unwrap_or_default()
    }

    fn wrote(&mut self, at: usize, event: &InputEvent, cx: &mut Context<Self>) {
        match event {
            InputEvent::Change => self.drafts[at].typed(),
            InputEvent::Blur => {
                self.save(at, cx);
                let empty = self.typed(NOTE, cx).trim().is_empty() && self.saved_note(cx).is_empty();
                if at == NOTE && empty {
                    self.note_open = false;
                }
            }
            InputEvent::PressEnter { .. } => self.save(at, cx),
            InputEvent::Focus => {}
        }
        cx.notify();
    }

    fn save(&mut self, at: usize, cx: &mut Context<Self>) {
        let (id, typed) = (self.show.id, self.typed(at, cx));
        let Some(list) = GroupList::ALL.get(at).copied() else {
            if self.page.data(cx).is_none() {
                return;
            }
            let saved = self.saved_note(cx);
            let Some(note) = note_to_save(&typed, &saved).map(str::to_string) else { return };
            return self.send(NOTE, &note, send::note_change(id, note.clone()), "Couldn't save your note", cx);
        };
        if self.prefs.data(cx).is_none() {
            return;
        }
        if let Some(value) = words_to_save(&typed, &self.own(list, cx)) {
            self.send(at, &value, send::pref_change(id, list.key(), &value, cx), "Couldn't save that", cx);
        }
    }

    fn send<T: Send + 'static>(
        &mut self,
        at: usize,
        value: &str,
        change: Change<T>,
        what: &'static str,
        cx: &mut Context<Self>,
    ) {
        if !self.drafts[at].goes(value) {
            return;
        }
        let (good, bad, title) = (cx.weak_entity(), cx.weak_entity(), self.show.title.clone());
        change
            .then(move |_, cx| {
                good.update(cx, |sheet, cx| sheet.settled(at, None, cx)).ok();
            })
            .otherwise(move |fault: &Fault, cx| {
                let words = format!("{what}: {}", fault.words);
                let told = bad.update(cx, |sheet, cx| {
                    sheet.settled(at, Some(words.clone()), cx);
                    !sheet.left
                });
                if !matches!(told, Ok(true)) {
                    undo::warn(format!("{what} for {title}: {}", fault.words), None, cx);
                }
            })
            .send(cx);
        cx.notify();
    }

    fn settled(&mut self, at: usize, fault: Option<String>, cx: &mut Context<Self>) {
        self.drafts[at].settled(fault);
        self.quiet[at] = Some(cx.spawn(async move |sheet, cx| {
            cx.background_executor().timer(SAY_SAVED).await;
            sheet
                .update(cx, |sheet, cx| {
                    if sheet.drafts[at].hint == Hint::Saved {
                        sheet.drafts[at].hint = Hint::Quiet;
                        cx.notify();
                    }
                })
                .ok();
        }));
        cx.notify();
    }

    fn leave(&mut self, cx: &mut Context<Self>) {
        self.left = true;
        (0..=NOTE).for_each(|at| self.save(at, cx));
    }

    fn learn(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut told: Vec<(usize, String)> = Vec::new();
        if self.prefs.data(cx).is_some() {
            told.extend(GroupList::ALL.into_iter().enumerate().map(|(at, list)| (at, self.own(list, cx).join(", "))));
        }
        if self.page.data(cx).is_some() {
            told.push((NOTE, self.saved_note(cx)));
        }
        for (at, saved) in told {
            let typing = self.typing(at, window, cx);
            let Some(words) = self.drafts[at].incoming(&saved, typing) else { continue };
            if words != self.typed(at, cx) {
                let sheet = cx.weak_entity();
                window.defer(cx, move |window, cx| {
                    let Some(sheet) = sheet.upgrade() else { return };
                    sheet.update(cx, |sheet, cx| sheet.write(at, words, window, cx));
                });
            }
        }
    }

    fn open_settings(&self, tab: Tab, window: &mut Window, cx: &mut Context<Self>) {
        let layer = self.layer;
        window.defer(cx, move |window, cx| {
            layers::close_one(layer, window, cx);
            nav::open(Place::Settings(Settings::on(tab)), window, cx);
        });
    }

    fn set(&self, key: &str, value: &str, cx: &mut App) {
        send::pref_change(self.show.id, key, value, cx).send(cx);
    }

    fn set_filler(&self, on: bool, cx: &mut App) {
        let id = self.show.id;
        leave_out_filler(id, None, cx);
        for told in cx.default_global::<FillerTold>().0.clone() {
            told(id, cx);
        }
        self.set("playback.skip_filler", if on { "true" } else { "false" }, cx);
    }

    fn use_general(&self, cx: &mut App) {
        let Some(prefs) = self.prefs.data(cx) else { return };
        let id = self.show.id;
        let before: Vec<(String, String)> = own_choices(&prefs)
            .into_iter()
            .filter_map(|(key, ..)| Some((key.to_string(), prefs.overrides.get(key)?.clone())))
            .collect();
        let after = before.iter().map(|(key, _)| (key.clone(), String::new())).collect();
        let words = format!("{} uses your general choices", self.show.title);
        set_all(id, after, cx)
            .then(move |(), cx| {
                let before = before.clone();
                let back = move |cx: &mut App| set_all(id, before, cx).send(cx);
                undo::offer(words.clone(), &format!("own:{id}"), back, cx);
            })
            .send(cx);
    }

    fn own_group(&self, prefs: &Prefs, look: &Look, cx: &Context<Self>) -> Option<Div> {
        let own = own_choices(prefs);
        if own.is_empty() {
            return None;
        }
        let rows = own.into_iter().map(|(key, name, words)| {
            setting_row(key, name).control(div().body_words().text_color(look.body).child(words))
        });
        let clear = button("use-general", "Use the general choices")
            .icon("rotate-ccw")
            .on_click(cx.listener(|sheet, _, _, cx| sheet.use_general(cx)));
        Some(
            div()
                .flex()
                .flex_col()
                .gap(u(8.))
                .child(
                    setting_group("What this show has set for itself")
                        .about("Chosen in the player, for this show only.")
                        .rows(rows),
                )
                .child(div().flex().child(clear)),
        )
    }

    fn sub_row(words: impl Into<SharedString>, look: &Look, control: impl IntoElement) -> Div {
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap_x(u(12.))
            .child(div().flex_1().min_w(u(140.)).body_words().text_color(look.body).child(words.into()))
            .child(control)
    }

    fn rows(&self, page: &Page, prefs: Option<&Prefs>, look: &Look, cx: &Context<Self>) -> AnyElement {
        let general = self.general.data(cx);
        let alerts_off = general.as_ref().is_some_and(|general| general.word("notify.enabled") == "false");
        let own = ThisShow { follow: &page.notify, status: page.list_status, prefs, alerts_off };
        let show = Show { alert: Some(page.notify.on), ..self.show.clone() };
        let id = self.show.id;
        let mut alerts = setting_row("alerts", "Alert me about new episodes")
            .help(own.alert_words())
            .switch(page.notify.on, move |on, _, cx| send::switch_alert(&show, on, cx));
        if alerts_off {
            let on = cx.listener(|sheet, _: &ClickEvent, window, cx| {
                sheet.open_settings(Tab::Notifications, window, cx);
            });
            let button = button("turn-alerts-on", "Turn alerts on").on_click(on);
            alerts = alerts.below(Self::sub_row("Alerts are off in Settings", look, button));
        }
        if let Some(words) = own.wanted_words() {
            let cancel = button("cancel-wanted", "Cancel")
                .name("Cancel the download")
                .on_click(move |_, _, cx| send::not_wanted_change(id).send(cx));
            alerts = alerts.below(Self::sub_row(words, look, cancel));
        }
        let group = setting_group("").row(alerts);
        let Some(prefs) = prefs else { return group.into_any_element() };
        group
            .row(self.downloading(&own, general.as_deref(), look, cx))
            .rows(self.filler(prefs, cx))
            .row(self.groups(&own, general.as_deref(), look, cx))
            .into_any_element()
    }

    fn downloading(
        &self,
        own: &ThisShow,
        general: Option<&Prefs>,
        look: &Look,
        cx: &Context<Self>,
    ) -> crate::parts::controls::SettingRow {
        let view = cx.entity();
        let row = setting_row("auto-download", "Auto-download new episodes")
            .help(own.download_words())
            .off(own.never_downloads().then(SharedString::default))
            .switch(own.downloads(), move |on, _, cx| {
                let value = if on { "true" } else { "false" };
                view.update(cx, |sheet, cx| sheet.set("autodownload.enabled", value, cx));
            });
        if !own.downloads() {
            return row;
        }
        let view = cx.entity();
        let choices: Vec<Choice> = waits(general).into_iter().map(|(value, words)| Choice::new(value, words)).collect();
        let wait = select("wait", "Wait for a better release", own.wait(), choices).on_change(move |value, _, cx| {
            view.update(cx, |sheet, cx| sheet.set("autodownload.wait_hours", &value, cx));
        });
        row.below(Self::sub_row("Wait for a better release", look, wait))
    }

    fn filler(&self, prefs: &Prefs, cx: &Context<Self>) -> Option<crate::parts::controls::SettingRow> {
        self.episodes.data(cx).filter(|list| has_filler(&list.items))?;
        let view = cx.entity();
        let row = setting_row("skip-filler", "Skip filler and recaps")
            .help("In auto-download, download ahead and Next.")
            .switch(prefs.effective.get("playback.skip_filler").is_some_and(|on| on == "true"), move |on, _, cx| {
                view.update(cx, |sheet, cx| sheet.set_filler(on, cx));
            });
        Some(row)
    }

    fn groups(
        &self,
        own: &ThisShow,
        general: Option<&Prefs>,
        look: &Look,
        cx: &Context<Self>,
    ) -> crate::parts::controls::SettingRow {
        let open = self.groups_open;
        let edit = button("edit-groups", if open { "Done" } else { "Edit" })
            .name("Edit release groups")
            .opens(open)
            .on_click(cx.listener(|sheet, _, _, cx| {
                if sheet.groups_open {
                    (0..NOTE).for_each(|at| sheet.save(at, cx));
                }
                sheet.groups_open = !sheet.groups_open;
                cx.notify();
            }));
        let row = setting_row("groups", "Release groups").help(own.group_words()).control(edit);
        if !open {
            return row;
        }
        let lists = GroupList::ALL.into_iter().enumerate().map(|(at, list)| self.one_list(at, list, general, look, cx));
        row.below(div().flex().flex_col().gap(u(8.)).pb(u(8.)).children(lists))
    }

    fn one_list(&self, at: usize, list: GroupList, general: Option<&Prefs>, look: &Look, cx: &Context<Self>) -> Div {
        let usual = words_in(general.and_then(|general| general.effective.get(list.key())));
        let own = !self.own(list, cx).is_empty();
        let help = match (own, usual.is_empty()) {
            (true, false) => format!("Replaces your general list: {}", usual.join(", ")),
            (false, false) => format!("Your general list: {}", usual.join(", ")),
            _ if list == GroupList::Avoid => "Put a comma between several.".into(),
            _ => format!("Like {}. Put a comma between several.", list.example(&usual)),
        };
        let failed = match &self.drafts[at].hint {
            Hint::Failed(words) => Some(SharedString::from(words.clone())),
            _ => None,
        };
        let clear = cx.listener(move |sheet, _: &ClickEvent, window, cx| {
            sheet.write(at, String::new(), window, cx);
            sheet.save(at, cx);
        });
        div().child(field(("list", at), &self.lists[at], list.label()).labelled().help(help).error(failed)).child(
            div()
                .flex()
                .items_center()
                .gap(u(12.))
                .when(own, |all| {
                    all.child(
                        div().ml(u(-16.)).child(
                            button(("clear-list", at), "Clear")
                                .plain()
                                .name(format!("Clear {}", list.label().to_lowercase()))
                                .on_click(clear),
                        ),
                    )
                })
                .children(self.hint(at, look)),
        )
    }

    fn hint(&self, at: usize, look: &Look) -> Option<impl IntoElement + use<>> {
        let (words, ink, saved) = match &self.drafts[at].hint {
            Hint::Saving => ("Saving…", look.muted, false),
            Hint::Saved => ("Saved", look.good, true),
            _ => return None,
        };
        Some(
            div()
                .id(("hint", at))
                .role(Role::Status)
                .aria_label(words)
                .min_h(u(24.))
                .flex()
                .items_center()
                .gap(u(6.))
                .small_words()
                .text_color(ink)
                .when(saved, |all| all.child(icon("check").size(u(16.)).text_color(ink)))
                .child(words)
                .test_support(),
        )
    }

    fn note(&self, look: &Look, window: &Window, cx: &Context<Self>) -> Div {
        let saved = self.saved_note(cx);
        if !self.note_open && saved.is_empty() && self.typed(NOTE, cx).trim().is_empty() {
            let open = cx.listener(|sheet, _: &ClickEvent, window, cx| {
                sheet.note_open = true;
                sheet.note.update(cx, |note, cx| note.focus(window, cx));
                cx.notify();
            });
            return div().flex().child(button("add-note", "Add a note").icon("pencil").on_click(open));
        }
        let focused = self.typing(NOTE, window, cx);
        let failed = match &self.drafts[NOTE].hint {
            Hint::Failed(words) => Some(SharedString::from(words.clone())),
            _ => None,
        };
        let edge = match (&failed, focused) {
            (Some(_), _) => look.bad,
            (None, true) => look.accent_text,
            (None, false) => look.line,
        };
        div()
            .flex()
            .flex_col()
            .gap(u(4.))
            .child(div().label_words().text_color(look.text).child("Your note"))
            .child(
                div()
                    .px(u(12.))
                    .py(u(8.))
                    .rounded(u(10.))
                    .bg(look.card)
                    .border(px(if focused { look.ring } else { 1. }))
                    .border_color(edge)
                    .child(
                        Textarea::new(&self.note)
                            .appearance(false)
                            .aria_label("Your note")
                            .px(px(0.))
                            .text_size(u(14.))
                            .text_color(look.text),
                    ),
            )
            .children(failed.map(|words| {
                div()
                    .id("error")
                    .role(Role::Alert)
                    .aria_label(words.clone())
                    .small_words()
                    .text_color(look.bad)
                    .child(words)
                    .test_support()
            }))
            .children(self.hint(NOTE, look))
    }
}

impl Render for Sheet {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.learn(window, cx);
        let look = look::of(cx).clone();
        let all = div().track_focus(&self.focus).flex().flex_col().gap(u(20.));
        let all = all.child(div().body_words().text_color(look.muted).child(self.show.title.clone()));
        let Some(page) = self.page.data(cx) else {
            let again = cx.listener(|sheet, _: &ClickEvent, _, cx| sheet.page.again(cx));
            return all.child(match self.page.look(cx) {
                Known::Failed(_) | Known::Away => notice("failed", Tone::Bad, "Couldn't load this show.")
                    .icon("circle-alert")
                    .button(button("try-again", "Try again").on_click(again))
                    .into_any_element(),
                _ => skeleton("waiting").rows(56., (0., 0.), 6).cards(44.).into_any_element(),
            });
        };
        let prefs = self.prefs.data(cx);
        let failed = prefs.is_none() && matches!(self.prefs.look(cx), Known::Failed(_) | Known::Away);
        let again = cx.listener(|sheet, _: &ClickEvent, _, cx| sheet.prefs.again(cx));
        let accounts = self.accounts.data(cx);
        let sync = page.sync.as_ref().zip(accounts.as_ref()).map(|(sync, accounts)| sync_line(sync, accounts));
        all.children(prefs.as_deref().and_then(|prefs| self.own_group(prefs, &look, cx)))
            .child(self.rows(&page, prefs.as_deref(), &look, cx))
            .when(failed, |all| {
                all.child(
                    notice("prefs-failed", Tone::Bad, "Couldn't load this show's settings.")
                        .icon("circle-alert")
                        .button(button("try-again", "Try again").on_click(again)),
                )
            })
            .child(self.note(&look, window, cx))
            .children(sync.map(|words| div().small_words().text_color(look.muted).child(words)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_draft_is_sent_once_and_kept_when_it_fails() {
        let mut draft = Draft::default();
        assert_eq!(draft.incoming("one", false), Some("one".into()));
        assert_eq!(draft.incoming("one", false), None);
        assert_eq!(draft.incoming("two", true), None);
        assert!(draft.goes("three"));
        assert!(!draft.goes("three"));
        draft.settled(Some("No answer".into()));
        assert_eq!(draft.hint, Hint::Failed("No answer".into()));
        assert_eq!(draft.incoming("two", false), None);
        draft.typed();
        assert_eq!(draft.incoming("four", false), Some("four".into()));
        assert!(draft.goes("three"));
        draft.settled(None);
        assert_eq!((draft.hint, draft.lost), (Hint::Saved, false));
    }

    #[test]
    fn own_choices_are_told_in_words() {
        let mut prefs = Prefs::default();
        assert!(own_choices(&prefs).is_empty());
        let set =
            [(AUDIO, "dub"), (OPENINGS, "auto"), (ENDINGS, ""), (DELAY, r#"{"group":"SubsPlease","delay":-0.5}"#)];
        for (key, value) in set {
            prefs.overrides.insert(key.into(), value.into());
        }
        let own = own_choices(&prefs).into_iter();
        let words: Vec<String> = own.map(|(_, name, words)| format!("{name} {words}")).collect();
        assert_eq!(words, ["Audio Dubbed", "Openings Auto", "Subtitle delay -0.5 s for SubsPlease"]);
        assert_eq!(delay_words("{}"), None);
        assert_eq!(delay_words("nothing"), None);
    }
}
