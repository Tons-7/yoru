use std::env;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};
use std::process::Command;

const LIBRARIES: [&str; 5] = ["avutil", "swresample", "swscale", "avcodec", "avformat"];
const CODEC_SERIES: &str = "63";
const DOWNLOADED: &str = "../internal/deps/sources.go";

const CHECK_ONLY: &str = "YORU_CHECK_ONLY";
const ICONS: &str = "assets/icons";
const ICON: &str = "assets/yoru.ico";
const VENDOR: &str = "native/vendor";
const SETTINGS: &str = "native/ass";

const FREETYPE: [&str; 16] = [
    "autofit/autofit.c",
    "base/ftbase.c",
    "base/ftdebug.c",
    "base/ftinit.c",
    "base/ftmm.c",
    "base/ftsystem.c",
    "base/fttype1.c",
    "cff/cff.c",
    "cid/type1cid.c",
    "gzip/ftgzip.c",
    "psaux/psaux.c",
    "pshinter/pshinter.c",
    "psnames/psnames.c",
    "sfnt/sfnt.c",
    "truetype/truetype.c",
    "type1/type1.c",
];

const HARFBUZZ_WITHOUT: [&str; 15] = [
    "HB_NO_BITMAP",
    "HB_NO_BUFFER_MESSAGE",
    "HB_NO_BUFFER_SERIALIZE",
    "HB_NO_BUFFER_VERIFY",
    "HB_NO_CFF",
    "HB_NO_COLOR",
    "HB_NO_DRAW",
    "HB_NO_GETENV",
    "HB_NO_MATH",
    "HB_NO_META",
    "HB_NO_MMAP",
    "HB_NO_NAME",
    "HB_NO_OPEN",
    "HB_NO_PAINT",
    "HB_NO_STYLE",
];

const PHONE_FONTS: &str = "../phone/native/fonts.c";
const FONT_FINDERS: [&str; 3] = ["ass_directwrite.c", "ass_coretext.c", "ass_fontconfig.c"];

fn has_headers(folder: &Path) -> bool {
    folder.join("include/libavcodec/avcodec.h").is_file()
}

struct Ffmpeg {
    headers: PathBuf,
    libraries: PathBuf,
    programs: PathBuf,
}

impl Ffmpeg {
    fn inside(folder: &Path) -> Self {
        Self { headers: folder.join("include"), libraries: folder.join("lib"), programs: folder.join("bin") }
    }
}

fn ffmpeg() -> Ffmpeg {
    if let Some(folder) = env::var_os("YORU_FFMPEG").map(PathBuf::from) {
        assert!(has_headers(&folder), "YORU_FFMPEG has no FFmpeg headers: {}", folder.display());
        return Ffmpeg::inside(&folder);
    }
    if !target_is("CARGO_CFG_TARGET_OS", "windows") {
        return installed_ffmpeg();
    }
    let path = env::var_os("PATH").unwrap_or_default();
    let folder = env::split_paths(&path)
        .filter_map(|bin| bin.parent().map(Path::to_path_buf))
        .find(|folder| has_headers(folder))
        .expect("FFmpeg with libraries is missing. Install it (winget install Gyan.FFmpeg.Shared) or set YORU_FFMPEG");
    Ffmpeg::inside(&folder)
}

fn fits_the_player(headers: &Path, files: &[String]) {
    let header = headers.join("libavcodec/version_major.h");
    let text = std::fs::read_to_string(&header).unwrap_or_else(|why| panic!("{}: {why}", header.display()));
    let series =
        text.lines().find_map(|line| line.strip_prefix("#define LIBAVCODEC_VERSION_MAJOR")).unwrap_or_default();
    assert!(
        series.trim() == CODEC_SERIES,
        "{} has libavcodec {}, and Yoru downloads {CODEC_SERIES}. Set YORU_FFMPEG to the folder of FFmpeg 9.1",
        headers.display(),
        series.trim()
    );
    let Ok(sources) = std::fs::read_to_string(DOWNLOADED) else { return };
    println!("cargo:rerun-if-changed={DOWNLOADED}");
    let listed = sources.lines().find(|line| line.trim_start().starts_with("PlayerFiles ")).expect("PlayerFiles");
    for file in files {
        assert!(listed.contains(&format!("\"{file}\"")), "Yoru doesn't download {file}; {DOWNLOADED} lists{listed}");
    }
}

