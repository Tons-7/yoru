use std::env;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};

const LIBRARIES: [&str; 5] = ["avutil", "swresample", "swscale", "avcodec", "avformat"];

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

const FONT_FINDERS: [&str; 3] = ["ass_directwrite.c", "ass_coretext.c", "ass_fontconfig.c"];

fn has_headers(folder: &Path) -> bool {
    folder.join("include/libavcodec/avcodec.h").is_file()
}

fn ffmpeg() -> PathBuf {
    if let Some(folder) = env::var_os("YORU_FFMPEG").map(PathBuf::from) {
        assert!(has_headers(&folder), "YORU_FFMPEG has no FFmpeg headers: {}", folder.display());
        return folder;
    }
    let path = env::var_os("PATH").unwrap_or_default();
    env::split_paths(&path)
        .filter_map(|bin| bin.parent().map(Path::to_path_buf))
        .find(|folder| has_headers(folder))
        .expect("FFmpeg with libraries is missing. Install it (winget install Gyan.FFmpeg.Shared) or set YORU_FFMPEG")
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

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=native");
    println!("cargo:rerun-if-env-changed=YORU_FFMPEG");
    let folder = ffmpeg();
    let made = PathBuf::from(env::var_os("OUT_DIR").expect("OUT_DIR"));
    icons(&made);
    about_the_file(&made, &version());
    cc::Build::new().file("native/av.c").include(folder.join("include")).std("c17").warnings(false).compile("yoru_av");
    titles(&made);
    let msvc = target_is("CARGO_CFG_TARGET_ENV", "msvc");
    if !msvc {
        println!("cargo:rustc-link-search=native={}", folder.join("lib").display());
    }
    for name in LIBRARIES {
        println!("cargo:rustc-link-lib=dylib={name}");
    }
    if msvc {
        println!("cargo:rustc-link-search=native={}", made.display());
        let files = LIBRARIES.map(|name| library_file(&folder.join("bin"), name));
        for (name, file) in LIBRARIES.iter().zip(&files) {
            link_file(&folder.join("lib"), &made, name, file);
            println!("cargo:rustc-link-arg=/DELAYLOAD:{file}");
        }
        println!("cargo:rustc-link-lib=dylib=delayimp");
        println!("cargo:rustc-env=YORU_FFMPEG_FILES={}", files.join(";"));
    }
}
