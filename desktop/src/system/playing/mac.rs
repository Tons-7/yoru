use std::cell::Cell;
use std::ptr::NonNull;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use anyhow::{Context as _, Result};
use block2::RcBlock;
use objc2::rc::{Allocated, Retained};
use objc2::runtime::{AnyObject, NSObjectProtocol, ProtocolObject};
use objc2::{AnyThread as _, DefinedClass as _, MainThreadMarker, MainThreadOnly, class, define_class, msg_send};
use objc2_app_kit::{NSApplication, NSBezierPath, NSColor, NSDockTile, NSImage, NSView};
use objc2_foundation::{
    NSActivityOptions, NSArray, NSData, NSMutableDictionary, NSNumber, NSPoint, NSProcessInfo, NSRect, NSSize, NSString,
};

use super::super::Post;
use super::{Beat, Now, Press, Progress};

const STEP: f64 = 10.;
const DONE: isize = 0;
const VIDEO: usize = 2;
const PLAYING: usize = 1;
const PAUSED: usize = 2;
const STOPPED: usize = 3;

#[link(name = "MediaPlayer", kind = "framework")]
unsafe extern "C" {
    static MPMediaItemPropertyTitle: &'static NSString;
    static MPMediaItemPropertyArtist: &'static NSString;
    static MPMediaItemPropertyArtwork: &'static NSString;
    static MPMediaItemPropertyPlaybackDuration: &'static NSString;
    static MPNowPlayingInfoPropertyElapsedPlaybackTime: &'static NSString;
    static MPNowPlayingInfoPropertyPlaybackRate: &'static NSString;
    static MPNowPlayingInfoPropertyDefaultPlaybackRate: &'static NSString;
    static MPNowPlayingInfoPropertyMediaType: &'static NSString;
}

fn main_thread() -> Result<MainThreadMarker> {
    MainThreadMarker::new().context("not on the main thread")
}

struct Key {
    command: Retained<AnyObject>,
    target: Retained<AnyObject>,
    kind: Kind,
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Always,
    Next,
    Previous,
}

type Hear = Box<dyn Fn(&AnyObject)>;

pub struct Controls {
    center: Retained<AnyObject>,
    keys: Vec<Key>,
    playing: Arc<AtomicBool>,
    artwork: Option<Retained<AnyObject>>,
    now: Option<Now>,
    told: Option<(Beat, Instant)>,
}

fn listen(command: Retained<AnyObject>, kind: Kind, hear: Hear) -> Key {
    let heard = RcBlock::new(move |event: NonNull<AnyObject>| -> isize {
        hear(unsafe { event.as_ref() });
        DONE
    });
    let target = unsafe { msg_send![&*command, addTargetWithHandler: &*heard] };
    Key { command, target, kind }
}

fn artwork(bytes: &[u8]) -> Option<Retained<AnyObject>> {
    let picture = NSImage::initWithData(NSImage::alloc(), &NSData::with_bytes(bytes))?;
    let size = picture.size();
    let give = RcBlock::new(move |_: NSSize| NonNull::from(&*picture));
    unsafe {
        let made: Allocated<AnyObject> = msg_send![class!(MPMediaItemArtwork), alloc];
        msg_send![made, initWithBoundsSize: size, requestHandler: &*give]
    }
}

fn keys_of(commands: &AnyObject, playing: &Arc<AtomicBool>, post: &Post<Press>) -> Vec<Key> {
    let sends = |press: Press| -> Hear {
        let post = post.clone();
        Box::new(move |_| {
            post.send(press);
        })
    };
    let (turns, now) = (post.clone(), playing.clone());
    let turn: Hear = Box::new(move |_| {
        turns.send(if now.load(Ordering::Relaxed) { Press::Pause } else { Press::Play });
    });
    let seeks = post.clone();
    let seek: Hear = Box::new(move |event| {
        let to: f64 = unsafe { msg_send![event, positionTime] };
        seeks.send(Press::Seek(to.max(0.)));
    });
    let steps = NSArray::from_retained_slice(&[NSNumber::new_f64(STEP)]);
    unsafe {
        let forward: Retained<AnyObject> = msg_send![commands, skipForwardCommand];
        let back: Retained<AnyObject> = msg_send![commands, skipBackwardCommand];
        let _: () = msg_send![&*forward, setPreferredIntervals: &*steps];
        let _: () = msg_send![&*back, setPreferredIntervals: &*steps];
        vec![
            listen(msg_send![commands, playCommand], Kind::Always, sends(Press::Play)),
            listen(msg_send![commands, pauseCommand], Kind::Always, sends(Press::Pause)),
            listen(msg_send![commands, togglePlayPauseCommand], Kind::Always, turn),
            listen(msg_send![commands, stopCommand], Kind::Always, sends(Press::Stop)),
            listen(msg_send![commands, nextTrackCommand], Kind::Next, sends(Press::Next)),
            listen(msg_send![commands, previousTrackCommand], Kind::Previous, sends(Press::Previous)),
            listen(forward, Kind::Always, sends(Press::Forward)),
            listen(back, Kind::Always, sends(Press::Back)),
            listen(msg_send![commands, changePlaybackPositionCommand], Kind::Always, seek),
        ]
    }
}

