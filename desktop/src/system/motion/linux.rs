use std::collections::HashMap;
use std::ffi::CStr;
use std::io;
use std::sync::mpsc::sync_channel;
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use futures::StreamExt as _;
use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender};
use futures::future::{Either, select};
use zbus::{Connection, OwnedVariant, Proxy};

use super::super::{News, bus, post};
use super::Comfort;

const PLACE: &str = "org.freedesktop.portal.Desktop";
const PATH: &str = "/org/freedesktop/portal/desktop";
const SETTINGS: &str = "org.freedesktop.portal.Settings";
const LOOK: &str = "org.freedesktop.appearance";
const GNOME: &str = "org.gnome.desktop.interface";
const GNOME_EASE: &str = "org.gnome.desktop.a11y.interface";
const KDE: &str = "org.kde.kdeglobals.KDE";
const FIRST_LOOK: Duration = Duration::from_millis(500);
const TEXT: (f32, f32) = (0.5, 3.);

static LATEST: Mutex<Option<Comfort>> = Mutex::new(None);

type Settings = HashMap<String, HashMap<String, OwnedVariant>>;

pub struct Follower {
    _stay: UnboundedSender<()>,
}

pub fn minimised(_: isize) -> bool {
    false
}

fn keep(comfort: Comfort) {
    *LATEST.lock().unwrap_or_else(PoisonError::into_inner) = Some(comfort);
}

pub fn now() -> Comfort {
    let latest = *LATEST.lock().unwrap_or_else(PoisonError::into_inner);
    latest.unwrap_or_else(|| {
        let (tell, told) = sync_channel(1);
        let _ = std::thread::Builder::new().name("first-comfort".into()).spawn(move || {
            let comfort = bus::session().and_then(|bus| zbus::block_on(look(&bus)));
            let _ = tell.try_send(comfort.unwrap_or_else(|_| usual()));
        });
        let comfort = told.recv_timeout(FIRST_LOOK).unwrap_or_else(|_| usual());
        keep(comfort);
        comfort
    })
}

fn usual() -> Comfort {
    let usual = Comfort::default();
    Comfort { day_clock: clock_of_the_language().unwrap_or(usual.day_clock), ..usual }
}

fn clock_of_the_language() -> Option<bool> {
    let pattern = unsafe {
        let own = libc::newlocale(libc::LC_TIME_MASK, c"".as_ptr(), std::ptr::null_mut());
        if own.is_null() {
            return None;
        }
        let pattern = libc::nl_langinfo_l(libc::T_FMT, own);
        let pattern = (!pattern.is_null()).then(|| CStr::from_ptr(pattern).to_string_lossy().into_owned());
        libc::freelocale(own);
        pattern
    };
    clock_in(&pattern?)
}

fn clock_in(pattern: &str) -> Option<bool> {
    pattern.split('%').skip(1).find_map(|part| match part.trim_start_matches(['E', 'O', '-', '_']).chars().next()? {
        'H' | 'k' | 'T' | 'R' => Some(true),
        'I' | 'l' | 'r' | 'p' | 'P' => Some(false),
        _ => None,
    })
}

fn read(settings: &Settings) -> Comfort {
    let value = |place: &str, name: &str| settings.get(place)?.get(name);
    let number = |place, name| value(place, name).and_then(|value| u32::try_from(value).ok());
    let turned = |place, name| value(place, name).and_then(|value| bool::try_from(value).ok());
    let words = |place, name| value(place, name).and_then(|value| <&str>::try_from(value).ok());
    let usual = usual();
    let slow = words(KDE, "AnimationDurationFactor").and_then(|factor| factor.parse::<f64>().ok());
    let text = value(GNOME, "text-scaling-factor").and_then(|value| f64::try_from(value).ok());
    Comfort {
        still: number(LOOK, "reduced-motion") == Some(1)
            || turned(GNOME, "enable-animations") == Some(false)
            || slow == Some(0.),
        contrast: number(LOOK, "contrast") == Some(1) || turned(GNOME_EASE, "high-contrast") == Some(true),
        text: text.map_or(usual.text, |text| (text as f32).clamp(TEXT.0, TEXT.1)),
        day_clock: match words(GNOME, "clock-format") {
            Some("24h") => true,
            Some("12h") => false,
            _ => usual.day_clock,
        },
        ..usual
    }
}

async fn place(bus: &Connection) -> zbus::Result<Proxy<'static>> {
    Proxy::new(bus, PLACE, PATH, SETTINGS).await
}

