use std::env;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};

const LIBRARIES: [&str; 5] = ["avformat", "avcodec", "swresample", "swscale", "avutil"];
const MAJOR: &str = "63";
const PROCESSORS: [(&str, u16); 2] = [("aarch64", 183), ("x86_64", 62)];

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

const SYSTEM_FONTS: [&str; 3] = ["ass_directwrite.c", "ass_coretext.c", "ass_fontconfig.c"];

struct Places {
    phone: PathBuf,
    settings: PathBuf,
    vendor: PathBuf,
    made: PathBuf,
    android: bool,
}

fn told(name: &str) -> Option<PathBuf> {
    println!("cargo:rerun-if-env-changed={name}");
    env::var_os(name).filter(|value| !value.is_empty()).map(PathBuf::from)
}

fn has_headers(folder: &Path) -> bool {
    let version = std::fs::read_to_string(folder.join("include/libavcodec/version_major.h")).unwrap_or_default();
    version.lines().any(|line| line.split_whitespace().eq(["#define", "LIBAVCODEC_VERSION_MAJOR", MAJOR]))
}

fn is_for(processor: &str, file: &Path) -> bool {
    let Ok(bytes) = std::fs::read(file) else { return false };
    let Some((_, number)) = PROCESSORS.iter().find(|(name, _)| *name == processor) else { return false };
    bytes.starts_with(b"\x7fELF\x02\x01") && bytes.get(18..20) == Some(&number.to_le_bytes())
}

fn ffmpeg_for_android() -> PathBuf {
    if let Some(folder) = told("YORU_FFMPEG") {
        assert!(has_headers(&folder), "YORU_FFMPEG has no headers of FFmpeg 9: {}", folder.display());
        let processor = env::var("CARGO_CFG_TARGET_ARCH").expect("CARGO_CFG_TARGET_ARCH");
        for name in LIBRARIES {
            let file = folder.join(format!("lib/lib{name}.so"));
            assert!(is_for(&processor, &file), "This is not an Android {processor} library: {}", file.display());
            println!("cargo:rerun-if-changed={}", file.display());
            println!("cargo:rustc-link-lib=dylib={name}");
        }
        println!("cargo:rustc-link-search=native={}", folder.join("lib").display());
        return folder;
    }
    let Some(folder) = told("YORU_FFMPEG_HEADERS") else {
        panic!("The film feature needs FFmpeg for Android. Build it with phone/ffmpeg.sh and set YORU_FFMPEG to it.");
    };
    assert!(has_headers(&folder), "YORU_FFMPEG_HEADERS has no headers of FFmpeg 9: {}", folder.display());
    println!("cargo:warning=Only the headers of FFmpeg are used. This checks the code and cannot be linked.");
    folder
}

