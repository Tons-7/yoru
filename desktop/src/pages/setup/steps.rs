use gpui::prelude::*;
use gpui::{AnyElement, AnyView, App, Context, Div, Role, SharedString, Window, div};
use gpui_kit::TestSupportExt as _;

use super::guide::{self, AFTER, Choice, GB, NAMES, PICTURE, SOUND, STEPS, chosen, name};
use super::{Setup, Told, badge, passed, picks, sign};
use crate::here::alone;
use crate::look::{self, Words, u};
use crate::nav;
use crate::pages::settings::shared::{How, bar, commit, panel, part, piece, row, set};
use crate::pages::settings::{carry, own, pc};
use crate::parts::button::button;
use crate::parts::card::Tone;
use crate::parts::controls::{notice, segments, setting_group, setting_row};
use crate::parts::on_phone;
use crate::parts::ring;
use crate::parts::settle::settle;
use crate::server::system::Component;
use crate::state::places::{Place, Settings, Step, Tab};

const TEMPORARY_MAC: &str = "Yoru is running from a temporary place, so it can't update itself. Move it to Applications and open it from there first.";
const TEMPORARY: &str =
    "Yoru is running from inside the zip, so what it downloads is lost. Extract it to a folder of its own first.";
const SYNCED: &str = "The episodes folder is synced by OneDrive, so every episode is uploaded. Exit Yoru, then move Yoru's folder, or cache_dir in config.toml, out of OneDrive.";

const POINTS: [(&str, &str, &str); 3] = [
    ("play", "Plays while it downloads", "Pick an episode and it starts, without waiting for the whole file."),
    ("user", "Keeps your list", "Progress goes to AniList or MyAnimeList, and comes back from them."),
    ("smartphone", "Phone and TV too", concat!("Watch on your other devices once ", here!(), " is set up.")),
];

fn muted(words: impl Into<SharedString>, cx: &App) -> Div {
    div().small_words().text_color(look::of(cx).muted).child(words.into())
}

fn heading(words: &'static str, cx: &App) -> Div {
    div().label_words().text_color(look::of(cx).text).child(words)
}

fn wrong(id: &str, cx: &App) -> Option<Div> {
    let words = own::fault(id, cx)?;
    Some(div().small_words().text_color(look::of(cx).bad).child(words))
}

fn titled(words: &'static str, below: AnyElement, cx: &App) -> Div {
    div().flex().flex_col().gap(u(8.)).child(heading(words, cx)).child(below)
}

fn column() -> Div {
    div().flex().flex_col().gap(u(20.))
}

fn warning(setup: &Told) -> Option<&'static str> {
    match (setup.temporary, setup.synced) {
        (true, _) if cfg!(target_os = "macos") => Some(TEMPORARY_MAC),
        (true, _) => Some(TEMPORARY),
        (false, true) => Some(SYNCED),
        (false, false) => None,
    }
}

impl Setup {
    pub fn body(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        match self.step {
            Step::Welcome => self.welcome(window, cx),
            Step::Sources => self.sources(window, cx),
            Step::Account => self.account(window, cx),
            Step::Watching => self.watching(cx),
            Step::Storage => self.storage(window, cx),
            Step::Computer => self.computer(window, cx),
            Step::Done => self.done(window, cx),
        }
    }

    fn value(&self, key: &str, cx: &App) -> String {
        self.ground.read(cx).prefs.data(cx).map(|prefs| prefs.word(key).to_string()).unwrap_or_default()
    }

    fn piece(&mut self, id: &'static str, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyView> {
        if let Some(made) = self.pieces.get(id) {
            return Some(made.clone());
        }
        let entry = self.ground.read(cx).entry(id, cx)?;
        let made = piece(&entry, &self.ground.clone(), window, cx)?;
        self.pieces.insert(id, made.clone());
        Some(made)
    }

    fn panel(&mut self, id: &'static str, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let made = self.piece(id, window, cx);
        let entry = self.ground.read(cx).entry(id, cx)?;
        Some(panel(&entry, &self.ground, made, cx).test_support().into_any_element())
    }