fn package_config(ask: &str) -> Option<String> {
    let tool = env::var_os("PKG_CONFIG").unwrap_or_else(|| "pkg-config".into());
    let told = Command::new(tool).args([ask, "libavcodec"]).output().ok().filter(|told| told.status.success())?;
    String::from_utf8(told.stdout).ok().map(|text| text.trim().to_string())
}

fn installed_ffmpeg() -> Ffmpeg {
    println!("cargo:rerun-if-env-changed=PKG_CONFIG");
    println!("cargo:rerun-if-env-changed=PKG_CONFIG_PATH");
    let missing = "FFmpeg 9.1 is missing. Build it with desktop/pack/ffmpeg.sh and set YORU_FFMPEG to its folder";
    let version = package_config("--modversion").expect(missing);
    let series = version.split('.').next().unwrap_or_default();
    assert!(series == CODEC_SERIES, "{missing}. The installed libavcodec is {version}, not {CODEC_SERIES}");
    let folder = |name| package_config(name).filter(|folder| !folder.is_empty()).map(PathBuf::from).expect(missing);
    let libraries = folder("--variable=libdir");
    Ffmpeg { headers: folder("--variable=includedir"), programs: libraries.clone(), libraries }
}

fn find_at_run_time(libraries: &Path) {
    let apple = target_is("CARGO_CFG_TARGET_VENDOR", "apple");
    let packed = if apple { "@executable_path/../Frameworks" } else { "$ORIGIN/lib" };
    println!("cargo:rustc-link-arg=-Wl,-rpath,{packed}");
    if target_is("PROFILE", "debug") {
        println!("cargo:rustc-link-arg=-Wl,-rpath,{}", libraries.display());
    }
}

fn library_file(bin: &Path, name: &str) -> String {
    let start = format!("{name}-");
    std::fs::read_dir(bin)
        .expect("the FFmpeg bin folder")
        .flatten()
        .filter_map(|entry| entry.file_name().into_string().ok())
        .find(|file| file.starts_with(&start) && file.ends_with(".dll"))
        .unwrap_or_else(|| panic!("{name} is missing from {}", bin.display()))
}

fn link_file(from: &Path, to: &Path, name: &str, file: &str) {
    let target = env::var("TARGET").expect("TARGET");
    let machine = if target.starts_with("aarch64") { "/machine:arm64" } else { "/machine:x64" };
    let names = from.join(file.replace(".dll", ".def"));
    let mut tool = cc::windows_registry::find(&target, "lib.exe").expect("lib.exe from Visual Studio");
    let done = tool
        .arg("/nologo")
        .arg(machine)
        .arg(format!("/def:{}", names.display()))
        .arg(format!("/name:{file}"))
        .arg(format!("/out:{}", to.join(format!("{name}.lib")).display()))
        .output()
        .expect("lib.exe runs");
    assert!(done.status.success(), "{name}: {}", String::from_utf8_lossy(&done.stdout));
}

fn target_is(what: &str, value: &str) -> bool {
    env::var(what).as_deref() == Ok(value)
}

fn on_android() -> bool {
    target_is("CARGO_CFG_TARGET_OS", "android")
}

fn inside(folder: &Path) -> Vec<PathBuf> {
    let mut found: Vec<_> = std::fs::read_dir(folder)
        .unwrap_or_else(|error| panic!("{}: {error}", folder.display()))
        .flatten()
        .map(|entry| entry.path())
        .collect();
    found.sort();
    found
}

fn sources(folder: &str) -> Vec<PathBuf> {
    let mut found = inside(&Path::new(VENDOR).join(folder));
    found.retain(|file| file.extension().is_some_and(|kind| kind == "c"));
    found
}

fn library() -> cc::Build {
    let mut build = cc::Build::new();
    build.warnings(false).opt_level(2).debug(false).cargo_metadata(false).include(SETTINGS);
    build.flag_if_supported("/w").flag_if_supported("-w");
    build
}

fn freetype_settings(build: &mut cc::Build) {
    build
        .define("FT_CONFIG_OPTIONS_H", "<ftoption.h>")
        .define("FT_CONFIG_MODULES_H", "<ftmodule.h>")
        .include(format!("{VENDOR}/freetype/include"));
}

