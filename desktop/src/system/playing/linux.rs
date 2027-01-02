use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard, PoisonError};
use std::time::Instant;

use anyhow::{Context as _, Result};
use futures::StreamExt as _;
use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender};
use zbus::object_server::{InterfaceRef, SignalEmitter};
use zbus::{Connection, ObjectPath, OwnedObjectPath, Variant, fdo, interface};

use super::super::notify::file_link;
use super::super::surface::Lit;
use super::super::{Post, bus, identity};
use super::{Beat, JUMP, Now, Press, Progress};

const PLAYERS: &str = "org.mpris.MediaPlayer2";
const PATH: &str = "/org/mpris/MediaPlayer2";
const COVER: &str = "yoru-cover-";
const MICROS: f64 = 1e6;

static ONE_AT_A_TIME: LazyLock<futures::lock::Mutex<()>> = LazyLock::new(Default::default);

#[derive(Default)]
struct Playing {
    now: Option<Now>,
    beat: Option<(Beat, Instant)>,
    cover: Option<PathBuf>,
    track: u32,
}

type Shared = Arc<Mutex<Playing>>;

fn held(shared: &Shared) -> MutexGuard<'_, Playing> {
    shared.lock().unwrap_or_else(PoisonError::into_inner)
}

fn place_now((beat, at): (Beat, Instant)) -> f64 {
    let moved = if beat.playing { at.elapsed().as_secs_f64() * beat.speed } else { 0. };
    (beat.position + moved).min(beat.length)
}

fn micros(seconds: f64) -> i64 {
    (seconds * MICROS) as i64
}

impl Playing {
    fn position(&self) -> f64 {
        self.beat.map_or(0., place_now)
    }

    fn track(&self) -> OwnedObjectPath {
        ObjectPath::from_string_unchecked(format!("/app/yoru/episode/{}", self.track)).into()
    }

    fn words(&self) -> HashMap<&'static str, Variant<'static>> {
        let Some(now) = &self.now else { return HashMap::new() };
        let (title, artist) = now.lines();
        let mut words = HashMap::from([
            ("mpris:trackid", Variant::from(ObjectPath::from(self.track()))),
            ("xesam:title", Variant::from(title.to_string())),
        ]);
        if !artist.is_empty() {
            words.insert("xesam:artist", Variant::from(vec![artist.to_string()]));
        }
        if let Some((beat, _)) = self.beat.filter(|(beat, _)| beat.length > 0.) {
            words.insert("mpris:length", Variant::from(micros(beat.length)));
        }
        if let Some(cover) = self.cover.as_deref().and_then(file_link) {
            words.insert("mpris:artUrl", Variant::from(cover));
        }
        words
    }
}

struct Yoru;

#[interface(name = "org.mpris.MediaPlayer2")]
impl Yoru {
    fn raise(&self) {}

    fn quit(&self) {}

    #[zbus(property)]
    fn can_quit(&self) -> bool {
        false
    }

    #[zbus(property)]
    fn can_raise(&self) -> bool {
        false
    }

    #[zbus(property)]
    fn has_track_list(&self) -> bool {
        false
    }

    #[zbus(property)]
    fn identity(&self) -> &str {
        identity::NAME
    }

    #[zbus(property)]
    fn desktop_entry(&self) -> &str {
        identity::APP
    }

    #[zbus(property)]
    fn supported_uri_schemes(&self) -> Vec<String> {
        Vec::new()
    }

    #[zbus(property)]
    fn supported_mime_types(&self) -> Vec<String> {
        Vec::new()
    }
}

struct Keys {
    shared: Shared,
    post: Post<Press>,
}

#[interface(name = "org.mpris.MediaPlayer2.Player")]
impl Keys {
    fn next(&self) {
        self.post.send(Press::Next);
    }

    fn previous(&self) {
        self.post.send(Press::Previous);
    }

    fn pause(&self) {
        self.post.send(Press::Pause);
    }

    fn play_pause(&self) {
        let playing = held(&self.shared).beat.is_some_and(|(beat, _)| beat.playing);
        self.post.send(if playing { Press::Pause } else { Press::Play });
    }

    fn stop(&self) {
        self.post.send(Press::Stop);
    }

    fn play(&self) {
        self.post.send(Press::Play);
    }