impl Controls {
    pub fn new(_: isize, post: Post<Press>) -> Result<Self> {
        main_thread()?;
        let playing = Arc::new(AtomicBool::new(false));
        let (center, commands): (Retained<AnyObject>, Retained<AnyObject>) = unsafe {
            (
                msg_send![class!(MPNowPlayingInfoCenter), defaultCenter],
                msg_send![class!(MPRemoteCommandCenter), sharedCommandCenter],
            )
        };
        let keys = keys_of(&commands, &playing, &post);
        let made = Self { center, keys, playing, artwork: None, now: None, told: None };
        made.enable(None);
        Ok(made)
    }

    fn enable(&self, now: Option<&Now>) {
        for key in &self.keys {
            let on = now.is_some_and(|now| match key.kind {
                Kind::Always => true,
                Kind::Next => now.next,
                Kind::Previous => now.previous,
            });
            let _: () = unsafe { msg_send![&*key.command, setEnabled: on] };
        }
    }

    pub fn show(&mut self, now: &Now) -> Result<()> {
        if self.now.as_ref() == Some(now) {
            return Ok(());
        }
        if self.now.as_ref().is_none_or(|old| old.cover != now.cover) {
            self.artwork = now.picture().and_then(artwork);
        }
        self.enable(Some(now));
        self.now = Some(now.clone());
        self.tell(self.told.map(|(beat, at)| {
            let moved = if beat.playing { at.elapsed().as_secs_f64() * beat.speed } else { 0. };
            Beat { position: beat.position + moved, ..beat }.sound()
        }));
        Ok(())
    }

    fn tell(&self, beat: Option<Beat>) {
        let Some(now) = &self.now else { return };
        let (title, artist) = now.lines();
        let words = NSMutableDictionary::<NSString, AnyObject>::new();
        unsafe {
            words.insert(MPMediaItemPropertyTitle, &NSString::from_str(title));
            words.insert(MPMediaItemPropertyArtist, &NSString::from_str(artist));
            words.insert(MPNowPlayingInfoPropertyMediaType, &NSNumber::new_usize(VIDEO));
            if let Some(artwork) = &self.artwork {
                words.insert(MPMediaItemPropertyArtwork, artwork);
            }
            if let Some(beat) = beat {
                let rate = if beat.playing { beat.speed } else { 0. };
                words.insert(MPMediaItemPropertyPlaybackDuration, &NSNumber::new_f64(beat.length));
                words.insert(MPNowPlayingInfoPropertyElapsedPlaybackTime, &NSNumber::new_f64(beat.position));
                words.insert(MPNowPlayingInfoPropertyPlaybackRate, &NSNumber::new_f64(rate));
                words.insert(MPNowPlayingInfoPropertyDefaultPlaybackRate, &NSNumber::new_f64(beat.speed));
            }
            let _: () = msg_send![&*self.center, setNowPlayingInfo: &*words];
        }
    }

    fn state(&self, state: usize) {
        let _: () = unsafe { msg_send![&*self.center, setPlaybackState: state] };
    }

    pub fn beat(&mut self, beat: Beat) -> Result<()> {
        let beat = beat.sound();
        if self.now.is_none() || self.told.is_some_and(|(told, at)| !beat.news_after(&told, at.elapsed())) {
            return Ok(());
        }
        self.playing.store(beat.playing, Ordering::Relaxed);
        self.tell(Some(beat));
        self.state(if beat.playing { PLAYING } else { PAUSED });
        self.told = Some((beat, Instant::now()));
        Ok(())
    }

