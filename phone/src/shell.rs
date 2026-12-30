use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock, PoisonError};

use jni::objects::{GlobalRef, JClass, JObject, JString, JValue};
use jni::sys::{jboolean, jfloat, jint, jlong};
use jni::{JNIEnv, JavaVM};
use log::{error, info, warn};
use ndk::native_window::NativeWindow;

use crate::{film, server, ui};

const FILM: jint = 0;
const TITLES: jint = 1;
const CONTROLS: jint = 2;

type Job = Box<dyn FnOnce() + Send>;

struct App {
    vm: JavaVM,
    main: GlobalRef,
}

static APP: OnceLock<App> = OnceLock::new();
static JOBS: Mutex<Vec<Job>> = Mutex::new(Vec::new());
static TITLE: Mutex<String> = Mutex::new(String::new());
static PICK: AtomicU64 = AtomicU64::new(0);
static SEEN_OPEN: AtomicBool = AtomicBool::new(false);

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

pub fn title() -> String {
    TITLE.lock().unwrap_or_else(PoisonError::into_inner).clone()
}

pub fn say(text: &str) {
    let Some(app) = APP.get() else { return };
    let Ok(mut env) = app.vm.attach_current_thread_permanently() else { return };
    let said = env.with_local_frame(4, |env| -> jni::errors::Result<()> {
        let text = env.new_string(text)?;
        env.call_static_method(class(app), "say", "(Ljava/lang/String;)V", &[JValue::Object(&text)])?;
        Ok(())
    });
    settle(&mut env, "say", said);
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
        info!("files {}, programs {}", files.display(), native.display());
        server::begin(server::Home::inside(&native, &files));
        work("server-start", || {
            if let Err(err) = server::ready() {
                warn!("{err}");
            }
        });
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
        if shown == 0 && film::state().open {
            film::play(false);
        }
    });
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
            let source = server::stream(&path).unwrap_or_else(|err| {
                warn!("{err}");
                say("Playing without the server.");
                path
            });
            on_ui(move || {
                if PICK.load(Ordering::Relaxed) == pick {
                    info!("opening {source}");
                    film::open(source);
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
    guard("end", || {
        PICK.fetch_add(1, Ordering::Relaxed);
        SEEN_OPEN.store(false, Ordering::Relaxed);
        film::close();
        work("server-stop", server::stop);
    });
}

fn work(name: &str, job: impl FnOnce() + Send + 'static) {
    if let Err(err) = std::thread::Builder::new().name(name.into()).spawn(job) {
        error!("{name} did not start: {err}");
    }
}
