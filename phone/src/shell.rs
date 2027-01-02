use std::fs::File;
use std::io::{BufRead as _, BufReader};
use std::os::fd::{AsRawFd as _, FromRawFd as _};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock, PoisonError};

use futures::channel::oneshot::{self, Receiver, Sender};
use jni::objects::{GlobalRef, JClass, JIntArray, JObject, JString, JValue};
use jni::sys::{jboolean, jfloat, jint, jlong};
use jni::{JNIEnv, JavaVM};
use log::{error, info, warn};
use ndk::native_window::NativeWindow;

use crate::{server, ui};

pub const BACK: i32 = 1;
pub const FORWARD: i32 = 2;
pub const NEXT: i32 = 3;
pub const PREVIOUS: i32 = 4;

type Job = Box<dyn FnOnce() + Send>;
type Chosen = anyhow::Result<Option<Vec<PathBuf>>>;

struct App {
    vm: JavaVM,
    main: GlobalRef,
}

static APP: OnceLock<App> = OnceLock::new();
static JOBS: Mutex<Vec<Job>> = Mutex::new(Vec::new());
static SHOWN: AtomicBool = AtomicBool::new(false);
static STANDS: AtomicBool = AtomicBool::new(false);
static BROKEN: AtomicBool = AtomicBool::new(false);
static CHOOSING: Mutex<Option<Sender<Chosen>>> = Mutex::new(None);
static CACHE: OnceLock<PathBuf> = OnceLock::new();
static PANIC: Mutex<String> = Mutex::new(String::new());

pub fn ask_frame() {
    call("askFrame", "()V", &[]);
}

pub fn on_ui(job: impl FnOnce() + Send + 'static) {
    JOBS.lock().unwrap_or_else(PoisonError::into_inner).push(Box::new(job));
    ask_frame();
}

pub fn shape(width: u32, height: u32) {
    call("shape", "(II)V", &[JValue::Int(width as jint), JValue::Int(height as jint)]);
}

pub fn turn(way: i32) {
    call("turn", "(I)V", &[JValue::Int(way)]);
}

pub fn scene(scene: i32) {
    call("scene", "(I)V", &[JValue::Int(scene)]);
}

pub fn float() {
    call("floatNow", "()V", &[]);
}

pub fn awake(on: bool) {
    call("awake", "(Z)V", &[JValue::Bool(on.into())]);
}

pub fn brighter(by: f32) -> f32 {
    level("brighter", by)
}

pub fn louder(by: f32) -> f32 {
    level("louder", by)
}

pub fn near() -> i32 {
    const NO: i32 = 2;
    let Some(app) = APP.get() else { return NO };
    let Ok(mut env) = app.vm.attach_current_thread_permanently() else { return NO };
    let mut now = NO;
    let told = env.call_static_method(class(app), "near", "()I", &[]).and_then(|near| {
        now = near.i()?;
        Ok(())
    });
    settle(&mut env, "near", told);
    now
}

pub fn alerts() -> bool {
    answer("alerts")
}

pub fn alerts_blocked() -> bool {
    answer("alertsBlocked")
}

pub fn alert_settings() {
    call("alertSettings", "()V", &[]);
}

pub fn app_settings() {
    call("appSettings", "()V", &[]);
}

pub fn turns() -> bool {
    answer("turns")
}

fn answer(name: &str) -> bool {
    let Some(app) = APP.get() else { return false };
    let Ok(mut env) = app.vm.attach_current_thread_permanently() else { return false };
    let mut yes = false;
    let told = env.call_static_method(class(app), name, "()Z", &[]).and_then(|told| {
        yes = told.z()?;
        Ok(())
    });
    settle(&mut env, name, told);
    yes
}

