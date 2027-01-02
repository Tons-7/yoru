use gpui::prelude::*;
use gpui::{App, Axis, Context, Div, Entity, FocusHandle, Focusable, ScrollHandle, SharedString, Task, Window, div};

use super::bits::{EPISODE, Line, PC, SHOW, go, heading, line, note, pick, plain, segments, switch};
use super::desk::{
    Desk, Do, HELD_HERE, MODE_HERE, Own, QUALITY, RATE_HERE, SHARPER_HERE, SMOOTH_HERE, SPEEDS, Tune, forced, shares,
};
use super::kept;
use super::room::{self, Session};
use super::skips::Skips;
use crate::look::{self, Look, Words as _, u};
use crate::parts::button::button;
use crate::parts::glide::Glide;
use crate::parts::on_phone;
use crate::player::wires::saved_copy;
use crate::rules::room::NORMAL_SPEED;
use crate::rules::skipping::{Choice, HOST_DECIDES, Mode, Part};
use crate::rules::watching::Sleep;
use crate::server::now_millis;
use crate::server::system::{Install, InstallStage};
use crate::state::fetching::SetupNow;
use crate::state::store::{Change, Watch, watch};
use crate::video::motion_missing;

const TAB: &str = "yoru.player.settingsTab";
const CREDIT: &str = "Frame generation by FlyHigh Engine (Apache 2.0); model under CC BY-NC 4.0.";
const MOTION: &str = if cfg!(windows) { "motion" } else { "flyhigh" };
const GET_MOTION: &str = "Get smooth motion";
const NO_MOTION: &str = concat!("Not on ", here!(), " yet.");
const MOTION_ELSEWHERE: &str = concat!("Not on ", here!(), ". It needs Yoru installed here.");
const MOTION_READY: &str = "Ready. It starts when an episode opens.";
const OFF_ON_PHONES: &str = "Off on this device until you turn it on here. It doesn't follow the PC's switch.";
const SAVED_COPY: &str = "This plays the copy saved on this device, as it is.";
const STOPPED: &str = "Off for this episode: this device fell behind.";
const SKIP_HINT: &str = "Button shows Skip while it plays. Auto skips by itself, with Undo.";
const EVERY: std::time::Duration = std::time::Duration::from_secs(20);

const TABS: [(&str, &str); 3] = [("picture", "Picture"), ("sound", "Sound"), ("playback", "Playback")];
const LEVELS: [(&str, &str); 3] = [("off", "Off"), ("medium", "Medium"), ("high", "High")];
const HERE: [(&str, &str, &str); 5] = [
    ("auto", "Auto", concat!("Follows the switch and steps down if ", here!(), " falls behind.")),
    ("off", "Off", "Never on this device."),
    ("light", "Light", "Sharpens, and enlarges on screens bigger than the video. Cheapest; for weak graphics."),
    ("balanced", "Balanced", "The medium networks: about a quarter of the work of Full."),
    ("full", "Full", "The very large networks. For a dedicated graphics card."),
];
const SMOOTH_ON: [(&str, &str, &str); 3] = [
    ("auto", "Auto", "Follows the switch."),
    ("off", "Off", "Never on this device."),
    ("on", "On", "Always on this device."),
];
const DISPLAY_SETTINGS: Option<&str> = if cfg!(windows) {
    Some("ms-settings:display-advanced")
} else if cfg!(target_os = "macos") {
    Some("x-apple.systempreferences:com.apple.Displays-Settings.extension")
} else {
    None
};
const RATES: [(&str, &str); 4] = [("auto", "Auto"), ("low", "Lowest"), ("mid", "Middle"), ("high", "Highest")];
const QUALITIES: [(&str, &str); 5] =
    [("auto", "Auto"), ("original", "Original"), ("1080", "1080p"), ("720", "720p"), ("480", "480p")];
const MODES: [(&str, &str, &str); 6] = [
    ("A", "A · Restore", "Sharpens soft, blurry lines. Safe default for most 1080p web releases."),
    (
        "B",
        "B · Soft restore",
        "Gentler. Better when the source is noisy rather than blurry, since it will not harden compression artefacts.",
    ),
    (
        "C",
        "C · Denoise only",
        "Upscales and denoises without touching linework. Cheapest, and the right pick for clean Blu-ray sources.",
    ),
    ("A+A", "A+A · Restore twice", "Mode A run again. For heavily degraded or low-resolution sources like 480p."),
    (
        "B+B",
        "B+B · Soft restore twice",
        "Mode B run again, for low-resolution sources that are noisy rather than blurry.",
    ),
    (
        "C+A",
        "C+A · Denoise then restore",
        "Cleans the noise first, then rebuilds lines. For sources that are both noisy and soft.",
    ),
];