    fn rows(&mut self, ids: &[&'static str], window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let mut all = Vec::new();
        for id in ids {
            let made = self.piece(id, window, cx);
            if let Some(entry) = self.ground.read(cx).entry(id, cx) {
                all.push(row(&entry, &self.ground, made, How { back: false, new: false }, cx));
            }
        }
        setting_group("").rows(all).into_any_element()
    }

    fn question(&self, id: &'static str, title: &'static str, choices: &[Choice], cx: &App) -> Div {
        let value = chosen(choices, &self.value(id, cx));
        let ground = self.ground.clone();
        let made = segments(id, title, value.value.to_string()).wide();
        let made = choices.iter().fold(made, |made, choice| made.part(choice.value.to_string(), choice.short));
        let made = made.on_change(move |value: String, window, cx| {
            set(id, &value, &ground, window, cx);
            if id == "audio.prefer" {
                let told = if value == "either" { "both" } else { &value };
                commit("notify.releases", told, &ground, cx);
            }
        });
        let all = div().flex().flex_col().gap(u(8.)).child(heading(title, cx)).child(made);
        self.follow.hold(id, all.children(wrong(id, cx)).child(muted(value.about, cx)), cx)
    }

    fn part(&self, it: &Component, setup: &Told, cx: &App) -> crate::parts::controls::SettingRow {
        let picks = picks(cx);
        let known = guide::named(&it.name);
        let title = known.as_ref().map_or(it.label.clone(), |known| known.title.into());
        let locked = guide::locked(it, setup, &picks);
        let about = if locked {
            let needs = guide::named(&it.needs).map_or(it.needs.clone(), |known| known.title.to_lowercase());
            format!("Needs the {needs}.")
        } else {
            known.map_or(it.purpose.clone(), |known| known.about.into())
        };
        let size = if it.present || it.size.is_empty() { String::new() } else { format!(" {}.", it.size) };
        let id = SharedString::from(format!("pick-{}", it.name));
        let made = setting_row(id.clone(), title).help(format!("{about}{size}")).beneath(self.follow.row(id, cx));
        let progress = guide::progress(setup, &it.name);
        if it.present || !it.manual.is_empty() || progress.is_some_and(|it| guide::moving(it.stage)) {
            return match part(&it.name, setup, cx) {
                Some(told) => made.below(told),
                None => made,
            };
        }
        let failed = progress.map(|it| it.error.clone()).filter(|error| !error.is_empty());
        let wrong = failed.unwrap_or_else(|| it.problem.clone());
        let name = it.name.clone();
        made.error(Some(SharedString::from(wrong))).off(locked.then(SharedString::default)).switch(
            picks.contains(&name) && !locked,
            move |on, _, cx| {
                let mut picks = super::picks(cx);
                if on {
                    picks.insert(name.clone());
                } else {
                    picks.remove(&name);
                }
                let _ = own::set(guide::PICKED, &guide::packed(&picks), cx);
            },
        )
    }

    fn parts(&self, setup: &Told, cx: &mut Context<Self>) -> Div {
        let open = self.parts_open;
        let words = guide::fetching(setup, &picks(cx));
        let line = div()
            .flex()
            .items_center()
            .justify_between()
            .gap(u(12.))
            .child(div().flex_1().min_w_0().body_words().text_color(look::of(cx).body).child(words))
            .child(
                button("parts-open", if open { "Hide parts" } else { "Choose parts" }).plain().opens(open).on_click(
                    cx.listener(|page, _, _, cx| {
                        page.parts_open = !page.parts_open;
                        cx.notify();
                    }),
                ),
            );
        let rows = open.then(|| {
            let rows: Vec<_> = guide::parts(setup).into_iter().map(|it| self.part(it, setup, cx)).collect();
            setting_group("").rows(rows)
        });
        let all = div().flex().flex_col().gap(u(8.)).child(self.follow.hold("parts-line", line, cx)).children(rows);
        div().child(settle("parts-fold", open, all))
    }

    fn welcome(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let Some(setup) = self.told(cx) else { return column().child(muted("Loading…", cx)) };
        let look = look::of(cx).clone();
        let points = POINTS.into_iter().filter(|(sign, ..)| !alone() || *sign != "smartphone");
        let points = points.map(|(sign, title, about)| {
            div().flex().items_center().gap(u(14.)).child(badge(sign, look.tint, look.on_tint)).child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(div().strong_words().text_color(look.text).child(title))
                    .child(muted(about, cx)),
            )
        });
        column()
            .children(warning(&setup).map(|words| notice("setup-warning", Tone::Wait, words)))
            .when(on_phone(), |all| all.child(heading("Yoru on your PC too?", cx)).child(self.with_the_pc(cx)))
            .children(points)
            .children((!guide::parts(&setup).is_empty()).then(|| self.parts(&setup, cx)))
            .when(!on_phone(), |all| all.child(self.rows(&[carry::ROW], window, cx)))
            .child(self.rows(&["restore-backup"], window, cx))
    }