pub fn alert(alert: &yoru_desktop::phone::Alert) {
    let Some(app) = APP.get() else { return };
    let Ok(mut env) = app.vm.attach_current_thread_permanently() else { return };
    let told = env.with_local_frame(8, |env| -> jni::errors::Result<()> {
        let mut words = Vec::new();
        for text in [&alert.tag, &alert.title, &alert.body, &alert.link, &alert.picture] {
            words.push(env.new_string(text)?);
        }
        let values: Vec<_> = words.iter().map(|text| JValue::Object(text)).collect();
        let five = "(Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;)V";
        env.call_static_method(class(app), "alert", five, &values)?;
        Ok(())
    });
    settle(&mut env, "alert", told);
}

pub fn unalert(tag: &str) {
    call_with("unalert", tag);
}

pub fn push(server: &str) {
    call_with("push", server);
}

pub fn again() {
    work("start-again", || {
        server::stop();
        call("again", "()V", &[]);
    });
}

fn level(name: &str, by: f32) -> f32 {
    let Some(app) = APP.get() else { return 0. };
    let Ok(mut env) = app.vm.attach_current_thread_permanently() else { return 0. };
    let mut now = 0.;
    let told = env.call_static_method(class(app), name, "(F)F", &[JValue::Float(by)]).and_then(|level| {
        now = level.f()?;
        Ok(())
    });
    settle(&mut env, name, told);
    now
}

pub fn playing(now: &yoru_desktop::phone::Playing) {
    let Some(app) = APP.get() else { return };
    let Ok(mut env) = app.vm.attach_current_thread_permanently() else { return };
    let told = env.with_local_frame(8, |env| -> jni::errors::Result<()> {
        let (title, show) = (env.new_string(&now.title)?, env.new_string(&now.show)?);
        let cover = match &now.cover {
            Some(cover) => JObject::from(env.byte_array_from_slice(cover)?),
            None => JObject::null(),
        };
        let values = [
            JValue::Bool(now.open.into()),
            JValue::Bool(now.playing.into()),
            JValue::Bool(now.elsewhere.into()),
            JValue::Long((now.at * 1000.) as i64),
            JValue::Long((now.length * 1000.) as i64),
            JValue::Float(now.speed as f32),
            JValue::Object(&title),
            JValue::Object(&show),
            JValue::Bool(now.previous.into()),
            JValue::Bool(now.next.into()),
            JValue::Object(&cover),
        ];
        let signature = "(ZZZJJFLjava/lang/String;Ljava/lang/String;ZZ[B)V";
        env.call_static_method(class(app), "playing", signature, &values)?;
        Ok(())
    });
    settle(&mut env, "playing", told);
}

fn call_with(name: &str, text: &str) {
    let Some(app) = APP.get() else { return };
    let Ok(mut env) = app.vm.attach_current_thread_permanently() else { return };
    let called = env.with_local_frame(4, |env| -> jni::errors::Result<()> {
        let text = env.new_string(text)?;
        env.call_static_method(class(app), name, "(Ljava/lang/String;)V", &[JValue::Object(&text)])?;
        Ok(())
    });
    settle(&mut env, name, called);
}

pub fn say(text: &str) {
    call_with("say", text);
}

pub fn copy(text: &str) {
    call_with("copy", text);
}

pub fn browse(link: &str) {
    call_with("browse", link);
}

pub fn follow(link: &str) {
    let link = link.to_string();
    work("link-out", move || match server::leads_to(&link) {
        Ok(to) => call_with("signIn", &to),
        Err(err) => {
            warn!("{err}");
            say("This page didn't open. Try again.");
        }
    });
}

pub fn trouble(words: &str) {
    call_with("trouble", words);
}

pub fn serve_again() {
    on_ui(serve_pages);
}

pub fn hand_over(plays: bool, link: &str, title: &str) {
    let Some(app) = APP.get() else { return };
    let Ok(mut env) = app.vm.attach_current_thread_permanently() else { return };
    let told = env.with_local_frame(4, |env| -> jni::errors::Result<()> {
        let (link, title) = (env.new_string(link)?, env.new_string(title)?);
        let ours = plays && !uses_pc();
        let values =
            [JValue::Bool(plays.into()), JValue::Bool(ours.into()), JValue::Object(&link), JValue::Object(&title)];
        env.call_static_method(class(app), "handOver", "(ZZLjava/lang/String;Ljava/lang/String;)V", &values)?;
        Ok(())
    });
    settle(&mut env, "handOver", told);
}