#[derive(Clone, Copy, PartialEq)]
enum Page {
    Main,
    Sharper,
    Smooth,
    Skips,
    Sleep,
}

pub struct TunePanel {
    desk: Entity<Desk>,
    session: Entity<Session>,
    no_motion: bool,
    setup: Option<Watch<SetupNow>>,
    focus: FocusHandle,
    back: FocusHandle,
    scroll: ScrollHandle,
    glide: Glide,
    tab: String,
    page: Page,
    skips: Skips,
    _clock: Task<()>,
}

impl Focusable for TunePanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

fn mode_key(mode: &str) -> String {
    mode.to_uppercase()
}

fn mode_name(mode: &str) -> &'static str {
    MODES.iter().find(|(known, ..)| *known == mode_key(mode)).map_or(MODES[0].1, |(_, name, _)| name)
}

fn always(here: &str, about: &SharedString, options: &str) -> Option<SharedString> {
    Some(match forced(here)? {
        true => format!("{}. {}", about.trim_end_matches('.'), concat!("Always on for ", here!(), ".")).into(),
        false => format!("{} Change it in {options} options.", concat!("Always off for ", here!(), ".")).into(),
    })
}

fn kept_level(on: bool, here: &str, moded: bool) -> &'static str {
    match (on, here) {
        (false, _) => "auto",
        (true, "full") => "full",
        (true, "balanced") => "balanced",
        (true, _) if moded => "balanced",
        (true, _) => "light",
    }
}

fn sharper_words(here: &str, mode: &str) -> String {
    let name = |here: &str| HERE.iter().find(|(value, ..)| *value == here).map(|(_, name, _)| *name);
    match here {
        "off" => concat!("Off on ", here!()).into(),
        "light" => "Light".into(),
        "auto" => mode_name(mode).into(),
        here => match name(here) {
            Some(name) => format!("{name} · {}", mode_key(mode)),
            None => mode_name(mode).into(),
        },
    }
}

fn smooth_words(here: &str) -> &'static str {
    match here {
        "off" => concat!("Off on ", here!()),
        "on" => concat!("Always on ", here!()),
        _ => "Auto",
    }
}