fn ffmpeg_for_pc() -> PathBuf {
    let folder = told("YORU_FFMPEG_PC").expect("Set YORU_FFMPEG_PC to the FFmpeg 9.1 of this PC to run the checks");
    assert!(has_headers(&folder), "YORU_FFMPEG_PC has no headers of FFmpeg 9: {}", folder.display());
    println!("cargo:rustc-link-search=native={}", folder.join("lib").display());
    for name in LIBRARIES {
        println!("cargo:rustc-link-lib=dylib={name}");
    }
    folder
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

fn note(folder: &Path, into: &mut DefaultHasher) {
    for entry in inside(folder) {
        if entry.is_dir() {
            note(&entry, into);
        } else if let Ok(about) = entry.metadata() {
            (&entry, about.len(), about.modified().ok()).hash(into);
        }
    }
}

fn has_msvc() -> bool {
    env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc")
}

impl Places {
    fn find() -> Self {
        let here = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
        let phone = here.ancestors().find(|folder| folder.join("native/film.c").is_file()).expect("the phone folder");
        let desktop = phone.parent().expect("the folder above phone").join("desktop/native");
        Self {
            phone: phone.to_path_buf(),
            settings: desktop.join("ass"),
            vendor: desktop.join("vendor"),
            made: PathBuf::from(env::var_os("OUT_DIR").expect("OUT_DIR")),
            android: env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("android"),
        }
    }

    fn sources(&self, folder: &str) -> Vec<PathBuf> {
        let mut found = inside(&self.vendor.join(folder));
        found.retain(|file| file.extension().is_some_and(|kind| kind == "c"));
        found
    }

    fn library(&self) -> cc::Build {
        let mut build = cc::Build::new();
        build.warnings(false).opt_level(2).debug(false).cargo_metadata(false);
        if !self.android {
            build.include(self.phone.join("native/pc"));
        }
        build.include(&self.settings);
        build.flag_if_supported("/w").flag_if_supported("-w");
        build
    }

    fn freetype_settings(&self, build: &mut cc::Build) {
        build
            .define("FT_CONFIG_OPTIONS_H", "<ftoption.h>")
            .define("FT_CONFIG_MODULES_H", "<ftmodule.h>")
            .include(self.vendor.join("freetype/include"));
    }

    fn freetype(&self) -> cc::Build {
        let mut build = self.library();
        self.freetype_settings(&mut build);
        build
            .std("c11")
            .define("FT2_BUILD_LIBRARY", None)
            .files(FREETYPE.map(|file| self.vendor.join("freetype/src").join(file)));
        build
    }

    fn fribidi(&self) -> cc::Build {
        let mut build = self.library();
        for name in ["HAVE_STDLIB_H", "HAVE_STRING_H", "HAVE_STRINGIZE", "STDC_HEADERS"] {
            build.define(name, "1");
        }
        build
            .std("c11")
            .define("FRIBIDI_LIB_STATIC", None)
            .include(self.vendor.join("fribidi/lib"))
            .files(self.sources("fribidi/lib"));
        build
    }

    fn harfbuzz(&self) -> cc::Build {
        let mut build = self.library();
        build.cpp(true).std("c++17").define("NDEBUG", None);
        if !has_msvc() {
            build.flag("-fno-exceptions").flag("-fno-rtti").flag("-fno-threadsafe-statics").define("HAVE_PTHREAD", "1");
        }
        for name in HARFBUZZ_WITHOUT {
            build.define(name, None);
        }
        build.file(self.vendor.join("harfbuzz/src/harfbuzz.cc"));
        build
    }

    fn libass_settings(&self) -> cc::Build {
        let mut build = self.library();
        self.freetype_settings(&mut build);
        if !has_msvc() {
            build.define("_GNU_SOURCE", None).flag("-fno-math-errno");
        }
        build
            .std("c11")
            .define("FRIBIDI_LIB_STATIC", None)
            .include(self.vendor.join("libass"))
            .include(self.vendor.join("libass/libass"))
            .include(self.vendor.join("fribidi/lib"))
            .include(self.vendor.join("harfbuzz/src"));
        build
    }

    fn libass(&self) -> cc::Build {
        let mut files = self.sources("libass/libass");
        files.retain(|file| !SYSTEM_FONTS.iter().any(|name| file.ends_with(name)));
        files.extend(self.sources("libass/libass/c"));
        files.push(self.phone.join("native/fonts.c"));
        let (allocating, others): (Vec<_>, _) = files.into_iter().partition(|file| file.ends_with("ass_utils.c"));
        let mut limited = self.libass_settings();
        let limited = limited.define("YORU_LIMIT_MEMORY", None).files(allocating).compile_intermediates();
        let mut build = self.libass_settings();
        build.files(others).objects(limited);
        build
    }

    fn compile_once(&self, name: &str, from: &[&str], build: fn(&Self) -> cc::Build) {
        let mut hasher = DefaultHasher::new();
        include_str!("build.rs").hash(&mut hasher);
        note(&self.settings, &mut hasher);
        note(&self.phone.join("native"), &mut hasher);
        for folder in from {
            note(&self.vendor.join(folder), &mut hasher);
        }
        let state = format!("{:016x}", hasher.finish());
        let stamp = self.made.join(format!("{name}.stamp"));
        if std::fs::read_to_string(&stamp).is_ok_and(|before| before == state) {
            return;
        }
        build(self).compile(name);
        std::fs::write(&stamp, state).expect("a stamp in OUT_DIR");
    }

    fn titles(&self) {
        let mut build = cc::Build::new();
        self.freetype_settings(&mut build);
        build
            .file(self.settings.with_file_name("titles.c"))
            .include(&self.settings)
            .include(self.vendor.join("libass/libass"))
            .std("c17")
            .warnings(false)
            .compile("yoru_titles");
        let whole = ["libass", "fribidi", "harfbuzz", "freetype"];
        std::thread::scope(|scope| {
            scope.spawn(|| self.compile_once("yoru_ass", &whole, Self::libass));
            scope.spawn(|| self.compile_once("yoru_harfbuzz", &["harfbuzz"], Self::harfbuzz));
            scope.spawn(|| self.compile_once("yoru_fribidi", &["fribidi"], Self::fribidi));
            scope.spawn(|| self.compile_once("yoru_freetype", &["freetype"], Self::freetype));
        });
        println!("cargo:rustc-link-search=native={}", self.made.display());
        for name in ["yoru_ass", "yoru_harfbuzz", "yoru_fribidi", "yoru_freetype"] {
            println!("cargo:rustc-link-lib=static={name}");
        }
    }
}

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    if env::var_os("CARGO_FEATURE_FILM").is_none() {
        return;
    }
    let places = Places::find();
    println!("cargo:rerun-if-changed={}", places.phone.join("native").display());
    println!("cargo:rerun-if-changed={}", places.phone.with_file_name("desktop").join("native").display());
    let ffmpeg = if places.android { ffmpeg_for_android() } else { ffmpeg_for_pc() };
    cc::Build::new()
        .file(places.phone.join("native/film.c"))
        .file(places.phone.join("native/eyes.c"))
        .file(places.phone.join("native/layout.c"))
        .include(ffmpeg.join("include"))
        .std("c17")
        .warnings(false)
        .compile("yoru_film");
    places.titles();
    if places.android {
        println!("cargo:rustc-link-lib=dylib=m");
        println!("cargo:rustc-link-arg-cdylib=-Wl,--no-undefined");
    }
}