pub fn choose_file() -> Receiver<Chosen> {
    let (send, receive) = oneshot::channel();
    *CHOOSING.lock().unwrap_or_else(PoisonError::into_inner) = Some(send);
    call("openFile", "()V", &[]);
    receive
}

pub fn outgoing() -> std::io::Result<PathBuf> {
    let own = CACHE.get().ok_or(std::io::ErrorKind::NotFound)?.join("outgoing");
    std::fs::create_dir_all(&own)?;
    Ok(own)
}

pub fn save_file(path: &std::path::Path) {
    call_with("saveFile", &path.to_string_lossy());
}

pub fn leave() {
    call("leave", "()V", &[]);
}

pub fn paint(colour: u32, light: bool) {
    call("paint", "(IZ)V", &[JValue::Int(colour as jint), JValue::Bool(light.into())]);
}

pub fn under_make(id: i32, (width, height): (i32, i32), solid: bool) -> Option<NativeWindow> {
    let app = APP.get()?;
    let mut env = app.vm.attach_current_thread_permanently().ok()?;
    let values = [JValue::Int(id), JValue::Int(width), JValue::Int(height), JValue::Bool(solid.into())];
    let made = env
        .with_local_frame(8, |env| {
            let made = env.call_static_method(class(app), "underMake", "(IIIZ)Landroid/view/Surface;", &values)?.l()?;
            Ok(unsafe { NativeWindow::from_surface(env.get_raw().cast(), made.as_raw().cast()) })
        })
        .map_err(|err: jni::errors::Error| settle(&mut env, "underMake", Err(err)));
    made.ok().flatten()
}

pub fn under_lay(id: i32, [left, top, width, height]: [i32; 4], order: i32, shown: bool) {
    let numbers = [id, left, top, width, height, order].map(JValue::Int);
    let mut values = numbers.to_vec();
    values.push(JValue::Bool(shown.into()));
    call("underLay", "(IIIIIIZ)V", &values);
}

pub fn under_drop(id: i32) {
    call("underDrop", "(I)V", &[JValue::Int(id)]);
}

pub fn buzz() {
    call("buzz", "()V", &[]);
}

pub fn raise() {
    call("raise", "()V", &[]);
}

pub fn pasted() -> Option<String> {
    let app = APP.get()?;
    let mut env = app.vm.attach_current_thread_permanently().ok()?;
    let mut held = String::new();
    let read = env.with_local_frame(4, |env| -> jni::errors::Result<()> {
        let text = env.call_static_method(class(app), "pasted", "()Ljava/lang/String;", &[])?.l()?;
        held = env.get_string(&JString::from(text))?.into();
        Ok(())
    });
    settle(&mut env, "pasted", read);
    Some(held).filter(|held| !held.is_empty())
}

pub fn field(there: bool, text: &str, from: usize, to: usize, secret: bool) {
    let Some(app) = APP.get() else { return };
    let Ok(mut env) = app.vm.attach_current_thread_permanently() else { return };
    let told = env.with_local_frame(4, |env| -> jni::errors::Result<()> {
        let text = env.new_string(text)?;
        let values = [
            JValue::Bool(there.into()),
            JValue::Object(&text),
            JValue::Int(from as jint),
            JValue::Int(to as jint),
            JValue::Bool(secret.into()),
        ];
        env.call_static_method(class(app), "field", "(ZLjava/lang/String;IIZ)V", &values)?;
        Ok(())
    });
    settle(&mut env, "field", told);
}

fn call(name: &str, signature: &str, values: &[JValue]) {
    let Some(app) = APP.get() else { return };
    let Ok(mut env) = app.vm.attach_current_thread_permanently() else { return };
    let called = env.call_static_method(class(app), name, signature, values).map(drop);
    settle(&mut env, name, called);
}