    fn with_the_pc(&self, cx: &App) -> impl IntoElement + use<> {
        let watch = setting_row("setup-pc", "Watch from the PC")
            .help("The PC keeps the list and the episodes, and has to be on.")
            .beneath(self.follow.row("setup-pc", cx))
            .control(button("setup-pc-open", "Connect").on_click(|_, window, cx| pc::open(window, cx)));
        let copy = setting_row("setup-copy", "Copy its setup to this device")
            .help("Its sites, AniList, settings and list, once. This device then works without the PC.")
            .beneath(self.follow.row("setup-copy", cx))
            .control(
                button("setup-copy-open", "Copy")
                    .name("Copy the PC's setup to this device")
                    .on_click(|_, window, cx| carry::open(window, cx)),
            );
        setting_group("").rows([watch, copy])
    }

    fn sources(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        column()
            .children(self.panel("release-sites", window, cx))
            .children((!alone()).then(|| heading("Anime you already have", cx)))
            .children(if alone() { None } else { self.panel("local-folders", window, cx) })
    }

    fn account(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        column()
            .child(titled("AniList", self.rows(&["anilist"], window, cx), cx))
            .child(titled("MyAnimeList", self.rows(&["mal"], window, cx), cx))
            .child(muted(concat!("Without either, Yoru keeps a list of its own on ", here!(), "."), cx))
            .child(self.rows(&["profile-picture", "profile-name"], window, cx))
    }

    fn watching(&mut self, cx: &mut Context<Self>) -> Div {
        let (openings, endings) = (self.value("playback.autoskip_op", cx), self.value("playback.autoskip_ed", cx));
        let about = match (openings.as_str(), endings.as_str()) {
            ("auto", "auto") => "With an Undo each time.",
            ("off", "off") => "No Skip button shows either. Settings can bring it back.",
            (one, other) if one == other => "A Skip button shows instead.",
            _ => "Openings and endings are set separately in Settings.",
        };
        let ground = self.ground.clone();
        let skip = setting_row("skip-both", "Skip openings and endings by itself").help(about).switch(
            openings == "auto" && endings == "auto",
            move |on, _, cx| {
                let value = if on { "auto" } else { "button" };
                commit("playback.autoskip_op", value, &ground, cx);
                commit("playback.autoskip_ed", value, &ground, cx);
            },
        );
        let ground = self.ground.clone();
        let next = setting_row("next-by-itself", "Play the next episode by itself").switch(
            self.value("playback.autonext", cx) == "true",
            move |on, _, cx| {
                commit("playback.autonext", if on { "true" } else { "false" }, &ground, cx);
            },
        );
        let skipping = own::fault("playback.autoskip_op", cx).or_else(|| own::fault("playback.autoskip_ed", cx));
        let skip = skip.error(skipping).beneath(self.follow.row("skip-both", cx));
        let next = next.error(own::fault("playback.autonext", cx)).beneath(self.follow.row("next-by-itself", cx));
        column()
            .child(self.question("audio.prefer", "Audio", &SOUND, cx))
            .child(self.question("quality.prefer", "Picture", &PICTURE, cx))
            .child(self.question("display.titles", "Show names in", &NAMES, cx))
            .child(setting_group("").rows([skip, next]))
    }

    fn room(&self, cx: &App) -> Div {
        let id = "cache.budget_bytes";
        let now = self.value(id, cx);
        let ground = self.ground.clone();
        let made = segments(id, "Room for watched episodes", now.clone()).wide();
        let made = guide::budgets(&now).into_iter().fold(made, |made, bytes| {
            let words = if bytes % GB == 0 { (bytes / GB).to_string() } else { guide::gigabytes(bytes) };
            made.part(bytes.to_string(), words)
        });
        let made = made.on_change(move |value: String, window, cx| set(id, &value, &ground, window, cx));
        let about = "When it's full, the oldest watched episodes go first. Episodes you keep don't count.";
        div()
            .flex()
            .flex_col()
            .gap(u(8.))
            .child(heading("Room for watched episodes, in GB", cx))
            .child(made)
            .children(wrong(id, cx))
            .child(muted(about, cx))
    }

    fn storage(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let folders = self.panel("folders", window, cx);
        column()
            .child(self.follow.hold("room-line", self.room(cx), cx))
            .child(self.question("cache.autodelete", "After you finish an episode", &AFTER, cx))
            .children(folders.map(|folders| titled("Where things go", folders, cx)))
    }