    fn seek(&self, by: i64) {
        let playing = held(&self.shared);
        let to = playing.position() + by as f64 / MICROS;
        let past = playing.beat.is_some_and(|(beat, _)| beat.length > 0. && to > beat.length);
        let next = playing.now.as_ref().is_some_and(|now| now.next);
        drop(playing);
        match (past, next) {
            (false, _) => self.post.send(Press::Seek(to.max(0.))),
            (true, true) => self.post.send(Press::Next),
            (true, false) => false,
        };
    }

    fn set_position(&self, track: OwnedObjectPath, to: i64) {
        let playing = held(&self.shared);
        let to = to as f64 / MICROS;
        let known = playing.track() == track && playing.beat.is_some_and(|(beat, _)| (0. ..=beat.length).contains(&to));
        drop(playing);
        if known {
            self.post.send(Press::Seek(to));
        }
    }

    fn open_uri(&self, _uri: &str) -> fdo::Result<()> {
        Err(fdo::Error::NotSupported("Yoru opens its own episodes".into()))
    }

    #[zbus(signal)]
    async fn seeked(emitter: &SignalEmitter<'_>, position: i64) -> zbus::Result<()>;

    #[zbus(property)]
    fn playback_status(&self) -> &str {
        match held(&self.shared).beat {
            Some((beat, _)) if beat.playing => "Playing",
            Some(_) => "Paused",
            None => "Stopped",
        }
    }

    #[zbus(property)]
    fn metadata(&self) -> HashMap<&'static str, Variant<'static>> {
        held(&self.shared).words()
    }

    #[zbus(property)]
    fn rate(&self) -> f64 {
        held(&self.shared).beat.map_or(1., |(beat, _)| beat.speed)
    }

    #[zbus(property)]
    fn minimum_rate(&self) -> f64 {
        self.rate()
    }

    #[zbus(property)]
    fn maximum_rate(&self) -> f64 {
        self.rate()
    }

    #[zbus(property)]
    fn volume(&self) -> f64 {
        1.
    }

    #[zbus(property(emits_changed_signal = "false"))]
    fn position(&self) -> i64 {
        micros(held(&self.shared).position())
    }

    #[zbus(property)]
    fn can_go_next(&self) -> bool {
        held(&self.shared).now.as_ref().is_some_and(|now| now.next)
    }

    #[zbus(property)]
    fn can_go_previous(&self) -> bool {
        held(&self.shared).now.as_ref().is_some_and(|now| now.previous)
    }

    #[zbus(property)]
    fn can_play(&self) -> bool {
        true
    }

    #[zbus(property)]
    fn can_pause(&self) -> bool {
        true
    }

    #[zbus(property)]
    fn can_seek(&self) -> bool {
        true
    }

    #[zbus(property)]
    fn can_control(&self) -> bool {
        true
    }
}

enum Order {
    Show(Box<Now>),
    Beat(Beat),
    Clear,
}

fn keep_cover(folder: &Path, track: u32, bytes: &[u8]) -> std::io::Result<PathBuf> {
    let kind = image::guess_format(bytes).ok().and_then(|kind| kind.extensions_str().first().copied()).unwrap_or("jpg");
    let path = folder.join(format!("{COVER}{}-{track}.{kind}", std::process::id()));
    std::fs::write(&path, bytes)?;
    Ok(path)
}

fn forget_cover(playing: &mut Playing) {
    if let Some(old) = playing.cover.take() {
        let _ = std::fs::remove_file(old);
    }
}

fn describe(playing: &mut Playing, now: Now, folder: &Path) {
    let before = playing.now.as_ref();
    let same_words = before.is_some_and(|old| old.lines() == now.lines());
    let same_cover = before.is_some_and(|old| old.cover == now.cover);
    if !same_words || !same_cover {
        playing.track = playing.track.wrapping_add(1);
    }
    if !same_cover {
        forget_cover(playing);
        let track = playing.track;
        playing.cover = now.picture().and_then(|bytes| keep_cover(folder, track, bytes).ok());
    }
    playing.now = Some(now);
}

async fn tell_all(keys: &InterfaceRef<Keys>) -> zbus::Result<()> {
    let (own, to) = (keys.get().await, keys.signal_emitter());
    own.metadata_changed(to).await?;
    own.playback_status_changed(to).await?;
    own.can_go_next_changed(to).await?;
    own.can_go_previous_changed(to).await
}

async fn tell_beat(keys: &InterfaceRef<Keys>, old: Option<(Beat, Instant)>, new: Beat) -> zbus::Result<()> {
    let (own, to) = (keys.get().await, keys.signal_emitter());
    let before = old.map(|(beat, _)| beat);
    if before.is_none_or(|before| before.playing != new.playing) {
        own.playback_status_changed(to).await?;
    }
    if before.is_none_or(|before| before.length != new.length) {
        own.metadata_changed(to).await?;
    }
    if before.is_none_or(|before| before.speed != new.speed) {
        own.rate_changed(to).await?;
        own.minimum_rate_changed(to).await?;
        own.maximum_rate_changed(to).await?;
    }
    if old.is_none_or(|old| (place_now(old) - new.position).abs() > JUMP) {
        Keys::seeked(to, micros(new.position)).await?;
    }
    Ok(())
}

async fn serve(bus: Connection, mut orders: UnboundedReceiver<Order>, post: Post<Press>) -> zbus::Result<()> {
    let shared = Shared::default();
    let folder = dirs::runtime_dir().unwrap_or_else(std::env::temp_dir);
    let objects = bus.object_server();
    let _turn = ONE_AT_A_TIME.lock().await;
    objects.at(PATH, Yoru).await?;
    objects.at(PATH, Keys { shared: shared.clone(), post }).await?;
    let keys = objects.interface::<_, Keys>(PATH).await?;
    let mut name = None;
    while let Some(order) = orders.next().await {
        let told = match order {
            Order::Show(now) => {
                describe(&mut held(&shared), *now, &folder);
                if name.is_none() {
                    name = Some(claim(&bus).await?);
                }
                tell_all(&keys).await
            }
            Order::Beat(beat) => {
                let old = held(&shared).beat.replace((beat, Instant::now()));
                tell_beat(&keys, old, beat).await
            }
            Order::Clear => {
                {
                    let mut playing = held(&shared);
                    forget_cover(&mut playing);
                    (playing.now, playing.beat) = (None, None);
                }
                let told = tell_all(&keys).await;
                match name.take() {
                    Some(name) => told.and(bus.release_name(name).await.map(|_| ())),
                    None => told,
                }
            }
        };
        if let Err(error) = told {
            eprintln!("media controls: {error}");
        }
    }
    drop(keys);
    objects.remove::<Keys, _>(PATH).await?;
    objects.remove::<Yoru, _>(PATH).await?;
    Ok(())
}

async fn claim(bus: &Connection) -> zbus::Result<String> {
    let name = format!("{PLAYERS}.{}", identity::APP);
    if bus.request_name(name.as_str()).await.is_ok() {
        return Ok(name);
    }
    let own = format!("{name}.instance{}", std::process::id());
    bus.request_name(own.as_str()).await.map(|()| own)
}

pub struct Controls {
    orders: UnboundedSender<Order>,
    now: Option<Now>,
    told: Option<(Beat, Instant)>,
}

impl Controls {
    pub fn new(_: isize, post: Post<Press>) -> Result<Self> {
        let orders = bus::worker("media controls", async move |bus, orders| serve(bus, orders, post).await)?;
        Ok(Self { orders, now: None, told: None })
    }