fn class(app: &App) -> &JClass<'static> {
    <&JClass>::from(app.main.as_obj())
}

fn settle(env: &mut JNIEnv, name: &str, result: jni::errors::Result<()>) {
    if let Err(err) = result {
        error!("Main.{name} failed: {err}");
        if env.exception_check().unwrap_or(false) {
            let _ = env.exception_describe();
            let _ = env.exception_clear();
        }
    }
}

fn guard<T: Default>(name: &str, work: impl FnOnce() -> T) -> T {
    catch_unwind(AssertUnwindSafe(work)).unwrap_or_else(|_| {
        error!("{name} panicked");
        broke();
        T::default()
    })
}

pub fn broke() {
    if !STANDS.load(Ordering::Relaxed) {
        trouble(&last_panic());
        return;
    }
    if ui::is_here() && !BROKEN.swap(true, Ordering::Relaxed) {
        let said = last_panic();
        if yoru_desktop::phone::comes_back(&said) {
            again();
        } else {
            trouble(&said);
        }
    }
}

fn last_panic() -> String {
    let said = PANIC.lock().unwrap_or_else(PoisonError::into_inner).clone();
    if said.is_empty() { "Yoru stopped without saying why.".into() } else { said }
}

fn text(env: &mut JNIEnv, value: &JString) -> String {
    env.get_string(value).map(String::from).unwrap_or_default()
}

fn log_panics() {
    std::panic::set_hook(Box::new(|panic| {
        error!("{panic}");
        *PANIC.lock().unwrap_or_else(PoisonError::into_inner) = panic.to_string();
    }));
}

fn log_errors() -> std::io::Result<()> {
    let mut ends = [0; 2];
    if unsafe { libc::pipe2(ends.as_mut_ptr(), libc::O_CLOEXEC) } != 0 {
        return Err(std::io::Error::last_os_error());
    }
    let (reads, writes) = unsafe { (File::from_raw_fd(ends[0]), File::from_raw_fd(ends[1])) };
    let read = move || {
        let mut lines = BufReader::new(reads);
        let mut line = Vec::new();
        while lines.read_until(b'\n', &mut line).is_ok_and(|length| length > 0) {
            warn!("{}", String::from_utf8_lossy(&line).trim_end());
            line.clear();
        }
    };
    std::thread::Builder::new().name("error-lines".into()).stack_size(256 << 10).spawn(read)?;
    if unsafe { libc::dup2(writes.as_raw_fd(), libc::STDERR_FILENO) } < 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}

fn start(env: &mut JNIEnv, main: &JClass, app: &JObject) -> jni::errors::Result<bool> {
    if APP.get().is_some() {
        return Ok(false);
    }
    let vm = env.get_java_vm()?;
    let context = env.new_global_ref(app)?;
    unsafe {
        ndk_context::initialize_android_context(vm.get_java_vm_pointer().cast(), context.as_obj().as_raw().cast())
    };
    std::mem::forget(context);
    let main = env.new_global_ref(main)?;
    Ok(APP.set(App { vm, main }).is_ok())
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_app_yoru_phone_Main_begin<'a>(
    mut env: JNIEnv<'a>,
    main: JClass<'a>,
    app: JObject<'a>,
    files: JString<'a>,
    native: JString<'a>,
    zone: JString<'a>,
) -> JString<'a> {
    android_logger::init_once(
        android_logger::Config::default().with_tag("Yoru").with_max_level(log::LevelFilter::Info),
    );
    log_panics();
    let begun = catch_unwind(AssertUnwindSafe(|| {
        match start(&mut env, &main, &app) {
            Ok(true) => {}
            Ok(false) => return Ok(()),
            Err(err) => return Err(format!("Android refused the start: {err}")),
        }
        if let Err(err) = log_errors() {
            error!("error lines stay unseen: {err}");
        }
        let files = PathBuf::from(text(&mut env, &files));
        let native = PathBuf::from(text(&mut env, &native));
        let zone = text(&mut env, &zone);
        info!("files {}, programs {}, time zone {zone}", files.display(), native.display());
        let cache = files.with_file_name("cache");
        let _ = std::fs::remove_dir_all(cache.join("outgoing"));
        let _ = CACHE.set(cache);
        server::begin(server::Home::inside(&native, &files, zone), server_lost, hold_key);
        ui::begin().map_err(|err| format!("{err:#}"))
    }));
    let trouble = begun.unwrap_or_else(|_| Err(last_panic())).err().unwrap_or_default();
    if !trouble.is_empty() {
        error!("the app did not start: {trouble}");
    }
    env.new_string(trouble).unwrap_or_default()
}

