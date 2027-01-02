use std::ffi::{CStr, CString, c_char, c_void};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Mutex, PoisonError};

use anyhow::{Context as _, Result, bail};
use windows::Win32::Foundation::HMODULE;
use windows::Win32::System::LibraryLoader::{
    GetProcAddress, LOAD_LIBRARY_SEARCH_APPLICATION_DIR, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR,
    LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
};
use windows::core::{HSTRING, PCSTR};

use super::super::gpu::Gpu;
use super::plan::Kind;
use super::share::{Canvas, Fence};

const LIBRARY: &str = "flyhigh.dll";
const MODEL: [&str; 3] = ["graph.json", "flyhighfg.json", "flyhighfg.bin"];
const MAJOR: u32 = 1;
const MINOR: u32 = 15;
const DEEP_FRAMES: u32 = 1;
const VULKAN: u32 = 1;
const VIDEO: u32 = 1;
const REFINED: u32 = 2;
const HELD: (f64, f64) = (0.0033, 0.06);

type Ptr = *mut c_void;

#[repr(C)]
#[derive(Clone, Copy)]
struct EngineOptions {
    size: u32,
    backend: u32,
    tensor_cores: u32,
    autotune: u32,
    adapter: *const c_char,
    precision: u32,
    tune_cache: *const c_char,
    compact_memory: u32,
    dxc_path: *const c_char,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct SessionOptions {
    size: u32,
    width: u32,
    height: u32,
    internal_w: u32,
    internal_h: u32,
    k: u32,
    repair: u32,
    render: u32,
    keep_static: u32,
    static_frames: u32,
    static_tolerance: u32,
    fast_render: u32,
    linear_t: u32,
    keep_maps: u32,
    protection_mask: u32,
    tune: *const c_char,
    nearest_source: u32,
    precise_motion: u32,
    precise_budget_ms: f64,
    precise_iterations: u32,
    skip_refine: u32,
    static_cell: u32,
    blend: u32,
    skip_pin: u32,
    contrail: u32,
    factor: u32,
    static_anchor: u32,
    source_fps: f64,
    frame_format: u32,
    encoding: u32,
    sdr_white: f32,
    headroom: f32,
    crosswind: u32,
    vernier: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct StreamOptions {
    size: u32,
    mode: u32,
    cadence: u32,
    scene_cut: f64,
    held_frames: u32,
    held_mean: f64,
    held_max: f64,
    inputs: u32,
    outputs: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Class {
    kind: u32,
    mean: f32,
    max: f32,
    black: u32,
    motion: f64,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct RawPush {
    ready: u32,
    base_slot: i32,
    stats_pending: u32,
    start_pts: f64,
    end_pts: f64,
}

macro_rules! calls {
    ($($name:ident($($kind:ty),*) -> $back:ty;)*) => {
        struct Calls { $($name: unsafe extern "C" fn($($kind),*) -> $back,)* }

        impl Calls {
            fn find(library: HMODULE) -> Result<Self> {
                Ok(Self { $($name: unsafe {
                    let found = GetProcAddress(library, PCSTR(concat!(stringify!($name), "\0").as_ptr()));
                    std::mem::transmute::<
                        unsafe extern "system" fn() -> isize,
                        unsafe extern "C" fn($($kind),*) -> $back,
                    >(found.context(concat!("the library has no ", stringify!($name)))?)
                },)* })
            }
        }
    };
}

calls! {
    fh_abi_version(*mut u32, *mut u32) -> ();
    fh_last_error() -> *const c_char;
    fh_engine_options_init(*mut EngineOptions, usize) -> i32;
    fh_engine_create(*const EngineOptions) -> Ptr;
    fh_engine_destroy(Ptr) -> ();
    fh_model_load(*const c_char) -> Ptr;
    fh_model_destroy(Ptr) -> ();
    fh_session_options_init(*mut SessionOptions, usize, u32, u32) -> i32;
    fh_d3d11_fence_import(Ptr, isize) -> Ptr;
    fh_vk_semaphore_destroy(Ptr) -> ();
    fh_vk_signal(Ptr, Ptr, u64) -> i32;
    fh_stream_options_init(*mut StreamOptions, usize) -> i32;
    fh_stream_create(Ptr, Ptr, *const SessionOptions, *const StreamOptions) -> Ptr;
    fh_stream_destroy(Ptr) -> ();
    fh_stream_import_d3d11(Ptr, Ptr, isize, u32, u32) -> i32;
    fh_stream_import_output_d3d11(Ptr, Ptr, isize, u32, u32) -> i32;
    fh_stream_next_input(Ptr, *const u32, usize) -> i32;
    fh_stream_classify(Ptr, Ptr, u32, u32, *mut Class) -> i32;
    fh_stream_push(Ptr, Ptr, u32, f64, *mut RawPush) -> i32;
    fh_stream_resolve_stats(Ptr, Ptr) -> i32;
    fh_stream_real_replaced(Ptr) -> i32;
    fh_stream_generate(Ptr, Ptr, f32, u32) -> i32;
    fh_stream_warm_up(Ptr, Ptr) -> i32;
    fh_stream_reset(Ptr) -> i32;
}

static OPENED: Mutex<Option<(PathBuf, Arc<Library>)>> = Mutex::new(None);

pub struct Library {
    calls: Calls,
    pub speaks: (u32, u32),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Files {
    pub library: PathBuf,
    pub model: PathBuf,
    pub tuning: PathBuf,
}

impl Files {
    pub fn in_folder(folder: &Path, tuning: PathBuf) -> Self {
        Self { library: folder.to_path_buf(), model: folder.to_path_buf(), tuning }
    }

    pub fn missing(&self) -> Option<&'static str> {
        let model = MODEL.into_iter().find(|file| !self.model.join(file).is_file());
        if self.library.join(LIBRARY).is_file() { model } else { Some(LIBRARY) }
    }
}

fn check_version(major: u32, minor: u32) -> Result<()> {
    if major == MAJOR && minor >= MINOR {
        return Ok(());
    }
    let age = if (major, minor) < (MAJOR, MINOR) { "too old" } else { "too new" };
    bail!("the FlyHigh library is {age} for this Yoru (it speaks {major}.{minor}, Yoru needs {MAJOR}.{MINOR})")
}

fn path_text(path: &Path) -> Result<CString> {
    let text = path.to_str().context("a folder name of smooth motion can't be read")?;
    Ok(CString::new(text)?)
}

impl Library {
    pub fn open(files: &Files) -> Result<Arc<Self>> {
        if let Some(file) = files.missing() {
            bail!("{file} is missing");
        }
        let path = files.library.join(LIBRARY);
        let mut opened = OPENED.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((known, library)) = opened.as_ref()
            && *known == path
        {
            return Ok(library.clone());
        }
        let library = Arc::new(Self::load(&path)?);
        *opened = Some((path, library.clone()));
        Ok(library)
    }

    fn load(path: &Path) -> Result<Self> {
        let beside = LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_APPLICATION_DIR;
        let flags = beside | LOAD_LIBRARY_SEARCH_SYSTEM32;
        let module = unsafe { LoadLibraryExW(&HSTRING::from(path), None, flags) }.context("opening flyhigh.dll")?;
        let version = unsafe { GetProcAddress(module, PCSTR(c"fh_abi_version".as_ptr().cast())) };
        version.context("flyhigh.dll is not the FlyHigh library")?;
        let calls = Calls::find(module)?;
        let mut speaks = (0, 0);
        unsafe { (calls.fh_abi_version)(&mut speaks.0, &mut speaks.1) };
        check_version(speaks.0, speaks.1)?;
        let library = Self { calls, speaks };
        library.engine_options(size_of::<EngineOptions>())?;
        library.session_options(size_of::<SessionOptions>(), (1920, 1080))?;
        library.stream_options(size_of::<StreamOptions>())?;
        Ok(library)
    }

    fn why(&self) -> String {
        let text = unsafe { (self.calls.fh_last_error)() };
        if text.is_null() {
            return "no reason given".into();
        }
        unsafe { CStr::from_ptr(text) }.to_string_lossy().into_owned()
    }

    fn good(&self, code: i32) -> Result<i32> {
        if code < 0 {
            bail!("FlyHigh: {}", self.why());
        }
        Ok(code)
    }

    fn made(&self, pointer: Ptr) -> Result<Ptr> {
        if pointer.is_null() {
            bail!("FlyHigh: {}", self.why());
        }
        Ok(pointer)
    }

    fn engine_options(&self, size: usize) -> Result<EngineOptions> {
        unsafe {
            let mut options: EngineOptions = std::mem::zeroed();
            self.good((self.calls.fh_engine_options_init)(&mut options, size))?;
            Ok(options)
        }
    }

    fn session_options(&self, size: usize, picture: (u32, u32)) -> Result<SessionOptions> {
        unsafe {
            let mut options: SessionOptions = std::mem::zeroed();
            self.good((self.calls.fh_session_options_init)(&mut options, size, picture.0, picture.1))?;
            Ok(options)
        }
    }

    fn stream_options(&self, size: usize) -> Result<StreamOptions> {
        unsafe {
            let mut options: StreamOptions = std::mem::zeroed();
            self.good((self.calls.fh_stream_options_init)(&mut options, size))?;
            Ok(options)
        }
    }
}

pub struct Engine {
    library: Arc<Library>,
    engine: Ptr,
    model: Ptr,
    done: Ptr,
}

impl Engine {
    pub fn open(_: &Gpu, library: Arc<Library>, files: &Files, card: &str, done: &Fence) -> Result<Rc<Self>> {
        let (tuning, model, card) = (path_text(&files.tuning)?, path_text(&files.model)?, CString::new(card)?);
        let mut options = library.engine_options(size_of::<EngineOptions>())?;
        options.backend = VULKAN;
        options.adapter = card.as_ptr();
        options.autotune = 1;
        options.tensor_cores = 1;
        options.tune_cache = tuning.as_ptr();
        let null = std::ptr::null_mut();
        let engine = library.made(unsafe { (library.calls.fh_engine_create)(&options) })?;
        let mut made = Self { library: library.clone(), engine, model: null, done: null };
        made.model = library.made(unsafe { (library.calls.fh_model_load)(model.as_ptr()) })?;
        made.done = library.made(unsafe { (library.calls.fh_d3d11_fence_import)(engine, done.handle.0 as isize) })?;
        Ok(Rc::new(made))
    }

    pub fn finish(&self, value: u64) -> Result<()> {
        self.library.good(unsafe { (self.library.calls.fh_vk_signal)(self.engine, self.done, value) })?;
        Ok(())
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        let calls = &self.library.calls;
        unsafe {
            if !self.done.is_null() {
                (calls.fh_vk_semaphore_destroy)(self.done);
            }
            if !self.model.is_null() {
                (calls.fh_model_destroy)(self.model);
            }
            (calls.fh_engine_destroy)(self.engine);
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ready {
    pub base: usize,
    pub start: f64,
    pub end: f64,
    pub replaced: bool,
}

pub struct Stream {
    engine: Rc<Engine>,
    stream: Ptr,
    size: (u32, u32),
}

impl Stream {
    pub fn open(engine: &Rc<Engine>, size: (u32, u32), precise: bool, held: bool, deep: bool) -> Result<Self> {
        let library = &engine.library;
        let mut picture = library.session_options(size_of::<SessionOptions>(), size)?;
        picture.precise_motion = precise as u32;
        picture.precise_iterations = REFINED;
        picture.k = if precise { 0 } else { REFINED };
        picture.nearest_source = 1;
        picture.keep_static = 0;
        picture.fast_render = deep as u32;
        picture.frame_format = if deep { DEEP_FRAMES } else { 0 };
        let mut options = library.stream_options(size_of::<StreamOptions>())?;
        options.mode = VIDEO;
        options.cadence = held as u32;
        options.held_frames = 1;
        (options.held_mean, options.held_max) = HELD;
        (options.inputs, options.outputs) = (0, 0);
        let stream = unsafe { (library.calls.fh_stream_create)(engine.engine, engine.model, &picture, &options) };
        Ok(Self { engine: engine.clone(), stream: library.made(stream)?, size })
    }

    fn calls(&self) -> &Calls {
        &self.engine.library.calls
    }

    fn good(&self, code: i32) -> Result<i32> {
        self.engine.library.good(code)
    }

    pub fn add_input(&self, canvas: &Canvas) -> Result<usize> {
        let (width, height) = self.size;
        let call = self.calls().fh_stream_import_d3d11;
        let slot = unsafe { call(self.stream, self.engine.engine, canvas.handle.0 as isize, width, height) };
        Ok(self.good(slot)? as usize)
    }

    pub fn add_output(&self, canvas: &Canvas) -> Result<usize> {
        let (width, height) = self.size;
        let call = self.calls().fh_stream_import_output_d3d11;
        let slot = unsafe { call(self.stream, self.engine.engine, canvas.handle.0 as isize, width, height) };
        Ok(self.good(slot)? as usize)
    }

    pub fn warm_up(&self) -> Result<()> {
        self.good(unsafe { (self.calls().fh_stream_warm_up)(self.stream, self.engine.engine) })?;
        Ok(())
    }

    pub fn next_input(&self, busy: &[u32]) -> Option<usize> {
        let slot = unsafe { (self.calls().fh_stream_next_input)(self.stream, busy.as_ptr(), busy.len()) };
        usize::try_from(slot).ok()
    }

    pub fn compare(&self, before: usize, slot: usize) -> Result<Kind> {
        let mut class = Class::default();
        let call = self.calls().fh_stream_classify;
        let told = unsafe { call(self.stream, self.engine.engine, before as u32, slot as u32, &mut class) };
        let known = self.good(told)? == 1;
        Ok(match class.kind {
            1 if known => Kind::Cut,
            2 if known => Kind::Held,
            _ => Kind::Moving,
        })
    }

    pub fn push(&self, slot: usize, at: f64) -> Result<Option<Ready>> {
        let (mut push, calls) = (RawPush::default(), self.calls());
        let engine = self.engine.engine;
        self.good(unsafe { (calls.fh_stream_push)(self.stream, engine, slot as u32, at * 1000., &mut push) })?;
        if push.ready == 0 {
            return Ok(None);
        }
        if push.stats_pending != 0 {
            self.good(unsafe { (calls.fh_stream_resolve_stats)(self.stream, engine) })?;
        }
        let replaced = unsafe { (calls.fh_stream_real_replaced)(self.stream) } > 0;
        let base = usize::try_from(push.base_slot).context("FlyHigh named no source frame")?;
        Ok(Some(Ready { base, start: push.start_pts / 1000., end: push.end_pts / 1000., replaced }))
    }

    pub fn make(&self, share: f32, out: usize) -> Result<bool> {
        let call = self.calls().fh_stream_generate;
        Ok(self.good(unsafe { call(self.stream, self.engine.engine, share, out as u32) })? == 1)
    }

    pub fn reset(&self) -> Result<()> {
        self.good(unsafe { (self.calls().fh_stream_reset)(self.stream) })?;
        Ok(())
    }
}

impl Drop for Stream {
    fn drop(&mut self) {
        unsafe { (self.calls().fh_stream_destroy)(self.stream) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::mem::offset_of;

    fn real() -> Option<Files> {
        let folder = PathBuf::from(std::env::var_os("YORU_FLYHIGH")?);
        Some(Files { library: folder.join("lib"), model: folder.join("models"), tuning: folder })
    }

    #[test]
    fn the_structs_lie_as_in_the_header() {
        let sizes = [size_of::<EngineOptions>(), size_of::<SessionOptions>(), size_of::<StreamOptions>()];
        assert_eq!(sizes, [56, 152, 56]);
        assert_eq!([size_of::<Class>(), size_of::<RawPush>()], [24, 32]);
        assert_eq!([offset_of!(EngineOptions, tune_cache), offset_of!(EngineOptions, dxc_path)], [32, 48]);
        assert_eq!([offset_of!(SessionOptions, tune), offset_of!(SessionOptions, precise_budget_ms)], [64, 80]);
        assert_eq!([offset_of!(SessionOptions, source_fps), offset_of!(SessionOptions, frame_format)], [120, 128]);
        assert_eq!([offset_of!(StreamOptions, scene_cut), offset_of!(StreamOptions, inputs)], [16, 48]);
        assert_eq!([offset_of!(Class, motion), offset_of!(RawPush, start_pts)], [16, 16]);
    }

    #[test]
    fn another_generation_of_the_library_is_refused() {
        assert!(check_version(1, 15).is_ok() && check_version(1, 18).is_ok());
        assert!(check_version(1, 14).unwrap_err().to_string().contains("too old"));
        assert!(check_version(0, 40).unwrap_err().to_string().contains("too old"));
        assert!(check_version(2, 0).unwrap_err().to_string().contains("too new"));
    }

    #[test]
    fn missing_files_are_named() {
        let files = Files::in_folder(Path::new("Z:/nothing here"), PathBuf::new());
        assert_eq!(files.missing(), Some("flyhigh.dll"));
        assert!(Library::open(&files).err().unwrap().to_string().contains("flyhigh.dll is missing"));
    }

    #[test]
    fn the_real_library_knows_exactly_our_structs() {
        let Some(files) = real() else { return };
        let library = Library::open(&files).unwrap();
        assert_eq!(library.engine_options(56).unwrap().size, 56);
        assert_eq!(library.session_options(152, (1920, 1080)).unwrap().height, 1080);
        assert!((library.stream_options(56).unwrap().scene_cut - 0.06).abs() < 1e-6);
        if library.speaks == (MAJOR, MINOR) {
            assert!(library.engine_options(64).is_err());
            assert!(library.session_options(160, (1920, 1080)).is_err());
            assert!(library.stream_options(64).is_err());
        }
    }
}