    fn tell(&self, order: Order) {
        let _ = self.orders.unbounded_send(order);
    }

    pub fn show(&mut self, now: &Now) -> Result<()> {
        if self.now.as_ref() != Some(now) {
            self.tell(Order::Show(Box::new(now.clone())));
            self.now = Some(now.clone());
        }
        Ok(())
    }

    pub fn beat(&mut self, beat: Beat) -> Result<()> {
        let beat = beat.sound();
        let old_news = self.told.is_some_and(|(told, at)| !beat.news_after(&told, at.elapsed()));
        if self.now.is_some() && !old_news {
            self.tell(Order::Beat(beat));
            self.told = Some((beat, Instant::now()));
        }
        Ok(())
    }

    pub fn clear(&mut self) {
        self.now = None;
        self.told = None;
        self.tell(Order::Clear);
    }
}

impl Drop for Controls {
    fn drop(&mut self) {
        self.clear();
    }
}

pub struct Taskbar {
    orders: UnboundedSender<Progress>,
    shown: Progress,
}

async fn show_progress(bus: &Connection, progress: Progress) -> zbus::Result<()> {
    let part = match progress {
        Progress::Going(part) | Progress::Paused(part) => Some(part),
        Progress::None | Progress::Unknown | Progress::Failed(_) => None,
    };
    let look = HashMap::from([
        ("progress", Variant::from(part.unwrap_or(0.))),
        ("progress-visible", Variant::from(part.is_some())),
    ]);
    let entry = format!("application://{}.desktop", identity::APP);
    let (path, place) = ("/com/canonical/unity/launcherentry/1", "com.canonical.Unity.LauncherEntry");
    bus.emit_signal(None::<&str>, path, place, "Update", &(entry, look)).await
}

impl Taskbar {
    pub fn new(_: isize) -> Result<Self> {
        let orders = bus::each("taskbar", async |bus, progress| show_progress(bus, progress).await)?;
        Ok(Self { orders, shown: Progress::None })
    }