fn hold_key(base: &str, key: &str) {
    info!("the key of {base} is {}", if key.is_empty() { "forgotten" } else { "held" });
    yoru_desktop::phone::hold_key(base, key);
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_app_yoru_phone_Main_surface<'a>(
    env: JNIEnv<'a>,
    _: JClass<'a>,
    surface: JObject<'a>,
    width: jint,
    height: jint,
    density: jfloat,
) {
    guard("surface", || {
        let Some(window) = (unsafe { NativeWindow::from_surface(env.get_raw().cast(), surface.as_raw().cast()) })
        else {
            return error!("the page has no window");
        };
        info!("the page is {width}x{height} at {density}");
        ui::attach(window, width.max(1) as u32, height.max(1) as u32, density);
    });
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_app_yoru_phone_Main_surfaceGone(_: JNIEnv, _: JClass) {
    guard("surfaceGone", ui::detach);
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_app_yoru_phone_Main_touch(
    _: JNIEnv,
    _: JClass,
    action: jint,
    pointer: jint,
    x: jfloat,
    y: jfloat,
    time: jlong,
) {
    guard("touch", || ui::touch(action, pointer, x, y, time));
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_app_yoru_phone_Main_scroll(
    _: JNIEnv,
    _: JClass,
    x: jfloat,
    y: jfloat,
    across: jfloat,
    down: jfloat,
) {
    guard("scroll", || ui::scroll(x, y, across, down));
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_app_yoru_phone_Main_rightPress(_: JNIEnv, _: JClass, x: jfloat, y: jfloat) {
    guard("rightPress", || ui::right_press(x, y));
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_app_yoru_phone_Main_keyboard(_: JNIEnv, _: JClass, open: jboolean) {
    guard("keyboard", || ui::keyboard(open != 0));
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_app_yoru_phone_Main_frame(_: JNIEnv, _: JClass) {
    guard("frame", || {
        let jobs = std::mem::take(&mut *JOBS.lock().unwrap_or_else(PoisonError::into_inner));
        for job in jobs {
            guard("job", job);
        }
        ui::frame();
        if ui::stands() {
            STANDS.store(true, Ordering::Relaxed);
        }
    });
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_app_yoru_phone_Main_back(_: JNIEnv, _: JClass) -> jboolean {
    guard("back", ui::back).into()
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_app_yoru_phone_Main_shown(_: JNIEnv, _: JClass, shown: jboolean) {
    guard("shown", || {
        info!("shown {}", shown != 0);
        SHOWN.store(shown != 0, Ordering::Relaxed);
        if shown == 0 {
            ui::left();
        } else {
            ui::returned();
            serve_pages();
        }
        ask_frame();
    });
}

fn serve_pages() {
    if ui::elsewhere() {
        return;
    }
    work("server-start", || {
        let started = server::ready();
        match &started {
            Ok(_) => server::tell_mobile(),
            Err(err) => warn!("{err}"),
        }
        on_ui(move || ui::served(started));
    });
}

fn server_lost(again: bool) {
    if !again {
        on_ui(ui::stopped);
    } else if SHOWN.load(Ordering::Relaxed) {
        on_ui(serve_pages);
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_app_yoru_phone_Main_small(_: JNIEnv, _: JClass, small: jboolean) {
    guard("small", || {
        ui::small(small != 0);
        ask_frame();
    });
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_app_yoru_phone_Main_key<'a>(
    mut env: JNIEnv<'a>,
    _: JClass<'a>,
    name: JString<'a>,
    letter: JString<'a>,
    held: jint,
) {
    guard("key", || {
        let (name, letter) = (text(&mut env, &name), text(&mut env, &letter));
        ui::key(name, letter, held);
    });
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_app_yoru_phone_Main_write<'a>(
    mut env: JNIEnv<'a>,
    _: JClass<'a>,
    from: jint,
    to: jint,
    added: JString<'a>,
    whole: JString<'a>,
    start: jint,
    end: jint,
) {
    guard("write", || {
        let (added, whole) = (text(&mut env, &added), text(&mut env, &whole));
        let at = |place: jint| place.max(0) as usize;
        ui::write(at(from)..at(to).max(at(from)), &added, (whole, at(start), at(end)));
    });
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_app_yoru_phone_Main_select(_: JNIEnv, _: JClass, start: jint, end: jint) {
    guard("select", || {
        let (start, end) = (start.max(0) as usize, end.max(0) as usize);
        ui::select(start.min(end)..start.max(end));
    });
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_app_yoru_phone_Main_restored(_: JNIEnv, _: JClass) {
    guard("restored", ui::restored);
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_app_yoru_phone_Main_comfort(
    env: JNIEnv,
    _: JClass,
    still: jboolean,
    contrast: jboolean,
    text: jfloat,
    width: jint,
    day_clock: jboolean,
    colours: JIntArray,
) {
    guard("comfort", || {
        let mut wallpaper = [0; 7];
        let known = !colours.is_null() && env.get_int_array_region(&colours, 0, &mut wallpaper).is_ok();
        yoru_desktop::phone::comfort(yoru_desktop::phone::Comfort {
            still: still != 0,
            contrast: contrast != 0,
            text: yoru_desktop::phone::fitting_text(text, width as f32),
            day_clock: day_clock != 0,
            wallpaper: known.then(|| wallpaper.map(|colour| colour as u32 & 0xff_ffff)),
            ..Default::default()
        });
    });
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_app_yoru_phone_Main_television<'a>(env: JNIEnv<'a>, _: JClass<'a>) -> JString<'a> {
    let name = guard("television", television).map(|(_, name)| name).unwrap_or_default();
    env.new_string(name).unwrap_or_default()
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_app_yoru_phone_Main_televisionPlays(_: JNIEnv, _: JClass) -> jint {
    guard("televisionPlays", || television().map_or(server::Cast::Over, |(id, _)| server::television(&id)) as jint)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_app_yoru_phone_Main_televisionStops(_: JNIEnv, _: JClass) {
    guard("televisionStops", || {
        if let Some((id, _)) = television() {
            work("tv-stop", move || server::stop_television(&id));
        }
    });
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_app_yoru_phone_Main_handed(_: JNIEnv, _: JClass) -> jint {
    guard("handed", || server::handed() as jint)
}

fn television() -> Option<(String, String)> {
    yoru_desktop::phone::television()
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_app_yoru_phone_Main_run(_: JNIEnv, _: JClass, on: jboolean) {
    guard("run", || {
        ui::run(on != 0);
        ask_frame();
    });
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_app_yoru_phone_Main_seek(_: JNIEnv, _: JClass, to: jlong) {
    guard("seek", || {
        ui::seek(to);
        ask_frame();
    });
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_app_yoru_phone_Main_press(_: JNIEnv, _: JClass, key: jint) {
    guard("press", || {
        ui::press(key);
        ask_frame();
    });
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_app_yoru_phone_Main_mobile(_: JNIEnv, _: JClass, mobile: jboolean) {
    guard("mobile", || {
        server::set_mobile(mobile != 0);
        {
            yoru_desktop::phone::set_mobile(mobile != 0);
            on_ui(ui::network_changed);
        }
        work("mobile", server::tell_mobile);
    });
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_app_yoru_phone_Main_downloads<'a>(env: JNIEnv<'a>, _: JClass<'a>) -> JString<'a> {
    let said = guard("downloads", downloads);
    env.new_string(said).unwrap_or_default()
}

fn downloads() -> String {
    use yoru_desktop::phone::{Goes, copies, saves, uses_pc};

    if let Some((name, percent)) = copies() {
        return format!("moving\n{percent}\n{}\n{name}", if uses_pc() { "" } else { "anywhere" });
    }
    if !uses_pc() {
        return server::downloads();
    }
    let place = |anywhere| if anywhere { "anywhere" } else { "" };
    match saves() {
        None => String::new(),
        Some(Goes::ForWifi) => "waiting\n0\n\nWaits for Wi-Fi".into(),
        Some(Goes::Looking { anywhere }) => format!("looking\n0\n{}\nWaiting for the PC", place(anywhere)),
        Some(Goes::Saving { words, percent, anywhere }) => format!("moving\n{percent}\n{}\n{words}", place(anywhere)),
    }
}

fn uses_pc() -> bool {
    yoru_desktop::phone::uses_pc()
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_app_yoru_phone_Main_check(_: JNIEnv, _: JClass, show: jboolean) -> jboolean {
    guard("check", || check(show != 0)).into()
}

fn check(show: bool) -> bool {
    use yoru_desktop::phone;

    if !phone::uses_pc()
        && let Err(err) = server::ready()
    {
        error!("{err}");
        return false;
    }
    let base = server::whereabouts().map(|(base, _)| base).unwrap_or_default();
    phone::check_alerts(&base, show)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_app_yoru_phone_Main_link<'a>(mut env: JNIEnv<'a>, _: JClass<'a>, link: JString<'a>) {
    let link = text(&mut env, &link);
    guard("link", || {
        ui::link(link);
        ask_frame();
    });
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_app_yoru_phone_Main_pushed<'a>(
    mut env: JNIEnv<'a>,
    _: JClass<'a>,
    endpoint: JString<'a>,
    point: JString<'a>,
    auth: JString<'a>,
) {
    let [endpoint, point, auth] = [endpoint, point, auth].map(|value| text(&mut env, &value));
    work("pushed", move || match yoru_desktop::phone::pushed(&endpoint, &point, &auth) {
        Ok(()) => info!("the PC sends its alerts here"),
        Err(err) => warn!("the PC didn't take this phone's push address: {err}"),
    });
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_app_yoru_phone_Main_serve(_: JNIEnv, _: JClass) -> jboolean {
    let served = guard("serve", || uses_pc() || server::ready().map_err(|err| error!("{err}")).is_ok());
    served.into()
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_app_yoru_phone_Main_picked<'a>(
    mut env: JNIEnv<'a>,
    _: JClass<'a>,
    path: JString<'a>,
    trouble: JString<'a>,
) {
    guard("picked", || {
        let (path, trouble) = (text(&mut env, &path), text(&mut env, &trouble));
        let chosen = match (path.is_empty(), trouble.is_empty()) {
            (false, _) => Ok(Some(vec![PathBuf::from(path)])),
            (true, true) => Ok(None),
            (true, false) => Err(anyhow::anyhow!(trouble)),
        };
        let asked = CHOOSING.lock().unwrap_or_else(PoisonError::into_inner).take();
        if let Some(asked) = asked {
            on_ui(move || {
                let _ = asked.send(chosen);
            });
        }
    });
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_app_yoru_phone_Main_end(_: JNIEnv, _: JClass) {
    guard("end", || work("server-stop", server::stop));
}

fn work(name: &str, job: impl FnOnce() + Send + 'static) {
    if let Err(err) = std::thread::Builder::new().name(name.into()).spawn(job) {
        error!("{name} did not start: {err}");
    }
}