    fn computer(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let ids: &[&str] = match on_phone() {
            true => &["notify.enabled", "downloads.on_mobile_data"],
            false => &["window.on_close", "start-at-sign-in", "start-menu", "notify.enabled", "update.auto"],
        };
        column().child(self.rows(ids, window, cx))
    }

    fn told_card(&self, step: Step, note: guide::Note, cx: &App) -> impl IntoElement + use<> {
        let look = look::of(cx).clone();
        let warns = note.warn.is_some();
        let (fill, ink) = if warns { (look.control, look.wait) } else { (look.tint, look.on_tint) };
        let over = look.hover_row;
        let about = note.warn.unwrap_or(note.about);
        let about_ink = if warns { look.wait } else { look.muted };
        div()
            .id(SharedString::from(format!("done-{}", step.word())))
            .role(Role::Link)
            .aria_label(format!("{}: {}. {about}", name(step), note.value))
            .tab_index(0)
            .min_h(u(68.))
            .px(u(14.))
            .py(u(10.))
            .flex()
            .items_center()
            .gap(u(14.))
            .rounded(u(12.))
            .bg(look.card)
            .when(warns, |card| card.border_1().border_color(look.wait_mark))
            .cursor_pointer()
            .hover(move |card| card.bg(over))
            .focus_visible(|card| card.shadow(ring(&look)))
            .on_click(move |_, window, cx| {
                nav::open(Place::Setup(step), window, cx);
            })
            .child(badge(sign(step), fill, ink))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(div().tiny_words().text_color(look.muted).child(name(step)))
                    .child(div().strong_words().text_color(look.text).truncate().child(note.value))
                    .child(div().small_words().text_color(about_ink).child(about)),
            )
            .when(warns, |card| card.child(div().label_words().text_color(look.wait).child("Fix")))
            .test_support()
    }

    fn done(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let passed = passed(cx);
        let cards = STEPS.map(|step| {
            let note = self.ground.read(cx).with(cx, |facts| guide::note(step, facts, &passed));
            self.follow.hold(format!("done-line-{}", step.word()), self.told_card(step, note, cx), cx)
        });
        let shared = self.ground.read(cx).access.data(cx).is_some_and(|access| access.reachable);
        let walled = shared && self.ground.read(cx).with(cx, |facts| guide::walled(facts.firewall));
        let code = if shared { self.panel("pairing-link", window, cx) } else { None };
        let wall = walled.then(|| {
            let open = |_: &gpui::ClickEvent, window: &mut Window, cx: &mut App| {
                let place = Settings { row: "firewall".into(), ..Settings::on(Tab::Devices) };
                nav::open(Place::Settings(place), window, cx);
            };
            let line = div()
                .flex()
                .flex_col()
                .items_start()
                .gap(u(8.))
                .child(notice("setup-firewall", Tone::Wait, "Windows Firewall isn't letting phones in yet."))
                .child(button("open-firewall", "Allow it in Settings").on_click(open));
            self.follow.hold("firewall-line", line, cx)
        });
        let told = self.told(cx);
        let going = told.as_ref().and_then(|setup| guide::under_way(setup)).map(|(words, share)| {
            let line = div()
                .flex()
                .flex_col()
                .gap(u(8.))
                .child(muted(words, cx))
                .children(share.map(|share| bar(share, false, "Downloading", cx)));
            self.follow.hold("download-line", line, cx)
        });
        let trouble = told.as_ref().and_then(|setup| guide::player_trouble(setup));
        let trouble = trouble.map(|why| self.follow.hold("trouble-line", notice("setup-player", Tone::Bad, why), cx));
        let lost: Vec<String> = told.iter().flat_map(|setup| guide::failed_others(setup)).collect();
        let lost = (!lost.is_empty()).then(|| {
            let words = if lost.len() == 1 { "A part didn't download." } else { "Some parts didn't download." };
            let again = button("parts-again", "Try again").on_click(move |_, _, cx| {
                for name in &lost {
                    super::fetch(name.clone(), cx);
                }
            });
            self.follow.hold("parts-line", notice("setup-parts", Tone::Wait, words).button(again), cx)
        });
        column()
            .children(going)
            .children(trouble)
            .children(lost)
            .child(div().flex().flex_col().gap(u(8.)).children(cards))
            .when(!alone(), |all| {
                let devices = self.rows(&["allow-devices"], window, cx);
                all.child(heading("Watch on your phone or TV too", cx)).child(devices)
            })
            .children(wall)
            .children(code)
    }
}