    pub fn show(&mut self, progress: Progress) -> Result<()> {
        let progress = progress.rounded();
        if progress != self.shown {
            let _ = self.orders.unbounded_send(progress);
            self.shown = progress;
        }
        Ok(())
    }
}

impl Drop for Taskbar {
    fn drop(&mut self) {
        let _ = self.show(Progress::None);
    }
}

pub struct Awake {
    orders: UnboundedSender<bool>,
    held: bool,
    lit: Option<Lit>,
}

enum Hold {
    Screen(u32),
    Portal(OwnedObjectPath),
}

const SCREEN: (&str, &str) = ("org.freedesktop.ScreenSaver", "/org/freedesktop/ScreenSaver");
const PORTAL: (&str, &str) = ("org.freedesktop.portal.Desktop", "/org/freedesktop/portal/desktop");
const SUSPEND_AND_IDLE: u32 = 4 | 8;

async fn hold(bus: &Connection, reason: &str) -> zbus::Result<Hold> {
    let (place, path) = SCREEN;
    let words = (identity::NAME, reason);
    if let Ok(answer) = bus.call_method(Some(place), path, Some(place), "Inhibit", &words).await {
        return answer.body().deserialize().map(Hold::Screen);
    }
    let (place, path) = PORTAL;
    let options = HashMap::from([("reason", Variant::from(reason))]);
    let words = ("", SUSPEND_AND_IDLE, options);
    let kind = "org.freedesktop.portal.Inhibit";
    bus.call_method(Some(place), path, Some(kind), "Inhibit", &words).await?.body().deserialize().map(Hold::Portal)
}

async fn release(bus: &Connection, held: Hold) -> zbus::Result<()> {
    match held {
        Hold::Screen(number) => {
            let (place, path) = SCREEN;
            bus.call_method(Some(place), path, Some(place), "UnInhibit", &(number,)).await?;
        }
        Hold::Portal(request) => {
            let kind = "org.freedesktop.portal.Request";
            bus.call_method(Some(PORTAL.0), &request, Some(kind), "Close", &()).await?;
        }
    }
    Ok(())
}

impl Awake {
    pub fn new(reason: &str) -> Result<Self> {
        let reason = reason.to_string();
        let orders = bus::worker("staying awake", async move |bus, mut orders: UnboundedReceiver<bool>| {
            let mut held = None;
            while let Some(on) = orders.next().await {
                let done = match (on, held.take()) {
                    (true, None) => hold(&bus, &reason).await.map(|now| held = Some(now)),
                    (false, Some(old)) => release(&bus, old).await,
                    (_, same) => {
                        held = same;
                        Ok(())
                    }
                };
                if let Err(error) = done {
                    eprintln!("staying awake: {error}");
                }
            }
            Ok(())
        })?;
        Ok(Self { orders, held: false, lit: None })
    }

    pub fn over(&mut self, window: &gpui::Window) {
        if let Some(mut old) = self.lit.take() {
            old.hold(false);
        }
        self.lit = Lit::over(window);
        if let Some(lit) = &mut self.lit {
            lit.hold(self.held);
        }
    }