fn freetype() -> cc::Build {
    let mut build = library();
    freetype_settings(&mut build);
    build
        .std("c11")
        .define("FT2_BUILD_LIBRARY", None)
        .files(FREETYPE.map(|file| format!("{VENDOR}/freetype/src/{file}")));
    build
}

fn fribidi() -> cc::Build {
    let mut build = library();
    for name in ["HAVE_STDLIB_H", "HAVE_STRING_H", "HAVE_STRINGIZE", "STDC_HEADERS"] {
        build.define(name, "1");
    }
    build
        .std("c11")
        .define("FRIBIDI_LIB_STATIC", None)
        .include(format!("{VENDOR}/fribidi/lib"))
        .files(sources("fribidi/lib"));
    build
}

fn harfbuzz() -> cc::Build {
    let mut build = library();
    build.cpp(true).std("c++17").define("NDEBUG", None);
    if !target_is("CARGO_CFG_TARGET_ENV", "msvc") {
        build.flag("-fno-exceptions").flag("-fno-rtti").flag("-fno-threadsafe-statics").define("HAVE_PTHREAD", "1");
    }
    for name in HARFBUZZ_WITHOUT {
        build.define(name, None);
    }
    build.file(format!("{VENDOR}/harfbuzz/src/harfbuzz.cc"));
    build
}

fn libass_settings() -> cc::Build {
    let mut build = library();
    freetype_settings(&mut build);
    if !target_is("CARGO_CFG_TARGET_ENV", "msvc") {
        build.define("_GNU_SOURCE", None).flag("-fno-math-errno");
    }
    build
        .std("c11")
        .define("FRIBIDI_LIB_STATIC", None)
        .include(format!("{VENDOR}/libass"))
        .include(format!("{VENDOR}/libass/libass"))
        .include(format!("{VENDOR}/fribidi/lib"))
        .include(format!("{VENDOR}/harfbuzz/src"));
    build
}

fn libass() -> cc::Build {
    let finder = if target_is("CARGO_CFG_TARGET_OS", "windows") {
        "ass_directwrite.c"
    } else if target_is("CARGO_CFG_TARGET_VENDOR", "apple") {
        "ass_coretext.c"
    } else {
        "ass_fontconfig.c"
    };
    let mut files = sources("libass/libass");
    files.retain(|file| file.ends_with(finder) || !FONT_FINDERS.iter().any(|other| file.ends_with(other)));
    files.extend(sources("libass/libass/c"));
    if on_android() {
        files.retain(|file| !file.ends_with(finder));
        files.push(PHONE_FONTS.into());
    }
    let (allocating, others): (Vec<_>, _) = files.into_iter().partition(|file| file.ends_with("ass_utils.c"));
    let limited = libass_settings().define("YORU_LIMIT_MEMORY", None).files(allocating).compile_intermediates();
    let mut build = libass_settings();
    build.files(others).objects(limited);
    build
}

fn note(folder: &Path, into: &mut DefaultHasher) {
    for entry in inside(folder) {
        if entry.is_dir() {
            note(&entry, into);
        } else if let Ok(about) = entry.metadata() {
            (&entry, about.len(), about.modified().ok()).hash(into);
        }
    }
}

fn compile_once(made: &Path, name: &str, from: &[&str], build: fn() -> cc::Build) {
    let mut hasher = DefaultHasher::new();
    include_str!("build.rs").hash(&mut hasher);
    note(Path::new(SETTINGS), &mut hasher);
    for folder in from {
        note(&Path::new(VENDOR).join(folder), &mut hasher);
    }
    if on_android()
        && let Ok(about) = std::fs::metadata(PHONE_FONTS)
    {
        (PHONE_FONTS, about.len(), about.modified().ok()).hash(&mut hasher);
    }
    let state = format!("{:016x}", hasher.finish());
    let stamp = made.join(format!("{name}.stamp"));
    if std::fs::read_to_string(&stamp).is_ok_and(|before| before == state) {
        return;
    }
    build().compile(name);
    std::fs::write(&stamp, state).expect("a stamp in OUT_DIR");
}

