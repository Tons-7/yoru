use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{LazyLock, Mutex, OnceLock, PoisonError};
use std::time::Instant;

use jni::objects::{GlobalRef, JClass, JObject, JString, JValue};
use jni::sys::{jboolean, jfloat, jint, jlong};
use jni::{JNIEnv, JavaVM};
use log::{error, info, warn};
use ndk::native_window::NativeWindow;

use crate::news::{News, Told};
use crate::{film, server, ui};

const FILM: jint = 0;
const TITLES: jint = 1;
const CONTROLS: jint = 2;

pub const BACK: i32 = 1;
pub const FORWARD: i32 = 2;
pub const NEXT: i32 = 3;
pub const PREVIOUS: i32 = 4;

type Job =Box<dyn FnOnce() + Send>;

struct App {
    vm: JavaVM,
    main: GlobalRef,
}

static APP: OnceLock<App> = OnceLock::new();
static JOBS: Mutex<Vec<Job>> = Mutex::new(Vec::new());
static TITLE: Mutex<String> = Mutex::new(String::new());
static PICK: AtomicU64 = AtomicU64::new(0);
static SEEN_OPEN: AtomicBool = AtomicBool::new(false);
static SHOWN: AtomicBool = AtomicBool::new(false);
static TOLD: LazyLock<Mutex<Told>> = LazyLock::new(Mutex::default);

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

#[cfg(feature = "app")]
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

#[cfg(feature = "app")]
pub fn alerts() -> bool {
    answer("alerts")
}

#[cfg(feature = "app")]
pub fn turns() -> bool {
    answer("turns")
}

#[cfg(feature = "app")]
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

#[cfg(feature = "app")]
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

#[cfg(feature = "app")]
pub fn unalert(tag: &str) {
    call_with("unalert", tag);
}

#[cfg(feature = "app")]
pub fn push(server: &str) {
    call_with("push", server);
}

#[cfg(feature = "app")]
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

#[cfg(feature = "app")]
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
            JValue::Long((now.at * 1000.) as i64),
            JValue::Long((now.length * 1000.) as i64),
            JValue::Float(now.speed as f32),
            JValue::Object(&title),
            JValue::Object(&show),
            JValue::Bool(now.previous.into()),
            JValue::Bool(now.next.into()),
            JValue::Object(&cover),
        ];
        let signature = "(ZZJJFLjava/lang/String;Ljava/lang/String;ZZ[B)V";
        env.call_static_method(class(app), "playing", signature, &values)?;
        Ok(())
    });
    settle(&mut env, "playing", told);
}

pub fn fade(strength: f32) {
    call("fade", "(F)V", &[JValue::Float(strength)]);
}

pub fn title() -> String {
    TITLE.lock().unwrap_or_else(PoisonError::into_inner).clone()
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

pub fn field(there: bool, text: &str, from: usize, to: usize) {
    let Some(app) = APP.get() else { return };
    let Ok(mut env) = app.vm.attach_current_thread_permanently() else { return };
    let told = env.with_local_frame(4, |env| -> jni::errors::Result<()> {
        let text = env.new_string(text)?;
        let values = [
            JValue::Bool(there.into()),
            JValue::Object(&text),
            JValue::Int(from as jint),
            JValue::Int(to as jint),
        ];
        env.call_static_method(class(app), "field", "(ZLjava/lang/String;II)V", &values)?;
        Ok(())
    });
    settle(&mut env, "field", told);
}

fn tell(news: &News) {
    let Some(app) = APP.get() else { return };
    let Ok(mut env) = app.vm.attach_current_thread_permanently() else { return };
    let told = env.with_local_frame(4, |env| -> jni::errors::Result<()> {
        let title = env.new_string(&news.title)?;
        let values = [
            JValue::Bool(news.open.into()),
            JValue::Bool(news.playing.into()),
            JValue::Bool(news.waiting.into()),
            JValue::Long(news.at),
            JValue::Long(news.length),
            JValue::Object(&title),
        ];
        env.call_static_method(class(app), "news", "(ZZZJJLjava/lang/String;)V", &values)?;
        Ok(())
    });
    settle(&mut env, "news", told);
}

fn now() -> i64 {
    static START: LazyLock<Instant> = LazyLock::new(Instant::now);
    START.elapsed().as_millis() as i64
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
        T::default()
    })
}