async fn look(bus: &Connection) -> zbus::Result<Comfort> {
    let wanted = [LOOK, GNOME, GNOME_EASE, KDE];
    let settings: Settings = place(bus).await?.call("ReadAll", &(wanted.as_slice(),)).await?;
    let told = read(&settings);
    let wayland = std::env::var_os("WAYLAND_DISPLAY").is_some_and(|name| !name.is_empty());
    Ok(if wayland { told } else { Comfort { text: usual().text, ..told } })
}

pub fn follow(read: fn() -> Comfort) -> io::Result<(Follower, News<Comfort>)> {
    let (post, news) = post();
    let stay = bus::worker("comfort", async move |bus, mut stay: UnboundedReceiver<()>| {
        let mut changes = place(&bus).await?.receive_signal("SettingChanged").await?;
        let mut last = read();
        loop {
            if let Ok(comfort) = look(&bus).await {
                keep(comfort);
            }
            let now = read();
            if now != last {
                last = now;
                post.send(now);
            }
            match select(stay.next(), changes.next()).await {
                Either::Right((Some(_), _)) => {}
                _ => return Ok(()),
            }
        }
    })?;
    Ok((Follower { _stay: stay }, news))
}

#[cfg(test)]
mod tests {
    use zbus::Variant;

    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::Instant;

    use zbus::interface;
    use zbus::object_server::SignalEmitter;

    use super::*;

    struct Portal(Arc<AtomicBool>);

    #[interface(name = "org.freedesktop.portal.Settings")]
    impl Portal {
        fn read_all(&self, wanted: Vec<String>) -> HashMap<String, HashMap<String, Variant<'static>>> {
            assert!(wanted.contains(&LOOK.to_string()));
            let still = u32::from(self.0.load(Ordering::SeqCst));
            HashMap::from([(LOOK.into(), HashMap::from([("reduced-motion".into(), Variant::from(still))]))])
        }

        #[zbus(signal)]
        async fn setting_changed(
            emitter: &SignalEmitter<'_>,
            place: &str,
            name: &str,
            value: Variant<'_>,
        ) -> zbus::Result<()>;
    }

    #[test]
    fn a_change_on_the_desktop_is_told_once() {
        let Some(place) = bus::for_tests(PLACE) else { return };
        let still = Arc::new(AtomicBool::new(false));
        zbus::block_on(place.object_server().at(PATH, Portal(still.clone()))).unwrap();
        let (follower, mut news) = follow(now).unwrap();
        assert!(!now().still);
        let from = SignalEmitter::new(&place, PATH).unwrap();
        let change = || {
            zbus::block_on(Portal::setting_changed(&from, LOOK, "reduced-motion", Variant::from(1u32))).unwrap();
            std::thread::sleep(Duration::from_millis(200));
        };
        std::thread::sleep(Duration::from_millis(300));
        change();
        assert!(news.try_recv().is_err());
        still.store(true, Ordering::SeqCst);
        change();
        change();
        assert!(news.try_recv().unwrap().still);
        assert!(news.try_recv().is_err());
        assert!(now().still);
        drop(follower);
        let begun = Instant::now();
        while !matches!(news.try_recv(), Err(futures::channel::mpsc::TryRecvError::Closed)) {
            assert!(begun.elapsed() < Duration::from_secs(5), "the follower stays");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn the_language_says_how_it_counts_hours() {
        for (pattern, day) in [
            ("%H:%M:%S", Some(true)),
            ("%T", Some(true)),
            ("%r", Some(false)),
            ("%I:%M:%S %p", Some(false)),
            ("", None),
        ] {
            assert_eq!(clock_in(pattern), day, "{pattern}");
        }
    }

    #[test]
    fn each_desktop_is_understood() {
        let settings = |place: &str, name: &str, value: Variant<'static>| -> Settings {
            let value = OwnedVariant::try_from(value).unwrap();
            HashMap::from([(place.to_string(), HashMap::from([(name.to_string(), value)]))])
        };
        assert!(read(&settings(LOOK, "reduced-motion", Variant::from(1u32))).still);
        assert!(read(&settings(GNOME, "enable-animations", Variant::from(false))).still);
        assert!(read(&settings(KDE, "AnimationDurationFactor", Variant::from("0"))).still);
        assert!(!read(&settings(KDE, "AnimationDurationFactor", Variant::from("0.5"))).still);
        assert!(read(&settings(LOOK, "contrast", Variant::from(1u32))).contrast);
        assert!(read(&settings(GNOME_EASE, "high-contrast", Variant::from(true))).contrast);
        assert_eq!(read(&settings(GNOME, "text-scaling-factor", Variant::from(1.25))).text, 1.25);
        assert!(!read(&settings(GNOME, "clock-format", Variant::from("12h"))).day_clock);
        assert!(read(&settings(GNOME, "clock-format", Variant::from("24h"))).day_clock);
    }
}
