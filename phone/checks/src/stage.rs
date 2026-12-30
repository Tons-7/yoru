use std::marker::PhantomData;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

use super::av::Fed;
use super::paint::Canvas;
use super::phone::{Codec, Phone, Taken};
use super::rules::{Area, FilmShape};

const DELAY: usize = 4;
const ROOM: usize = 8;

#[derive(Default)]
pub struct Seen {
    pub shown: Mutex<Vec<(f64, Instant)>>,
    pub opened: AtomicUsize,
    pub closed: AtomicUsize,
    pub fails_to_open: AtomicBool,
    pub own: AtomicBool,
    pub breaks: AtomicUsize,
    pub paper: Mutex<Vec<u8>>,
    pub paints: AtomicUsize,
    pub size: (u32, u32),
}

#[derive(Clone)]
pub struct Screen(pub Arc<Seen>);

impl PartialEq for Screen {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Screen {
    pub fn new() -> Self {
        Self::sized(640, 360)
    }

    pub fn sized(width: u32, height: u32) -> Self {
        let paper = Mutex::new(vec![0; (width * height * 4) as usize]);
        Self(Arc::new(Seen { paper, size: (width, height), ..Seen::default() }))
    }

    pub fn shown(&self) -> Vec<(f64, Instant)> {
        self.0.shown.lock().unwrap().clone()
    }

    pub fn last(&self) -> Option<f64> {
        self.shown().last().map(|shown| shown.0)
    }

    pub fn ink(&self) -> usize {
        self.0.paper.lock().unwrap().as_chunks::<4>().0.iter().filter(|pixel| pixel[3] > 0).count()
    }
}

pub struct Fake {
    screen: Screen,
    waiting: Vec<f64>,
    out: Vec<Option<f64>>,
    ended: bool,
    fresh: bool,
}

impl Codec for Fake {
    type Window = Screen;

    fn open(_: &FilmShape, window: &Screen, own: bool) -> Result<Self, String> {
        window.0.own.store(own, Ordering::Relaxed);
        if window.0.fails_to_open.load(Ordering::Relaxed) {
            return Err("This phone can't play this video.".to_string());
        }
        window.0.opened.fetch_add(1, Ordering::Relaxed);
        Ok(Self { screen: window.clone(), waiting: Vec::new(), out: Vec::new(), ended: false, fresh: true })
    }

    fn feed(&mut self, fed: &Fed) -> Result<bool, String> {
        assert!(!self.ended, "fed after the end");
        assert!(!self.fresh || fed.key, "the first packet is no key frame");
        if self.waiting.len() >= ROOM {
            return Ok(false);
        }
        self.fresh = false;
        self.waiting.push(fed.at);
        Ok(true)
    }

    fn finish(&mut self) -> Result<bool, String> {
        self.ended = true;
        Ok(true)
    }

    fn take(&mut self, _: Duration) -> Result<Taken, String> {
        let breaks = &self.screen.0.breaks;
        if breaks.load(Ordering::Relaxed) > 0 {
            breaks.fetch_sub(1, Ordering::Relaxed);
            return Err("broken".to_string());
        }
        if self.waiting.len() <= DELAY && !self.ended {
            return Ok(Taken::Nothing);
        }
        let Some(first) = self.waiting.iter().copied().min_by(f64::total_cmp) else { return Ok(Taken::End) };
        self.waiting.retain(|at| *at != first);
        self.out.push(Some(first));
        Ok(Taken::Picture { id: self.out.len() - 1, at: first })
    }

    fn show(&mut self, picture: usize, after: f64) -> Result<(), String> {
        let at = self.out[picture].take().expect("a picture is given back once");
        self.screen.0.shown.lock().unwrap().push((at, Instant::now() + Duration::from_secs_f64(after)));
        Ok(())
    }

    fn skip(&mut self, picture: usize) -> Result<(), String> {
        self.out[picture].take().expect("a picture is given back once");
        Ok(())
    }

    fn flush(&mut self) -> Result<(), String> {
        (self.waiting, self.out) = (Vec::new(), Vec::new());
        (self.ended, self.fresh) = (false, true);
        Ok(())
    }
}

impl Drop for Fake {
    fn drop(&mut self) {
        self.screen.0.closed.fetch_add(1, Ordering::Relaxed);
    }
}

pub struct Quiet;
pub struct Loud;
pub struct Desk<S>(PhantomData<S>);

pub trait Sounding: Send + Sync + 'static {
    const SPEAKER: bool;
}

impl Sounding for Quiet {
    const SPEAKER: bool = false;
}

impl Sounding for Loud {
    const SPEAKER: bool = true;
}

impl<S: Sounding> Phone for Desk<S> {
    type Window = Screen;
    type Codec = Fake;

    const SPEAKER: bool = S::SPEAKER;

    fn shape(_: u32, _: u32) {}

    fn changed() {}