fn text(env: &mut JNIEnv, value: &JString) -> String {
    env.get_string(value).map(String::from).unwrap_or_default()
}

fn log_panics() {
    std::panic::set_hook(Box::new(|panic| error!("{panic}")));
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
    fonts: JString<'a>,
    zone: JString<'a>,
) {
    android_logger::init_once(
        android_logger::Config::default().with_tag("Yoru").with_max_level(log::LevelFilter::Info),
    );
    guard("begin", || {
        match start(&mut env, &main, &app) {
            Ok(true) => {}
            Ok(false) => return,
            Err(err) => return error!("begin failed: {err}"),
        }
        log_panics();
        let files = PathBuf::from(text(&mut env, &files));
        let native = PathBuf::from(text(&mut env, &native));
        let fonts = PathBuf::from(text(&mut env, &fonts));
        let zone = text(&mut env, &zone);
        info!("files {}, programs {}, time zone {zone}", files.display(), native.display());
        server::begin(server::Home::inside(&native, &files, zone));
        ui::begin(fonts);
    });
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_app_yoru_phone_Main_surface<'a>(
    env: JNIEnv<'a>,
    _: JClass<'a>,
    layer: jint,
    surface: JObject<'a>,
    width: jint,
    height: jint,
    density: jfloat,
) {
    guard("surface", || {
        let Some(window) = (unsafe { NativeWindow::from_surface(env.get_raw().cast(), surface.as_raw().cast()) })
        else {
            return error!("layer {layer} has no window");
        };
        info!("layer {layer} is {width}x{height} at {density}");
        match layer {
            FILM => film::set_film(Some(window)),
            TITLES => film::set_titles(Some(window)),
            CONTROLS => ui::attach(window, width.max(1) as u32, height.max(1) as u32, density),
            _ => {}
        }
    });
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_app_yoru_phone_Main_surfaceGone(_: JNIEnv, _: JClass, layer: jint) {
    guard("surfaceGone", || match layer {
        FILM => film::set_film(None),
        TITLES => film::set_titles(None),
        CONTROLS => ui::detach(),
        _ => {}
    });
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
pub extern "system" fn Java_app_yoru_phone_Main_keyboard(_: JNIEnv, _: JClass, open: jboolean) {
    guard("keyboard", || ui::keyboard(open != 0));
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_app_yoru_phone_Main_insets(
    _: JNIEnv,
    _: JClass,
    left: jint,
    top: jint,
    right: jint,
    bottom: jint,
) {
    guard("insets", || ui::insets(left as f32, top as f32, right as f32, bottom as f32));
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_app_yoru_phone_Main_frame(_: JNIEnv, _: JClass, nanos: jlong) {
    guard("frame", || {
        let jobs = std::mem::take(&mut *JOBS.lock().unwrap_or_else(PoisonError::into_inner));
        for job in jobs {
            guard("job", job);
        }
        ui::frame(nanos);
        let state = film::state();
        let news = News {
            open: state.open,
            playing: state.playing,
            waiting: state.waiting,
            at: state.at_ms,
            length: state.length_ms,
            title: if state.title.is_empty() { title() } else { state.title },
        };
        if TOLD.lock().unwrap_or_else(PoisonError::into_inner).worth(&news, now()) {
            tell(&news);
        }
        let open = state.open || state.trouble.is_some();
        if SEEN_OPEN.swap(open, Ordering::Relaxed) && !open {
            call("left", "()V", &[]);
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
            hide();
        } else {
            film::rest(false);
            if !ui::elsewhere() {
                work("server-start", || {
                    let started = server::ready();
                    match &started {
                        Ok(_) => server::tell_mobile(),
                        Err(err) => warn!("{err}"),
                    }
                    on_ui(move || ui::served(started));
                });
            }
        }
        ask_frame();
    });
}

fn hide() {
    ui::left();
    film::rest(true);
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_app_yoru_phone_Main_small(_: JNIEnv, _: JClass, small: jboolean) {
    guard("small", || {
        ui::small(small != 0);
        ask_frame();
    });
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_app_yoru_phone_Main_isApp(_: JNIEnv, _: JClass) -> jboolean {
    ui::IS_APP.into()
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
        #[cfg(feature = "app")]
        yoru_desktop::phone::set_mobile(mobile != 0);
        work("mobile", server::tell_mobile);
    });
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_app_yoru_phone_Main_downloads<'a>(env: JNIEnv<'a>, _: JClass<'a>) -> JString<'a> {
    let said = guard("downloads", server::downloads);
    env.new_string(said).unwrap_or_default()
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_app_yoru_phone_Main_check(_: JNIEnv, _: JClass, show: jboolean) -> jboolean {
    guard("check", || check(show != 0)).into()
}

#[cfg(feature = "app")]
fn check(show: bool) -> bool {
    use yoru_desktop::phone;

    let base = server::whereabouts().map(|(base, _)| base).unwrap_or_default();
    if !phone::uses_pc() {
        match server::ready() {
            Ok(key) => phone::hold_key(&base, &key),
            Err(err) => {
                error!("{err}");
                return false;
            }
        }
    }
    phone::check_alerts(&base, show)
}

#[cfg(not(feature = "app"))]
fn check(_: bool) -> bool {
    false
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_app_yoru_phone_Main_link<'a>(mut env: JNIEnv<'a>, _: JClass<'a>, link: JString<'a>) {
    let link = text(&mut env, &link);
    guard("link", || {
        #[cfg(feature = "app")]
        ui::link(link);
        #[cfg(not(feature = "app"))]
        info!("{link} has no page here");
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
    work("pushed", move || {
        #[cfg(feature = "app")]
        match yoru_desktop::phone::pushed(&endpoint, &point, &auth) {
            Ok(()) => info!("the PC sends its alerts here"),
            Err(err) => warn!("the PC didn't take this phone's push address: {err}"),
        }
        #[cfg(not(feature = "app"))]
        drop((endpoint, point, auth));
    });
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_app_yoru_phone_Main_serve(_: JNIEnv, _: JClass) -> jboolean {
    let served = guard("serve", || server::ready().map_err(|err| error!("{err}")).is_ok());
    served.into()
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_app_yoru_phone_Main_play<'a>(
    mut env: JNIEnv<'a>,
    _: JClass<'a>,
    path: JString<'a>,
    title: JString<'a>,
) {
    guard("play", || {
        let path = text(&mut env, &path);
        *TITLE.lock().unwrap_or_else(PoisonError::into_inner) = text(&mut env, &title);
        let pick = PICK.fetch_add(1, Ordering::Relaxed) + 1;
        film::close();
        SEEN_OPEN.store(false, Ordering::Relaxed);
        work("film-open", move || {
            let (address, pass) = server::stream(&path).unwrap_or_else(|err| {
                warn!("{err}");
                say("Playing without the server.");
                (path.clone(), String::new())
            });
            on_ui(move || {
                if PICK.load(Ordering::Relaxed) == pick {
                    info!("opening {address}");
                    film::open(address, pass, move || {
                        let wanted = PICK.load(Ordering::Relaxed) == pick;
                        wanted.then(|| server::stream(&path).unwrap_or_else(|_| (path.clone(), String::new())))
                    });
                    if !SHOWN.load(Ordering::Relaxed) {
                        hide();
                    }
                    ask_frame();
                }
            });
        });
    });
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_app_yoru_phone_Main_close(_: JNIEnv, _: JClass) {
    guard("close", || {
        PICK.fetch_add(1, Ordering::Relaxed);
        SEEN_OPEN.store(false, Ordering::Relaxed);
        film::close();
        ask_frame();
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