fn titles(made: &Path) {
    let mut build = cc::Build::new();
    freetype_settings(&mut build);
    build
        .file("native/titles.c")
        .include(SETTINGS)
        .include(format!("{VENDOR}/libass/libass"))
        .std("c17")
        .warnings(false)
        .compile("yoru_titles");
    let whole = ["libass", "fribidi", "harfbuzz", "freetype"];
    std::thread::scope(|scope| {
        scope.spawn(|| compile_once(made, "yoru_ass", &whole, libass));
        scope.spawn(|| compile_once(made, "yoru_harfbuzz", &["harfbuzz"], harfbuzz));
        scope.spawn(|| compile_once(made, "yoru_fribidi", &["fribidi"], fribidi));
        scope.spawn(|| compile_once(made, "yoru_freetype", &["freetype"], freetype));
    });
    println!("cargo:rustc-link-search=native={}", made.display());
    for name in ["yoru_ass", "yoru_harfbuzz", "yoru_fribidi", "yoru_freetype"] {
        println!("cargo:rustc-link-lib=static={name}");
    }
    if target_is("CARGO_CFG_TARGET_OS", "windows") {
        println!("cargo:rustc-link-lib=dylib=gdi32");
        println!("cargo:rustc-link-lib=dylib=user32");
    } else if target_is("CARGO_CFG_TARGET_VENDOR", "apple") {
        println!("cargo:rustc-link-lib=framework=CoreText");
        println!("cargo:rustc-link-lib=framework=CoreFoundation");
        println!("cargo:rustc-link-lib=dylib=c++");
    } else if on_android() {
        println!("cargo:rerun-if-changed={PHONE_FONTS}");
        println!("cargo:rustc-link-lib=dylib=m");
    } else {
        println!("cargo:rustc-link-lib=dylib=fontconfig");
        println!("cargo:rustc-link-lib=dylib=m");
    }
}

fn icons(made: &Path) {
    println!("cargo:rerun-if-changed={ICONS}");
    let here = env::current_dir().expect("the app's folder");
    let mut files = inside(Path::new(ICONS));
    files.retain(|file| file.extension().is_some_and(|kind| kind == "svg"));
    let lines: String = files
        .iter()
        .map(|file| {
            let name = file.file_stem().and_then(|name| name.to_str()).expect("a plain icon name");
            format!("(\"icons/{name}.svg\", include_bytes!({:?})),\n", here.join(file))
        })
        .collect();
    std::fs::write(made.join("icons.rs"), format!("const ICONS: &[(&str, &[u8])] = &[\n{lines}];\n"))
        .expect("the icon list in OUT_DIR");
}

fn sharp_shaders() -> Vec<(String, String)> {
    let shader = |entry: &str, wide: usize, layers: usize, weights: usize, calm: usize| {
        let colors = if wide == 2 { 3 } else { 1 };
        let settings = [("WIDE", wide), ("LAYERS", layers), ("WEIGHTS", weights), ("COLORS", colors), ("CALM", calm)];
        let text = settings.map(|(name, value)| format!("#define {name} {value}\n")).concat();
        (format!("{entry}/{wide}/{layers}/{weights}/{calm}"), text)
    };
    let mut all: Vec<_> = ["resize", "shrink", "brightest_across", "brightest_down", "lines_across", "lines_down"]
        .map(|entry| shader(entry, 1, 1, 1, 0))
        .into();
    for wide in [1, 2] {
        let colors = if wide == 2 { 3 } else { 1 };
        all.push(shader("begin", wide, 1, 28 * wide, 0));
        all.push(shader("think", wide, wide, 72 * wide * wide + wide, 0));
        for calm in [0, 1] {
            all.push(shader("restore", wide, 7 * wide, 7 * wide * 8 + 1, calm));
            all.push(shader("grow", wide, 7 * wide, 7 * wide * colors * 8 + colors, calm));
        }
    }
    all
}