fn hint(list: &[(&str, &str, &'static str)], chosen: &str) -> &'static str {
    if chosen == "auto" && !shares() {
        return OFF_ON_PHONES;
    }
    list.iter().find(|(value, ..)| *value == chosen).map_or("", |(.., hint)| hint)
}

fn pairs<const N: usize>(list: [(&'static str, &'static str, &'static str); N]) -> [(&'static str, &'static str); N] {
    list.map(|(value, label, _)| (value, label))
}

fn rate_facts(fps: f64, screen: f64) -> Option<String> {
    let number = |value: f64| {
        let text = format!("{value:.3}");
        text.trim_end_matches('0').trim_end_matches('.').to_string()
    };
    let episode = (fps > 0.).then(|| format!("Episode {} fps", number(fps)));
    let screen = (screen > 0.).then(|| format!("Screen {screen:.0} Hz"));
    let parts: Vec<String> = episode.into_iter().chain(screen).collect();
    (!parts.is_empty()).then(|| parts.join(" · "))
}

#[derive(Debug, PartialEq)]
pub struct Getting {
    pub label: String,
    pub under: String,
    pub runs: bool,
}

pub fn getting(what: &str, size: &str, part: Option<&Install>) -> Getting {
    let runs = |label: String| Getting { label, under: String::new(), runs: true };
    match part.map(|part| (part.stage, part)) {
        Some((InstallStage::Failed, part)) => {
            let why = if part.error.is_empty() { "The download failed." } else { &part.error };
            Getting { label: "Try again".into(), under: why.into(), runs: false }
        }
        Some((InstallStage::Extracting, _)) => runs("Unpacking".into()),
        Some((InstallStage::Downloading, part)) if part.total > 0 => {
            runs(format!("Downloading {}%", part.bytes * 100 / part.total))
        }
        Some((InstallStage::Resolving | InstallStage::Downloading | InstallStage::Other, _)) => {
            runs("Downloading".into())
        }
        Some((InstallStage::Done, _)) | None => {
            let size = if size.is_empty() { String::new() } else { format!(" ({size})") };
            Getting { label: format!("{what}{size}"), under: String::new(), runs: false }
        }
    }
}

fn held_back(screen: f64, best: f64) -> Option<(String, String)> {
    let gain = screen > 0. && screen < 118. && best > screen + 5.;
    gain.then(|| {
        let label = format!("Your screen is set to {screen:.0} Hz");
        (label, format!("It can do {best:.0} Hz. Change it in the display settings."))
    })
}

impl TunePanel {
    pub fn new(desk: Entity<Desk>, cx: &mut Context<Self>) -> Self {
        let scroll = ScrollHandle::new();
        let session = room::session(cx);
        cx.observe(&session, |_, _, cx| cx.notify()).detach();
        cx.observe(&desk, |_, _, cx| cx.notify()).detach();
        let clock = cx.spawn(async move |panel, cx| {
            loop {
                cx.background_executor().timer(EVERY).await;
                if panel.update(cx, |_, cx| cx.notify()).is_err() {
                    return;
                }
            }
        });
        let tab = kept::word(TAB, cx);
        let known = TABS.iter().any(|(value, _)| *value == tab);
        let no_motion = motion_missing();
        let gets = no_motion && !on_phone() && !desk.read(cx).playing.away;
        Self {
            desk,
            session,
            no_motion,
            setup: gets.then(|| watch(SetupNow, cx)),
            focus: cx.focus_handle(),
            back: cx.focus_handle(),
            glide: Glide::new(scroll.clone(), Axis::Vertical),
            scroll,
            tab: if known { tab } else { TABS[0].0.into() },
            page: Page::Main,
            skips: Skips::default(),
            _clock: clock,
        }
    }

    fn turn(&mut self, page: Page, window: &mut Window, cx: &mut Context<Self>) {
        self.page = page;
        self.skips = Skips::default();
        self.scroll.set_offset(gpui::point(gpui::px(0.), gpui::px(0.)));
        if page == Page::Main { &self.focus } else { &self.back }.focus(window, cx);
        cx.notify();
    }

    fn turns(&self, page: Page, cx: &mut Context<Self>) -> impl Fn(&mut Window, &mut App) + 'static {
        let panel = cx.weak_entity();
        move |window, cx| {
            panel.update(cx, |panel, cx| panel.turn(page, window, cx)).ok();
        }
    }

    fn saves(&self, key: &'static str) -> impl Fn(&str, &mut Window, &mut App) + 'static {
        let desk = self.desk.clone();
        move |value, _, cx| desk.update(cx, |desk, cx| desk.save(key, value, cx))
    }

    fn flips(&self, key: &'static str, on: bool) -> impl Fn(&mut Window, &mut App) + 'static {
        let desk = self.desk.clone();
        move |_, cx| desk.update(cx, |desk, cx| desk.save(key, (!on).to_string(), cx))
    }

    fn owns(&self, change: impl Fn(&mut Own) + 'static) -> impl Fn(&mut Window, &mut App) + 'static {
        let desk = self.desk.clone();
        move |_, cx| desk.update(cx, |desk, cx| desk.own(&change, cx))
    }

    fn here(&self, key: &'static str) -> impl Fn(&str, &mut Window, &mut App) + 'static {
        let desk = self.desk.clone();
        move |value, _, cx| desk.update(cx, |desk, cx| desk.device(key, value, cx))
    }

    fn sharper(&self, tune: &Tune, cx: &mut Context<Self>) -> Div {
        let desk = self.desk.read(cx);
        let off = desk.cannot.sharper.clone();
        let differs = desk.own.sharper_differs(&desk.prefs(cx), |key| kept::word(key, cx));
        let on = tune.sharpens();
        let default = self.desk.clone();
        let (as_default, mode) = (tune.sharper, tune.mode.clone());
        let (level, moded) = (tune.sharper_here.clone(), desk.own.mode.is_some());
        let running = desk.facts.sharper.clone();
        let about = if on && !running.is_empty() { running } else { "Clearer lines, with Anime4K.".into() };
        let kept = always(&tune.sharper_here, &about, "Sharper");
        div()
            .child(
                switch("sharper", "Sharper picture", on)
                    .under(about)
                    .off(off.clone().or(kept))
                    .does(self.owns(move |own| own.sharper = Some(!on))),
            )
            .child(
                go("sharper-options", "Sharper options", sharper_words(&tune.sharper_here, &tune.mode))
                    .off(off.map(|_| SharedString::default()))
                    .does(self.turns(Page::Sharper, cx)),
            )
            .when(differs, |all| {
                all.child(plain("sharper-default", "Save as my default", Some("save")).does(move |_, cx| {
                    default.update(cx, |desk, cx| {
                        if shares() {
                            desk.save("playback.anime4k", as_default.to_string(), cx);
                            desk.save("playback.anime4k_mode", mode.clone(), cx);
                        } else {
                            desk.device(SHARPER_HERE, kept_level(as_default, &level, moded), cx);
                            desk.device(MODE_HERE, &mode, cx);
                        }
                        desk.own(|own| (own.sharper, own.mode) = (None, None), cx);
                    });
                }))
            })
    }

    fn sharper_options(&self, tune: &Tune, look: &Look, cx: &mut Context<Self>) -> Div {
        let light = tune.sharper_here == "light" || self.desk.read(cx).facts.sharper.contains("light");
        let never = tune.sharper_here == "off";
        let chosen = mode_key(&tune.mode);
        let rows = MODES.map(|(value, name, about)| {
            pick(("mode", value.len() * 10 + usize::from(value.as_bytes()[0])), name, chosen == value)
                .under(about)
                .off(never.then(SharedString::default))
                .does(self.owns(move |own| (own.sharper, own.mode) = (Some(true), Some(value.into()))))
        });
        div()
            .child(
                segments(
                    "sharper-here",
                    concat!("On ", here!()),
                    pairs(HERE),
                    tune.sharper_here.clone(),
                    self.here(SHARPER_HERE),
                )
                .under(hint(&HERE, &tune.sharper_here)),
            )
            .child(line(look))
            .child(heading("Mode", EPISODE, look))
            .when(light, |all| all.child(note("Modes need Balanced or Full.", look)))
            .when(never, |all| all.child(note(concat!("Sharper is off on ", here!(), "."), look)))
            .children(rows)
    }

    fn smooth_options(&self, tune: &Tune, look: &Look, cx: &mut Context<Self>) -> Div {
        let desk = self.desk.read(cx);
        let still = desk.cannot.smooth.clone().map(|_| SharedString::default());
        let facts = desk.facts.clone();
        let held = tune.held;
        let rates = match facts.rates.is_empty() {
            true => RATES.map(|(value, label)| (value.into(), label.into())).to_vec(),
            false => facts.rates.clone(),
        };
        let listed = facts.rate.is_empty() || rates.iter().any(|(value, _)| *value == tune.rate);
        let picked = if listed { tune.rate.clone() } else { facts.rate.to_string() };
        let rate = self.desk.clone();
        let both = tune.sharpens() && tune.smooths();
        div()
            .child(
                segments(
                    "smooth-here",
                    concat!("On ", here!()),
                    pairs(SMOOTH_ON),
                    &tune.smooth_here,
                    self.here(SMOOTH_HERE),
                )
                .under(hint(&SMOOTH_ON, &tune.smooth_here))
                .off(still.clone()),
            )
            .child(
                segments("rate", "Frame rate", rates, picked, move |value, _, cx| {
                    let value = value.to_string();
                    rate.update(cx, |desk, cx| desk.own(|own| own.rate = Some(value), cx));
                })
                .under(facts.rate_hint.clone())
                .off(still.clone()),
            )
            .child(
                switch("held", "Smooth held drawings", held)
                    .under("Smooths characters too, not just the camera. Fast moves can look blurry.")
                    .off(still)
                    .does(self.owns(move |own| own.held = Some(!held))),
            )
            .child(line(look))
            .when(both, |all| {
                let words =
                    format!("Anime4K ({}) sharpens the added frames too. That is a lot of work.", mode_key(&tune.mode));
                all.child(note(words, look))
            })
            .children(rate_facts(facts.fps, facts.screen).map(|facts| note(facts, look)))
            .child(note(CREDIT, look))
    }

    fn install_motion(&self, cx: &mut Context<Self>) {
        let panel = cx.weak_entity();
        Change::new(|yoru| yoru.install(MOTION))
            .in_line("setup")
            .failing("The download didn't start")
            .then(move |_, cx| {
                panel
                    .update(cx, |panel, cx| {
                        if let Some(setup) = &panel.setup {
                            setup.again(cx);
                        }
                    })
                    .ok();
            })
            .send(cx);
    }

    fn get_motion(&mut self, cx: &mut Context<Self>) -> Option<Line> {
        let setup = self.setup.as_ref().filter(|_| self.no_motion)?.data(cx)?;
        let part = setup.progress.iter().find(|part| part.component == MOTION);
        let known = setup.components.iter().find(|part| part.name == MOTION)?;
        if (known.present || part.is_some_and(|part| part.stage == InstallStage::Done)) && !motion_missing() {
            self.no_motion = false;
            return None;
        }
        if !known.manual.is_empty() {
            let words = known.manual.clone();
            return Some(plain("get-motion", GET_MOTION, Some("download")).off(Some(words.into())));
        }
        let Getting { label, under, runs } = getting(GET_MOTION, known.size.trim(), part);
        let sign = if runs { "loader-circle" } else { "download" };
        let panel = cx.weak_entity();
        let line = plain("get-motion", label, Some(sign)).under(under).does(move |_, cx| {
            panel.update(cx, |panel, cx| panel.install_motion(cx)).ok();
        });
        Some(if runs { line.off(Some(SharedString::default())) } else { line })
    }

    fn start_motion(&self, tune: &Tune, cx: &mut Context<Self>) -> Option<Line> {
        let desk = self.desk.clone();
        let stuck = self.desk.read(cx).facts.smooth_stopped && forced(&tune.smooth_here) == Some(true);
        let waits = tune.smooths() && !self.no_motion && (stuck || self.motion_waits(cx));
        waits.then(|| {
            plain("start-motion", "Open this episode again", Some("refresh-cw"))
                .under("Smooth motion starts then. You stay at the same place.")
                .does(move |_, cx| desk.update(cx, |desk, cx| desk.asked(Do::Reopen, cx)))
        })
    }

    fn motion_waits(&self, cx: &App) -> bool {
        self.desk.read(cx).facts.smooth.ends_with("is missing")
    }

    fn smooth(&mut self, tune: &Tune, cx: &mut Context<Self>) -> Div {
        let get = self.get_motion(cx);
        let start = self.start_motion(tune, cx);
        let waits = self.motion_waits(cx);
        let desk = self.desk.read(cx);
        let facts = &desk.facts;
        let never =
            self.no_motion && get.is_none() && !self.setup.as_ref().is_some_and(|setup| setup.data(cx).is_none());
        let on = tune.smooths() && !never;
        let held_back = held_back(facts.screen, facts.best_screen).filter(|_| on);
        let differs = desk.own.smooth_differs(&desk.prefs(cx), |key| kept::word(key, cx)) && !never;
        let about: SharedString = match on {
            _ if self.no_motion && desk.playing.away && !cfg!(target_os = "android") => MOTION_ELSEWHERE.into(),
            _ if self.no_motion => NO_MOTION.into(),
            true if waits => MOTION_READY.into(),
            true if facts.smooth_stopped => STOPPED.into(),
            true if !facts.smooth.is_empty() => facts.smooth.clone(),
            _ => concat!("More frames, made on ", here!(), ".").into(),
        };
        let off = desk.cannot.smooth.clone().or_else(|| never.then(|| about.clone()));
        let kept = always(&tune.smooth_here, &about, "Smooth");
        let default = self.desk.clone();
        let saved = (tune.smooth, tune.rate.clone(), tune.held);
        div()
            .child(
                switch("smooth", "Smooth motion", on)
                    .under(about)
                    .off(off.clone().or(kept))
                    .does(self.owns(move |own| own.smooth = Some(!on))),
            )
            .children(get)
            .children(start)
            .child(
                go("smooth-options", "Smooth options", smooth_words(&tune.smooth_here))
                    .off(off.map(|_| SharedString::default()))
                    .does(self.turns(Page::Smooth, cx)),
            )
            .children(held_back.map(|(label, words)| {
                let line = plain("screen-rate", label, Some("monitor")).under(words);
                match DISPLAY_SETTINGS {
                    Some(settings) => line.does(move |_, cx| cx.open_url(settings)),
                    None => line,
                }
            }))
            .when(differs, |all| {
                all.child(plain("smooth-default", "Save as my default", Some("save")).does(move |_, cx| {
                    let (on, rate, held) = saved.clone();
                    default.update(cx, |desk, cx| {
                        if shares() {
                            desk.save("playback.smooth", on.to_string(), cx);
                            desk.save("playback.smooth_rate", rate, cx);
                            desk.save("playback.smooth_held", held.to_string(), cx);
                        } else {
                            desk.device(SMOOTH_HERE, if on { "on" } else { "auto" }, cx);
                            desk.device(RATE_HERE, &rate, cx);
                            desk.device(HELD_HERE, if held { "true" } else { "false" }, cx);
                        }
                        desk.own(|own| (own.smooth, own.rate, own.held) = (None, None, None), cx);
                    });
                }))
            })
    }

    fn picture(&mut self, tune: &Tune, look: &Look, cx: &mut Context<Self>) -> Div {
        let smooth = self.smooth(tune, cx);
        let desk = self.desk.read(cx);
        let (soften, fill, saved) = (tune.soften, tune.fill, desk.playing.saved);
        let copy = match desk.playing.step.as_str() {
            "" => SAVED_COPY.to_string(),
            step => saved_copy(step),
        };
        let (no_soften, no_fill, away) = (desk.cannot.soften.clone(), desk.cannot.fill.clone(), desk.playing.away);
        div()
            .when(away && saved, |all| {
                all.child(heading("Quality", PC, look)).child(note(copy, look)).child(line(look))
            })
            .when(away && !saved, |all| {
                all.child(heading("Quality", PC, look))
                    .child(div().px(u(12.)).child(
                        segments("quality", "Quality", QUALITIES, tune.quality.clone(), self.here(QUALITY)).bare(),
                    ))
                    .child(note(
                        "Auto changes nothing at home. Away from home, it lowers a connection that can't keep up.",
                        look,
                    ))
                    .child(line(look))
            })
            .child(self.sharper(tune, cx))
            .child(line(look))
            .child(smooth)
            .child(line(look))
            .child(
                switch("soften", "Soften flashing", soften)
                    .under("Dims sudden bright flashes. Not a guarantee against photosensitive epilepsy.")
                    .off(no_soften)
                    .does(self.flips("playback.soften_flashing", soften)),
            )
            .child(
                switch("fill", "Fill the screen", fill)
                    .under("This episode. Cuts off at most 12% of the picture.")
                    .off(no_fill)
                    .does(self.owns(move |own| own.fill = !fill)),
            )
    }

    fn sound(&self, tune: &Tune, look: &Look, cx: &mut Context<Self>) -> Div {
        let off = self.desk.read(cx).cannot.sound.clone();
        let flip = |id: &'static str, label: &'static str, under: &'static str, key: &'static str, on: bool| {
            switch(id, label, on).under(under).off(off.clone()).does(self.flips(key, on))
        };
        div()
            .child(
                segments("voice", "Voice boost", LEVELS, tune.voice.clone(), self.saves("playback.voice"))
                    .under("Clearer dialogue")
                    .off(off.clone()),
            )
            .child(
                segments("boost", "Volume boost", LEVELS, tune.boost.clone(), self.saves("playback.boost"))
                    .under("Louder overall")
                    .off(off.clone()),
            )
            .child(flip("night", "Night mode", "Evens out loud and quiet", "playback.night", tune.night))
            .child(flip(
                "headphones",
                "Headphones",
                "Softer stereo for headphones",
                "playback.headphones",
                tune.headphones,
            ))
            .child(flip("mono", "Mono", "Both sides in both ears", "playback.mono", tune.mono))
            .child(note("Counts for everything you watch.", look))
    }

    fn playback(&self, look: &Look, cx: &mut Context<Self>) -> Div {
        let desk = self.desk.read(cx);
        let session = self.session.read(cx);
        let (inside, guest) = (session.inside(), session.inside() && !session.hosting());
        let prefs = desk.prefs(cx);
        let reach = |key: &str| if prefs.overridden(key) { SHOW } else { "" };
        let speed_off = if inside { Some(NORMAL_SPEED.into()) } else { desk.cannot.speed.clone() };
        let speed = if inside { 1. } else { desk.speed };
        let speeds = SPEEDS.map(|speed| (speed.to_string(), format!("{speed}×")));
        let set_speed = self.desk.clone();
        let mode = |key: &str| Mode::read(prefs.word(key)).word();
        let modes = Mode::ALL.map(|mode| (mode.word(), mode.label()));
        let (filler, next, auto) =
            (prefs.on("playback.skip_filler"), prefs.on("playback.autonext"), prefs.on("playback.autoplay"));
        let host = guest.then(|| SharedString::from(HOST_DECIDES));
        let found = desk.skips().and_then(|skips| skips.data(cx));
        let (choice, edge) = (Choice::read(&prefs), desk.playing.first_or_last);
        let why = |part: Part| choice.why(part, edge, guest, found.as_deref()).unwrap_or_default();
        div()
            .child(
                segments("speed", "Speed", speeds, speed.to_string(), move |value, _, cx| {
                    let Ok(speed) = value.parse() else { return };
                    set_speed.update(cx, |desk, cx| desk.set_speed(speed, cx));
                })
                .under(PC)
                .off(speed_off),
            )
            .child(go("sleep", "Sleep timer", desk.sleep.words(now_millis())).does(self.turns(Page::Sleep, cx)))
            .child(line(look))
            .child(heading("Skipping", SHOW, look))
            .child(
                segments(
                    "openings",
                    "Openings",
                    modes,
                    mode("playback.autoskip_op"),
                    self.saves("playback.autoskip_op"),
                )
                .under(why(Part::Opening)),
            )
            .child(
                segments("endings", "Endings", modes, mode("playback.autoskip_ed"), self.saves("playback.autoskip_ed"))
                    .under(why(Part::Ending)),
            )
            .child(note(SKIP_HINT, look))
            .child(switch("filler", "Skip filler episodes", filler).does(self.flips("playback.skip_filler", filler)))
            .child(go("skip-times", "Skip times", "").under(EPISODE).does(self.turns(Page::Skips, cx)))
            .child(line(look))
            .child(
                switch("autonext", "Play next by itself", next)
                    .under(host.unwrap_or_else(|| reach("playback.autonext").into()))
                    .does(self.flips("playback.autonext", next)),
            )
            .child(
                switch("autoplay", "Start playing when opened", auto)
                    .under(reach("playback.autoplay"))
                    .does(self.flips("playback.autoplay", auto)),
            )
    }

    fn sleep(&self, look: &Look, cx: &mut Context<Self>) -> Div {
        let (sleep, now) = (self.desk.read(cx).sleep, now_millis());
        let all = std::iter::once((Sleep::Off, "Off".to_string()))
            .chain(Sleep::MINUTES.map(|minutes| (Sleep::after(minutes, now), format!("{minutes} minutes"))))
            .chain([(Sleep::EndOfEpisode, "End of this episode".to_string())]);
        let rows = all.enumerate().map(|(at, (to, words))| {
            let chosen = match (sleep, to) {
                (Sleep::At { minutes, .. }, Sleep::At { minutes: other, .. }) => minutes == other,
                (Sleep::Fired, Sleep::Off) => true,
                (now, to) => now == to,
            };
            let desk = self.desk.clone();
            pick(("sleep", at), words, chosen).does(move |_, cx| desk.update(cx, |desk, cx| desk.set_sleep(to, cx)))
        });
        div().children(sleep.note(now).map(|words| note(words, look))).children(rows)
    }
}

impl Render for TunePanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = look::of(cx).clone();
        let tune = self.desk.read(cx).tune(cx);
        let top = match self.page {
            Page::Main => {
                let panel = cx.weak_entity();
                let tabs = segments("settings", "Settings", TABS, self.tab.clone(), move |value, _, cx| {
                    let value = value.to_string();
                    kept::keep(TAB, &value, cx);
                    panel
                        .update(cx, |panel, cx| {
                            panel.tab = value;
                            panel.scroll.set_offset(gpui::point(gpui::px(0.), gpui::px(0.)));
                            cx.notify();
                        })
                        .ok();
                });
                div().p(u(8.)).child(tabs.bare())
            }
            page => {
                let back = self.turns(Page::Main, cx);
                let title = match page {
                    Page::Sharper => "Sharper picture",
                    Page::Smooth => "Smooth motion",
                    Page::Sleep => "Sleep timer",
                    _ => "Skip times",
                };
                div()
                    .flex()
                    .items_center()
                    .gap(u(8.))
                    .p(u(8.))
                    .child(
                        button("panel-back", "Back")
                            .plain()
                            .icon("arrow-left")
                            .focus(&self.back)
                            .on_click(move |_, window, cx| back(window, cx)),
                    )
                    .child(div().strong_words().child(title))
            }
        };
        let desk = self.desk.clone();
        let content = match (self.page, self.tab.as_str()) {
            (Page::Sharper, _) => self.sharper_options(&tune, &look, cx),
            (Page::Smooth, _) => self.smooth_options(&tune, &look, cx),
            (Page::Sleep, _) => self.sleep(&look, cx),
            (Page::Skips, _) => div().child(self.skips.view(&desk, &look, |panel: &mut Self| &mut panel.skips, cx)),
            (_, "sound") => self.sound(&tune, &look, cx),
            (_, "playback") => self.playback(&look, cx),
            _ => self.picture(&tune, &look, cx),
        };
        div()
            .track_focus(&self.focus)
            .flex()
            .flex_col()
            .min_h_0()
            .child(top.flex_none().border_b_1().border_color(look.line))
            .child(
                div()
                    .relative()
                    .flex()
                    .flex_col()
                    .min_h_0()
                    .child(
                        div()
                            .id("tune")
                            .min_h_0()
                            .overflow_y_scroll()
                            .restrict_scroll_to_axis()
                            .track_scroll(&self.scroll)
                            .p(u(8.))
                            .child(content),
                    )
                    .child(self.glide.wheel()),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saving_the_default_keeps_the_level_a_mode_needs() {
        assert_eq!((kept_level(true, "full", true), kept_level(true, "balanced", false)), ("full", "balanced"));
        assert_eq!((kept_level(true, "auto", true), kept_level(true, "light", true)), ("balanced", "balanced"));
        assert_eq!((kept_level(true, "auto", false), kept_level(false, "full", true)), ("light", "auto"));
    }

    #[test]
    fn a_choice_for_this_device_says_why_the_switch_rests() {
        let running = SharedString::from("On · 120 fps");
        assert_eq!(always("auto", &running, "Smooth"), None);
        let on = always("on", &running, "Smooth").unwrap();
        assert!(on.starts_with("On · 120 fps. Always on for "), "{on}");
        let off = always("off", &running, "Smooth").unwrap();
        assert!(off.starts_with("Always off for ") && off.ends_with("Change it in Smooth options."), "{off}");
    }

    #[test]
    fn the_button_says_how_far_the_download_is_and_why_it_failed() {
        let part =
            |stage, error: &str| Install { stage, bytes: 30, total: 120, error: error.into(), ..Install::default() };
        let getting = |size: &str, part: Option<&Install>| getting(GET_MOTION, size, part);
        let fresh = getting("30 MB", None);
        assert_eq!((fresh.label.as_str(), fresh.runs), ("Get smooth motion (30 MB)", false));
        let going = getting("30 MB", Some(&part(InstallStage::Downloading, "")));
        assert_eq!((going.label.as_str(), going.runs), ("Downloading 25%", true));
        let failed = getting("", Some(&part(InstallStage::Failed, "No internet")));
        assert_eq!((failed.label.as_str(), failed.under.as_str(), failed.runs), ("Try again", "No internet", false));
        assert_eq!(getting("", Some(&part(InstallStage::Done, ""))).label, "Get smooth motion");
    }

    #[test]
    fn modes_read_todays_and_plain_words() {
        let names = [("A", "A · Restore"), ("C+A", "C+A · Denoise then restore"), ("b+b", "B+B · Soft restore twice")];
        for (saved, name) in names {
            assert_eq!(mode_name(saved), name);
        }
        assert_eq!(mode_name("?"), "A · Restore");
    }

    #[test]
    fn the_options_row_says_what_this_pc_does() {
        assert_eq!(sharper_words("auto", "C"), "C · Denoise only");
        assert_eq!(sharper_words("full", "a+a"), "Full · A+A");
        assert_eq!(sharper_words("light", "A"), "Light");
        let off = concat!("Off on ", here!());
        assert_eq!((sharper_words("off", "A").as_str(), smooth_words("off")), (off, off));
        assert_eq!((smooth_words("auto"), smooth_words("on")), ("Auto", concat!("Always on ", here!())));
    }

    #[test]
    fn a_screen_below_its_best_is_told() {
        let told = held_back(60., 240.).unwrap();
        let words = "It can do 240 Hz. Change it in the display settings.";
        assert_eq!(told, ("Your screen is set to 60 Hz".into(), words.into()));
        assert!(
            [(240., 240.), (60., 60.), (60., 0.), (0., 240.), (120., 240.)]
                .iter()
                .all(|(a, b)| held_back(*a, *b).is_none())
        );
    }

    #[test]
    fn frame_rates_read_like_numbers() {
        assert_eq!(rate_facts(24000. / 1001., 240.).as_deref(), Some("Episode 23.976 fps · Screen 240 Hz"));
        assert_eq!(rate_facts(25., 0.).as_deref(), Some("Episode 25 fps"));
        assert_eq!(rate_facts(0., 0.), None);
    }
}
