use std::sync::Arc;
use std::time::Duration;

pub use platform::{Awake, Controls, Taskbar};

const OFTEN: Duration = Duration::from_secs(5);
const JUMP: f64 = 1.5;
const LONGEST: f64 = 1e7;
const LARGEST_COVER: usize = 8 << 20;
const STEPS: f64 = 200.;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Now {
    pub episode: String,
    pub show: String,
    pub cover: Option<Arc<[u8]>>,
    pub next: bool,
    pub previous: bool,
    pub elsewhere: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Beat {
    pub playing: bool,
    pub position: f64,
    pub length: f64,
    pub speed: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Press {
    Play,
    Pause,
    Stop,
    Next,
    Previous,
    Forward,
    Back,
    Seek(f64),
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Progress {
    #[default]
    None,
    Unknown,
    Going(f64),
    Paused(f64),
    Failed(f64),
}

impl Now {
    fn lines(&self) -> (&str, &str) {
        if self.episode.is_empty() { (&self.show, "") } else { (&self.episode, &self.show) }
    }

    fn picture(&self) -> Option<&[u8]> {
        self.cover.as_deref().filter(|bytes| !bytes.is_empty() && bytes.len() <= LARGEST_COVER)
    }
}

impl Beat {
    fn sound(self) -> Self {
        let within = |value: f64, most: f64| if value.is_finite() { value.clamp(0., most) } else { 0. };
        let length = within(self.length, LONGEST);
        let speed = if self.speed.is_finite() && self.speed > 0. { self.speed } else { 1. };
        Self { playing: self.playing, position: within(self.position, length), length, speed }
    }

    fn news_after(&self, told: &Self, passed: Duration) -> bool {
        let moved = if told.playing { passed.as_secs_f64() * told.speed } else { 0. };
        self.playing != told.playing
            || self.speed != told.speed
            || self.length != told.length
            || (self.position - told.position - moved).abs() > JUMP
            || self.playing && passed >= OFTEN
    }
}

impl Progress {
    fn rounded(self) -> Self {
        let round = |part: f64| if part.is_finite() { (part.clamp(0., 1.) * STEPS).round() / STEPS } else { 0. };
        match self {
            Self::Going(part) => Self::Going(round(part)),
            Self::Paused(part) => Self::Paused(round(part)),
            Self::Failed(part) => Self::Failed(round(part)),
            other => other,
        }
    }
}

#[cfg(windows)]
mod platform {
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use std::time::{Duration, Instant};

    use windows::Foundation::{TimeSpan, TypedEventHandler};
    use windows::Media::{
        MediaPlaybackStatus, MediaPlaybackType, SystemMediaTransportControls,
        SystemMediaTransportControlsButton as Button, SystemMediaTransportControlsButtonPressedEventArgs,
        SystemMediaTransportControlsTimelineProperties,
    };
    use windows::Storage::Streams::{IRandomAccessStream, RandomAccessStreamReference};
    use windows::Win32::Foundation::{HANDLE, HWND};
    use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
    use windows::Win32::System::Power::{
        ES_DISPLAY_REQUIRED, ES_SYSTEM_REQUIRED, POWER_REQUEST_TYPE, PowerClearRequest, PowerCreateRequest,
        PowerRequestDisplayRequired, PowerRequestSystemRequired, PowerSetRequest, SetThreadExecutionState,
    };
    use windows::Win32::System::SystemServices::POWER_REQUEST_CONTEXT_VERSION;
    use windows::Win32::System::Threading::{POWER_REQUEST_CONTEXT_SIMPLE_STRING, REASON_CONTEXT, REASON_CONTEXT_0};
    use windows::Win32::System::WinRT::{
        BSOS_DEFAULT, CreateRandomAccessStreamOverStream, ISystemMediaTransportControlsInterop,
    };
    use windows::Win32::UI::Shell::{
        ITaskbarList3, SHCreateMemStream, TBPF_ERROR, TBPF_INDETERMINATE, TBPF_NOPROGRESS, TBPF_NORMAL, TBPF_PAUSED,
        TaskbarList,
    };
    use windows::core::{HSTRING, PWSTR, Result, factory};

    use super::super::Post;
    use super::{Beat, Now, Press, Progress, STEPS};

    const TICKS: f64 = 1e7;
    const KEEPS_ON: [POWER_REQUEST_TYPE; 2] = [PowerRequestDisplayRequired, PowerRequestSystemRequired];
    const NUDGE: Duration = Duration::from_secs(20);

    pub struct Controls {
        controls: SystemMediaTransportControls,
        pressed: i64,
        sought: i64,
        now: Option<Now>,
        told: Option<(Beat, Instant)>,
    }

    fn window(id: isize) -> HWND {
        HWND(id as *mut _)
    }

    fn span(seconds: f64) -> TimeSpan {
        TimeSpan { Duration: (seconds * TICKS) as i64 }
    }

    pub(super) fn press_of(button: Button) -> Option<Press> {
        Some(match button {
            Button::Play => Press::Play,
            Button::Pause => Press::Pause,
            Button::Stop => Press::Stop,
            Button::Next => Press::Next,
            Button::Previous => Press::Previous,
            Button::FastForward => Press::Forward,
            Button::Rewind => Press::Back,
            _ => return None,
        })
    }

    fn picture(bytes: &[u8]) -> Result<RandomAccessStreamReference> {
        let memory = unsafe { SHCreateMemStream(Some(bytes)) };
        let stream: IRandomAccessStream = unsafe { CreateRandomAccessStreamOverStream(memory.as_ref(), BSOS_DEFAULT)? };
        RandomAccessStreamReference::CreateFromStream(&stream)
    }

    impl Controls {
        pub fn new(id: isize, post: Post<Press>) -> Result<Self> {
            let interop = factory::<SystemMediaTransportControls, ISystemMediaTransportControlsInterop>()?;
            let controls: SystemMediaTransportControls = unsafe { interop.GetForWindow(window(id))? };
            controls.SetIsEnabled(false)?;
            let presses = post.clone();
            let pressed = controls.ButtonPressed(&TypedEventHandler::new(
                move |_, event: windows::core::Ref<SystemMediaTransportControlsButtonPressedEventArgs>| {
                    if let Some(press) = event.ok()?.Button().ok().and_then(press_of) {
                        presses.send(press);
                    }
                    Ok(())
                },
            ))?;
            let mut made = Self { controls, pressed, sought: 0, now: None, told: None };
            made.sought = made.controls.PlaybackPositionChangeRequested(&TypedEventHandler::new(
                move |_, event: windows::core::Ref<windows::Media::PlaybackPositionChangeRequestedEventArgs>| {
                    let to = event.ok()?.RequestedPlaybackPosition()?.Duration as f64 / TICKS;
                    post.send(Press::Seek(to.max(0.)));
                    Ok(())
                },
            ))?;
            Ok(made)
        }

        pub fn show(&mut self, now: &Now) -> Result<()> {
            if self.now.as_ref() == Some(now) {
                return Ok(());
            }
            self.describe(now)?;
            self.controls.SetIsEnabled(true)?;
            self.now = Some(now.clone());
            Ok(())
        }

        pub(crate) fn describe(&self, now: &Now) -> Result<()> {
            let controls = &self.controls;
            controls.SetIsPlayEnabled(true)?;
            controls.SetIsPauseEnabled(true)?;
            controls.SetIsStopEnabled(true)?;
            controls.SetIsFastForwardEnabled(true)?;
            controls.SetIsRewindEnabled(true)?;
            controls.SetIsNextEnabled(now.next)?;
            controls.SetIsPreviousEnabled(now.previous)?;
            let before = self.now.as_ref();
            if before.is_some_and(|old| old.lines() == now.lines() && old.cover == now.cover) {
                return Ok(());
            }
            let display = controls.DisplayUpdater()?;
            display.ClearAll()?;
            display.SetType(MediaPlaybackType::Music)?;
            let (title, artist) = now.lines();
            let words = display.MusicProperties()?;
            words.SetTitle(&HSTRING::from(title))?;
            words.SetArtist(&HSTRING::from(artist))?;
            if let Some(picture) = now.picture().and_then(|bytes| picture(bytes).ok()) {
                display.SetThumbnail(&picture)?;
            }
            display.Update()
        }

        pub fn beat(&mut self, beat: Beat) -> Result<()> {
            let beat = beat.sound();
            if self.now.is_none() || self.told.is_some_and(|(told, at)| !beat.news_after(&told, at.elapsed())) {
                return Ok(());
            }
            let status = if beat.playing { MediaPlaybackStatus::Playing } else { MediaPlaybackStatus::Paused };
            if self.told.is_none_or(|(told, _)| told.playing != beat.playing) {
                self.controls.SetPlaybackStatus(status)?;
            }
            self.time(beat)?;
            self.told = Some((beat, Instant::now()));
            Ok(())
        }

        pub(crate) fn time(&self, beat: Beat) -> Result<()> {
            let times = SystemMediaTransportControlsTimelineProperties::new()?;
            times.SetStartTime(span(0.))?;
            times.SetMinSeekTime(span(0.))?;
            times.SetEndTime(span(beat.length))?;
            times.SetMaxSeekTime(span(beat.length))?;
            times.SetPosition(span(beat.position))?;
            self.controls.SetPlaybackRate(beat.speed)?;
            self.controls.UpdateTimelineProperties(&times)
        }

        pub fn clear(&mut self) {
            self.now = None;
            self.told = None;
            let _ = self.controls.SetPlaybackStatus(MediaPlaybackStatus::Closed);
            let _ = self.controls.DisplayUpdater().and_then(|display| {
                display.ClearAll()?;
                display.Update()
            });
            let _ = self.controls.SetIsEnabled(false);
        }

        #[cfg(test)]
        pub(crate) fn inner(&self) -> &SystemMediaTransportControls {
            &self.controls
        }
    }

    impl Drop for Controls {
        fn drop(&mut self) {
            self.clear();
            let _ = self.controls.RemoveButtonPressed(self.pressed);
            let _ = self.controls.RemovePlaybackPositionChangeRequested(self.sought);
        }
    }

    pub struct Taskbar {
        list: ITaskbarList3,
        window: HWND,
        shown: Progress,
    }

    impl Taskbar {
        pub fn new(id: isize) -> Result<Self> {
            let list: ITaskbarList3 = unsafe { CoCreateInstance(&TaskbarList, None, CLSCTX_INPROC_SERVER)? };
            unsafe { list.HrInit()? };
            Ok(Self { list, window: window(id), shown: Progress::None })
        }

        pub fn show(&mut self, progress: Progress) -> Result<()> {
            let progress = progress.rounded();
            if progress == self.shown {
                return Ok(());
            }
            let (state, part) = match progress {
                Progress::None => (TBPF_NOPROGRESS, None),
                Progress::Unknown => (TBPF_INDETERMINATE, None),
                Progress::Going(part) => (TBPF_NORMAL, Some(part)),
                Progress::Paused(part) => (TBPF_PAUSED, Some(part)),
                Progress::Failed(part) => (TBPF_ERROR, Some(part)),
            };
            unsafe {
                self.list.SetProgressState(self.window, state)?;
                if let Some(part) = part {
                    self.list.SetProgressValue(self.window, (part * STEPS) as u64, STEPS as u64)?;
                }
            }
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
        request: OwnedHandle,
        _reason: Vec<u16>,
        held: bool,
        nudged: Option<Instant>,
    }

    fn start_the_countdown_again() -> bool {
        unsafe { SetThreadExecutionState(ES_DISPLAY_REQUIRED | ES_SYSTEM_REQUIRED) }.0 != 0
    }

    impl Awake {
        pub fn new(reason: &str) -> Result<Self> {
            let mut reason: Vec<u16> = reason.encode_utf16().chain([0]).collect();
            let context = REASON_CONTEXT {
                Version: POWER_REQUEST_CONTEXT_VERSION,
                Flags: POWER_REQUEST_CONTEXT_SIMPLE_STRING,
                Reason: REASON_CONTEXT_0 { SimpleReasonString: PWSTR(reason.as_mut_ptr()) },
            };
            let request = unsafe { OwnedHandle::from_raw_handle(PowerCreateRequest(&context)?.0) };
            Ok(Self { request, _reason: reason, held: false, nudged: None })
        }

        pub fn hold(&mut self, on: bool) -> Result<()> {
            let due = on && self.nudged.is_none_or(|last| last.elapsed() >= NUDGE);
            if due || on != self.held {
                self.nudged = start_the_countdown_again().then(Instant::now);
            }
            if on == self.held {
                return Ok(());
            }
            let request = HANDLE(self.request.as_raw_handle());
            for kind in KEEPS_ON {
                unsafe { if on { PowerSetRequest(request, kind) } else { PowerClearRequest(request, kind) }? };
            }
            self.held = on;
            Ok(())
        }
    }

    impl Drop for Awake {
        fn drop(&mut self) {
            let _ = self.hold(false);
        }
    }
}

#[cfg(not(target_os = "linux"))]
impl Awake {
    pub fn over(&mut self, _: &gpui::Window) {}
}

#[cfg(target_os = "macos")]
#[path = "playing/mac.rs"]
mod platform;

#[cfg(target_os = "linux")]
#[path = "playing/linux.rs"]
mod platform;

#[cfg(target_os = "android")]
#[path = "playing/android.rs"]
mod platform;

#[cfg(test)]
mod tests {
    use super::*;

    const SECOND: Duration = Duration::from_secs(1);

    #[test]
    fn a_steady_beat_is_told_only_now_and_then() {
        let told = Beat { playing: true, position: 10., length: 1440., speed: 1. };
        assert!(!Beat { position: 11.1, ..told }.news_after(&told, SECOND));
        assert!(Beat { position: 15., ..told }.news_after(&told, OFTEN));
        assert!(Beat { position: 90., ..told }.news_after(&told, SECOND));
        assert!(Beat { position: 11., playing: false, ..told }.news_after(&told, SECOND));
        assert!(Beat { position: 11., speed: 2., ..told }.news_after(&told, SECOND));
        let still = Beat { playing: false, ..told };
        assert!(!still.news_after(&still, OFTEN * 9));
    }

    #[test]
    fn times_that_make_no_sense_are_mended() {
        let odd = Beat { playing: true, position: f64::NAN, length: f64::INFINITY, speed: -1. }.sound();
        assert_eq!(odd, Beat { playing: true, position: 0., length: 0., speed: 1. });
        let past = Beat { playing: false, position: 99., length: 24., speed: 1.5 }.sound();
        assert_eq!(past.position, 24.);
    }

    #[test]
    fn the_episode_leads_and_the_show_follows() {
        let mut now = Now { episode: "The First Day".into(), show: "Frieren".into(), ..Now::default() };
        assert_eq!(now.lines(), ("The First Day", "Frieren"));
        now.episode.clear();
        assert_eq!(now.lines(), ("Frieren", ""));
        now.cover = Some(vec![0; LARGEST_COVER + 1].into());
        assert!(now.picture().is_none());
    }

    #[cfg(windows)]
    #[test]
    fn windows_takes_the_wish_to_stay_on() {
        let mut awake = Awake::new("A test").unwrap();
        for on in [true, true, false, true, false] {
            awake.hold(on).unwrap();
        }
    }

    #[test]
    fn progress_moves_in_small_steps() {
        assert_eq!(Progress::Going(0.50101).rounded(), Progress::Going(0.5));
        assert_eq!(Progress::Paused(7.).rounded(), Progress::Paused(1.));
        assert_eq!(Progress::Failed(f64::NAN).rounded(), Progress::Failed(0.));
    }
}