    pub fn clear(&mut self) {
        self.now = None;
        self.told = None;
        self.artwork = None;
        self.playing.store(false, Ordering::Relaxed);
        self.enable(None);
        let nothing: Option<&AnyObject> = None;
        let _: () = unsafe { msg_send![&*self.center, setNowPlayingInfo: nothing] };
        self.state(STOPPED);
    }
}

impl Drop for Controls {
    fn drop(&mut self) {
        self.clear();
        for key in &self.keys {
            let _: () = unsafe { msg_send![&*key.command, removeTarget: &*key.target] };
        }
    }
}

struct Look {
    progress: Cell<Progress>,
    icon: Option<Retained<NSImage>>,
}

define_class!(
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "YoruDockLook"]
    #[ivars = Look]
    struct DockLook;

    impl DockLook {
        #[unsafe(method(drawRect:))]
        fn draw(&self, _: NSRect) {
            let whole = self.bounds();
            if let Some(icon) = &self.ivars().icon {
                icon.drawInRect(whole);
            }
            let (part, colour) = match self.ivars().progress.get() {
                Progress::None => return,
                Progress::Unknown => (0., NSColor::controlAccentColor()),
                Progress::Going(part) => (part, NSColor::controlAccentColor()),
                Progress::Paused(part) => (part, NSColor::systemYellowColor()),
                Progress::Failed(part) => (part, NSColor::systemRedColor()),
            };
            let NSSize { width, height } = whole.size;
            let (side, thick) = (width * 0.1, height * 0.09);
            let room = width - side * 2.;
            bar(side, room, thick, &NSColor::colorWithWhite_alpha(0., 0.65));
            if part > 0. {
                bar(side, (room * part).max(thick), thick, &colour);
            }
        }
    }
);

fn bar(side: f64, width: f64, thick: f64, colour: &NSColor) {
    colour.setFill();
    let place = NSRect::new(NSPoint::new(side, side), NSSize::new(width, thick));
    NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(place, thick / 2., thick / 2.).fill();
}

pub struct Taskbar {
    tile: Retained<NSDockTile>,
    look: Retained<DockLook>,
    shown: Progress,
}

impl Taskbar {
    pub fn new(_: isize) -> Result<Self> {
        let main = main_thread()?;
        let app = NSApplication::sharedApplication(main);
        let tile = app.dockTile();
        let look = Look { progress: Cell::new(Progress::None), icon: app.applicationIconImage() };
        let look = DockLook::alloc(main).set_ivars(look);
        let look: Retained<DockLook> = unsafe { msg_send![super(look), init] };
        look.setFrameSize(tile.size());
        Ok(Self { tile, look, shown: Progress::None })
    }

    pub fn show(&mut self, progress: Progress) -> Result<()> {
        let progress = progress.rounded();
        if progress == self.shown {
            return Ok(());
        }
        self.look.ivars().progress.set(progress);
        self.tile.setContentView((progress != Progress::None).then_some(&**self.look));
        self.tile.display();
        self.shown = progress;
        Ok(())
    }
}

impl Drop for Taskbar {
    fn drop(&mut self) {
        let _ = self.show(Progress::None);
    }
}

pub struct Awake {
    reason: Retained<NSString>,
    held: Option<Retained<ProtocolObject<dyn NSObjectProtocol>>>,
}

impl Awake {
    pub fn new(reason: &str) -> Result<Self> {
        Ok(Self { reason: NSString::from_str(reason), held: None })
    }

    pub fn hold(&mut self, on: bool) -> Result<()> {
        let info = NSProcessInfo::processInfo();
        if on && self.held.is_none() {
            let wanted = NSActivityOptions::UserInitiated | NSActivityOptions::IdleDisplaySleepDisabled;
            self.held = Some(info.beginActivityWithOptions_reason(wanted, &self.reason));
        } else if !on && let Some(held) = self.held.take() {
            unsafe { info.endActivity(&held) };
        }
        Ok(())
    }
}

impl Drop for Awake {
    fn drop(&mut self) {
        let _ = self.hold(false);
    }
}