#[cfg(windows)]
fn shader(name: &str, text: &str, entry: &str, model: &str) -> Vec<u8> {
    use std::ffi::{CString, c_char, c_void};
    use std::ptr::null;

    #[repr(C)]
    struct Blob {
        calls: *const BlobCalls,
    }

    #[repr(C)]
    struct BlobCalls {
        base: [usize; 3],
        start: unsafe extern "system" fn(*mut Blob) -> *const u8,
        length: unsafe extern "system" fn(*mut Blob) -> usize,
    }

    #[link(name = "d3dcompiler_47", kind = "raw-dylib")]
    unsafe extern "system" {
        fn D3DCompile(
            text: *const c_void,
            length: usize,
            name: *const c_char,
            defines: *const c_void,
            include: *const c_void,
            entry: *const c_char,
            model: *const c_char,
            flags: u32,
            effects: u32,
            code: *mut *mut Blob,
            trouble: *mut *mut Blob,
        ) -> i32;
    }

    const BEST: u32 = 1 << 15;
    let [entry, model] = [entry, model].map(|word| CString::new(word).expect("a plain word"));
    let (mut code, mut trouble) = (std::ptr::null_mut(), std::ptr::null_mut());
    let bytes = |blob: *mut Blob| unsafe {
        if blob.is_null() {
            return Vec::new();
        }
        let calls = &*(*blob).calls;
        std::slice::from_raw_parts((calls.start)(blob), (calls.length)(blob)).to_vec()
    };
    let told = unsafe {
        D3DCompile(
            text.as_ptr().cast(),
            text.len(),
            null(),
            null(),
            null(),
            entry.as_ptr(),
            model.as_ptr(),
            BEST,
            0,
            &mut code,
            &mut trouble,
        )
    };
    assert!(told >= 0, "the shader {name}: {}", String::from_utf8_lossy(&bytes(trouble)));
    bytes(code)
}

#[cfg(not(windows))]
fn shader(_: &str, _: &str, _: &str, _: &str) -> Vec<u8> {
    Vec::new()
}

fn shaders(made: &Path) {
    if !target_is("CARGO_CFG_TARGET_OS", "windows") || env::var_os("CARGO_FEATURE_CROSS").is_some() {
        return;
    }
    let read = |name: &str| {
        let file = format!("src/video/{name}.hlsl");
        println!("cargo:rerun-if-changed={file}");
        std::fs::read_to_string(&file).unwrap_or_else(|why| panic!("{file}: {why}"))
    };
    let [film, light, brighter, caption, soften, letters, sharp] =
        ["film", "light", "brighter", "caption", "soften", "letters", "sharp"].map(read);
    let light = film.clone() + &light;
    let brighter = light.clone() + &brighter;
    let (corner, color, sum) = ("vs_5_0", "ps_5_0", "cs_5_0");
    let steps = ["shrink", "blank", "copy", "look", "count", "keep", "spread", "cut", "halve", "heal", "lift", "put"];
    let steps: Vec<_> = [("cover", corner)].into_iter().chain(steps.map(|step| (step, color))).collect();
    let groups: [(&str, &str, &[(&str, &str)]); 6] = [
        ("letters", &letters, &steps),
        ("film", &film, &[("cover", corner), ("color", color), ("fit", color)]),
        ("light", &light, &[("glow", color), ("wide", color), ("finish", color), ("count", sum), ("judge", sum)]),
        ("brighter", &brighter, &[("plain", color), ("compare", color), ("lift", color)]),
        ("caption", &caption, &[("stamp", corner), ("ink", color), ("lay", corner), ("stretch", color)]),
        ("soften", &soften, &[("cover", corner), ("average", color), ("blend", color)]),
    ];
    let mut wanted = Vec::new();
    for (group, text, entries) in groups {
        wanted.extend(entries.iter().map(|(entry, model)| (format!("{group}/{entry}"), text.to_string(), *model)));
    }
    wanted.extend(sharp_shaders().into_iter().map(|(name, start)| (format!("sharp/{name}"), start + &sharp, sum)));
    let folder = made.join("shaders");
    std::fs::create_dir_all(&folder).expect("a shader folder in OUT_DIR");
    let lines: Vec<String> = std::thread::scope(|scope| {
        let running: Vec<_> = wanted
            .iter()
            .map(|(name, text, model)| {
                let file = folder.join(name.replace('/', "-")).with_extension("bin");
                scope.spawn(move || {
                    let entry = name.split('/').nth(1).expect("a shader's entry");
                    std::fs::write(&file, shader(name, text, entry, model)).expect("a shader in OUT_DIR");
                    format!("({name:?}, include_bytes!({file:?})),\n")
                })
            })
            .collect();
        running.into_iter().map(|one| one.join().expect("a finished shader")).collect()
    });
    std::fs::write(made.join("shaders.rs"), format!("&[\n{}]\n", lines.concat())).expect("the shader list in OUT_DIR");
}