    pub fn hold(&mut self, on: bool) -> Result<()> {
        if on != self.held {
            self.held = on;
            if let Some(lit) = &mut self.lit {
                lit.hold(on);
            }
            self.orders.unbounded_send(on).context("no session bus")?;
        }
        Ok(())
    }
}

impl Drop for Awake {
    fn drop(&mut self) {
        let _ = self.hold(false);
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use zbus::{OwnedVariant, Proxy};

    use super::super::super::post;
    use super::*;

    const SOON: Duration = Duration::from_secs(5);

    fn until(mut done: impl FnMut() -> bool) {
        let begun = Instant::now();
        while !done() {
            assert!(begun.elapsed() < SOON, "too late");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn the_desktop_sees_and_steers_what_plays() {
        let Some(desk) = bus::for_tests("app.yoru.TestKeys") else { return };
        let (post, mut presses) = post();
        let mut controls = Controls::new(0, post).unwrap();
        let png: Arc<[u8]> = b"\x89PNG\r\n\x1a\n"[..].into();
        let now =
            Now { episode: "The Day".into(), show: "Frieren".into(), cover: Some(png), next: true, ..Now::default() };
        controls.show(&now).unwrap();
        controls.beat(Beat { playing: true, position: 60., length: 1440., speed: 1. }).unwrap();

        let name = "org.mpris.MediaPlayer2.app.yoru.Yoru";
        let listed = || {
            let names =
                zbus::block_on(async { fdo::DBusProxy::new(&desk).await?.list_names().await.map_err(Into::into) });
            let names: zbus::Result<Vec<_>> = names;
            names.unwrap().iter().any(|listed| listed.as_str() == name)
        };
        until(listed);
        let player = zbus::block_on(Proxy::new(&desk, name, PATH, "org.mpris.MediaPlayer2.Player")).unwrap();
        let state = || zbus::block_on(player.get_property::<String>("PlaybackStatus")).unwrap();
        until(|| state() == "Playing");
        let read = || -> HashMap<String, OwnedVariant> { zbus::block_on(player.get_property("Metadata")).unwrap() };
        until(|| read().contains_key("mpris:length"));
        let words = read();
        assert_eq!(<&str>::try_from(&words["xesam:title"]).unwrap(), "The Day");
        assert_eq!(i64::try_from(&words["mpris:length"]).unwrap(), 1_440_000_000);
        let cover = <&str>::try_from(&words["mpris:artUrl"]).unwrap().strip_prefix("file://").unwrap().to_string();
        assert!(Path::new(&cover).is_file(), "{cover}");
        assert!(zbus::block_on(player.get_property::<bool>("CanGoNext")).unwrap());
        assert!(!zbus::block_on(player.get_property::<bool>("CanGoPrevious")).unwrap());
        assert!(zbus::block_on(player.get_property::<i64>("Position")).unwrap() >= 60_000_000);

        let press = |method: &str| zbus::block_on(player.call_method(method, &())).unwrap();
        press("PlayPause");
        assert_eq!(zbus::block_on(presses.next()), Some(Press::Pause));
        press("Next");
        assert_eq!(zbus::block_on(presses.next()), Some(Press::Next));
        let track = OwnedObjectPath::try_from(words["mpris:trackid"].try_clone().unwrap()).unwrap();
        zbus::block_on(player.call_method("SetPosition", &(track, 90_000_000i64))).unwrap();
        assert_eq!(zbus::block_on(presses.next()), Some(Press::Seek(90.)));
        zbus::block_on(player.call_method("Seek", &(-600_000_000i64,))).unwrap();
        assert_eq!(zbus::block_on(presses.next()), Some(Press::Seek(0.)));

        controls.beat(Beat { playing: false, position: 61., length: 1440., speed: 1. }).unwrap();
        until(|| state() == "Paused");
        drop(controls);
        until(|| !listed());
        assert!(!Path::new(&cover).exists());
    }

    struct Screen(std::sync::mpsc::Sender<Option<u32>>);

    #[interface(name = "org.freedesktop.ScreenSaver")]
    impl Screen {
        fn inhibit(&self, _app: &str, _why: &str) -> u32 {
            self.0.send(Some(5)).unwrap();
            5
        }

        fn un_inhibit(&self, number: u32) {
            assert_eq!(number, 5);
            self.0.send(None).unwrap();
        }
    }

    #[test]
    fn the_screen_stays_on_only_while_it_plays() {
        let Some(desk) = bus::for_tests(SCREEN.0) else { return };
        let (tell, told) = std::sync::mpsc::channel();
        zbus::block_on(desk.object_server().at(SCREEN.1, Screen(tell))).unwrap();
        let mut awake = Awake::new("Playing an episode").unwrap();
        awake.hold(true).unwrap();
        awake.hold(true).unwrap();
        assert_eq!(told.recv_timeout(SOON).unwrap(), Some(5));
        awake.hold(false).unwrap();
        assert_eq!(told.recv_timeout(SOON).unwrap(), None);
        awake.hold(true).unwrap();
        assert_eq!(told.recv_timeout(SOON).unwrap(), Some(5));
        drop(awake);
        assert_eq!(told.recv_timeout(SOON).unwrap(), None);
    }
}