    fn canvas(window: &Screen) -> (u32, u32) {
        window.0.size
    }

    fn paint(window: &Screen, dirty: Area, draw: &mut dyn FnMut(&mut Canvas, Area)) -> bool {
        let (width, height) = window.0.size;
        let mut paper = window.0.paper.lock().unwrap();
        draw(&mut Canvas { pixels: &mut paper, stride: width as usize, width, height }, dirty);
        window.0.paints.fetch_add(1, Ordering::Relaxed);
        true
    }
}

unsafe extern "C" {
    fn yp_font_folder(folder: *const std::ffi::c_char);
}

pub fn tools() -> PathBuf {
    PathBuf::from(std::env::var_os("YORU_FFMPEG_PC").expect("YORU_FFMPEG_PC")).join("bin")
}

pub fn ffmpeg(arguments: &[&str]) -> std::process::Output {
    let done = Command::new(tools().join("ffmpeg.exe"))
        .args(["-hide_banner", "-loglevel", "error", "-nostdin", "-y", "-threads", "4"])
        .args(arguments)
        .output()
        .expect("ffmpeg runs");
    assert!(done.status.success(), "{}", String::from_utf8_lossy(&done.stderr));
    done
}

pub fn folder() -> PathBuf {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../target/checks-files");
    std::fs::create_dir_all(&folder).unwrap();
    folder
}

const HEADER: &str = "[Script Info]\nScriptType: v4.00+\nPlayResX: 640\nPlayResY: 360\n\n[V4+ Styles]\n\
    Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, \
    Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, \
    MarginV, Encoding\n\
    Style: Main,Impact,40,&H00FFFFFF,&H000000FF,&H00000000,&H80000000,0,0,0,0,100,100,0,0,1,2,1,2,10,10,20,1\n\n\
    [Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
    Dialogue: 0,0:00:02.00,0:00:04.00,Main,,0,0,0,,Two to four\n\
    Dialogue: 0,0:00:10.00,0:00:12.00,Main,,0,0,0,,{\\pos(320,100)\\c&H0000FF&}Ten to twelve\n";

fn make(name: &str, video: &[&str]) -> PathBuf {
    let folder = folder();
    let (film, script) = (folder.join(name), folder.join(format!("{name}.ass")));
    std::fs::write(&script, HEADER).unwrap();
    let picture = "testsrc2=size=640x360:rate=24000/1001:duration=20";
    let mut arguments = vec!["-f", "lavfi", "-i", picture, "-f", "lavfi", "-i", "anullsrc=r=48000:cl=5.1:d=20"];
    let script = script.to_str().unwrap();
    arguments.extend(["-i", script, "-map", "0", "-map", "1", "-map", "2", "-attach", "C:/Windows/Fonts/impact.ttf"]);
    arguments.extend(["-metadata:s:t", "mimetype=application/x-truetype-font", "-c:s", "ass", "-c:a", "aac"]);
    arguments.extend(["-metadata", "title=A test film", "-metadata:s:a:0", "language=jpn"]);
    arguments.extend(["-metadata:s:s:0", "language=eng", "-g", "48"]);
    arguments.extend(video);
    arguments.push(film.to_str().unwrap());
    ffmpeg(&arguments);
    film
}

pub static FILM: LazyLock<String> = LazyLock::new(|| {
    let film = make("h264.mkv", &["-c:v", "libx264", "-preset", "veryfast", "-bf", "3", "-pix_fmt", "yuv420p"]);
    film.to_str().unwrap().to_string()
});

pub static HEVC: LazyLock<String> = LazyLock::new(|| {
    let film = make("hevc.mkv", &["-c:v", "libx265", "-preset", "ultrafast", "-pix_fmt", "yuv420p10le"]);
    film.to_str().unwrap().to_string()
});

pub static DEEP: LazyLock<String> = LazyLock::new(|| {
    let film = make("h264-10.mkv", &["-c:v", "libx264", "-preset", "ultrafast", "-pix_fmt", "yuv420p10le"]);
    film.to_str().unwrap().to_string()
});

const FONTS: [(&str, &str); 3] =
    [("arial.ttf", "Roboto-Regular.ttf"), ("impact.ttf", "DroidSansMono.ttf"), ("YuGothR.ttc", "Another.ttc")];

#[used]
#[unsafe(link_section = ".CRT$XCU")]
static BEFORE_ALL: extern "C" fn() = use_fonts;

extern "C" fn use_fonts() {
    let fonts = folder().join("phone-fonts");
    std::fs::create_dir_all(&fonts).unwrap();
    for (from, to) in FONTS {
        let to = fonts.join(to);
        if !to.is_file() {
            std::fs::copy(Path::new("C:/Windows/Fonts").join(from), to).unwrap();
        }
    }
    let path = std::ffi::CString::new(fonts.to_str().unwrap()).unwrap();
    unsafe { yp_font_folder(path.as_ptr()) }
}