fn version() -> String {
    println!("cargo:rerun-if-env-changed=YORU_APP_VERSION");
    let told = env::var("YORU_APP_VERSION").unwrap_or_default();
    let told = if told.is_empty() { env::var("CARGO_PKG_VERSION").expect("a version") } else { told };
    assert!(told.split('.').all(|part| part.parse::<u16>().is_ok()), "a version is numbers with dots: {told}");
    println!("cargo:rustc-env=YORU_APP_VERSION={told}");
    told
}

fn about_the_file(made: &Path, version: &str) {
    println!("cargo:rerun-if-changed={ICON}");
    if !target_is("CARGO_CFG_TARGET_OS", "windows") {
        return;
    }
    let here = env::current_dir().expect("the app's folder");
    let icon = here.join(ICON).display().to_string().replace('\\', "/");
    let mut parts: Vec<u16> = version.split('.').filter_map(|part| part.parse().ok()).collect();
    parts.resize(4, 0);
    let numbers = parts.iter().map(u16::to_string).collect::<Vec<_>>().join(",");
    let words: String = [
        ("CompanyName", "Yoru"),
        ("FileDescription", "Yoru"),
        ("ProductName", "Yoru"),
        ("OriginalFilename", "yoru-desktop.exe"),
        ("FileVersion", version),
        ("ProductVersion", version),
    ]
    .iter()
    .map(|(name, value)| format!("VALUE \"{name}\", \"{value}\\0\"\n"))
    .collect();
    let text = format!(
        "1 ICON \"{icon}\"\n1 VERSIONINFO\nFILEVERSION {numbers}\nPRODUCTVERSION {numbers}\nFILEOS 0x40004\nFILETYPE 0x1\n\
         BEGIN\nBLOCK \"StringFileInfo\"\nBEGIN\nBLOCK \"040904b0\"\nBEGIN\n{words}END\nEND\n\
         BLOCK \"VarFileInfo\"\nBEGIN\nVALUE \"Translation\", 0x409, 1200\nEND\nEND\n"
    );
    let file = made.join("yoru.rc");
    std::fs::write(&file, text).expect("yoru.rc in OUT_DIR");
    embed_resource::compile(&file, embed_resource::NONE).manifest_required().expect("Yoru's icon in the program");
}

fn only_checking() -> bool {
    println!("cargo:rerun-if-env-changed={CHECK_ONLY}");
    let on = target_is(CHECK_ONLY, "1");
    assert!(
        !on || target_is("PROFILE", "debug"),
        "{CHECK_ONLY} leaves out the player, so it is only for cargo check. Unset it to build a release"
    );
    on
}

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=native");
    println!("cargo:rerun-if-env-changed=YORU_FFMPEG");
    let made = PathBuf::from(env::var_os("OUT_DIR").expect("OUT_DIR"));
    icons(&made);
    shaders(&made);
    let version = version();
    if only_checking() {
        println!("cargo:rustc-env=YORU_FFMPEG_FILES=");
        return;
    }
    let ffmpeg = ffmpeg();
    about_the_file(&made, &version);
    let mut player = cc::Build::new();
    if env::var_os("CARGO_FEATURE_CROSS").is_some() {
        player.define("YORU_CROSS", "1");
    }
    player.file("native/av.c").include(&ffmpeg.headers).std("c17").warnings(false).compile("yoru_av");
    titles(&made);
    let msvc = target_is("CARGO_CFG_TARGET_ENV", "msvc");
    if !msvc {
        println!("cargo:rustc-link-search=native={}", ffmpeg.libraries.display());
        if !on_android() {
            find_at_run_time(&ffmpeg.libraries);
        }
    }
    for name in LIBRARIES {
        println!("cargo:rustc-link-lib=dylib={name}");
    }
    if msvc {
        println!("cargo:rustc-link-search=native={}", made.display());
        let files = LIBRARIES.map(|name| library_file(&ffmpeg.programs, name));
        fits_the_player(&ffmpeg.headers, &files);
        for (name, file) in LIBRARIES.iter().zip(&files) {
            link_file(&ffmpeg.libraries, &made, name, file);
            println!("cargo:rustc-link-arg=/DELAYLOAD:{file}");
        }
        println!("cargo:rustc-link-lib=dylib=delayimp");
        println!("cargo:rustc-env=YORU_FFMPEG_FILES={}", files.join(";"));
    }
}
