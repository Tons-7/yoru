#![allow(dead_code)]

macro_rules! shapes {
    ($($(#[$on:meta])* $name:ident { $($(#[$at:meta])* $field:ident: $kind:ty),* $(,)? })*) => {$(
        #[derive(Clone, Debug, Default, PartialEq, serde::Deserialize)]
        #[cfg_attr(test, derive(serde::Serialize))]
        #[serde(rename_all = "camelCase", default)]
        $(#[$on])*
        pub struct $name { $($(#[$at])* pub $field: $kind),* }
    )*};
}

macro_rules! words {
    ($($name:ident { $($word:ident = $text:literal),* $(,)? })*) => {$(
        #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub enum $name { $($word,)* #[default] Other }

        impl $name {
            pub const ALL: &'static [Self] = &[$(Self::$word),*];

            pub fn word(self) -> &'static str {
                match self { $(Self::$word => $text,)* Self::Other => "" }
            }
        }

        impl From<&str> for $name {
            fn from(word: &str) -> Self {
                match word { $($text => Self::$word,)* _ => Self::Other }
            }
        }

        impl std::fmt::Display for $name {
            fn fmt(&self, out: &mut std::fmt::Formatter) -> std::fmt::Result {
                out.write_str(self.word())
            }
        }

        impl<'de> serde::Deserialize<'de> for $name {
            fn deserialize<D: serde::Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
                let word = String::deserialize(from)?;
                Ok(Self::from(word.as_str()))
            }
        }

        impl serde::Serialize for $name {
            fn serialize<S: serde::Serializer>(&self, to: S) -> Result<S::Ok, S::Error> {
                to.serialize_str(self.word())
            }
        }
    )*};
}

pub mod browse;
pub mod carry;
pub mod devices;
pub mod downloads;
pub mod episodes;
pub mod fault;
pub mod freshness;
pub mod library;
pub mod live;
pub mod owner;
pub mod people;
pub mod relay;
pub mod room_board;
pub mod room_feed;
pub mod rooms;
pub mod schedule;
pub mod settings;
pub mod shows;
pub mod socket;
pub mod stream;
pub mod system;
pub mod tv;
pub mod watch;
pub mod watching;

#[cfg(test)]
pub(crate) mod tests;

use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::Path;
use std::sync::atomic::{AtomicI64, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::Value;
use ureq::http::{HeaderMap, Method, Request, Response, StatusCode};

pub use fault::{Fault, Trouble};

pub type Reply<T> = Result<T, Fault>;

const HERE: &str = "http://127.0.0.1:4321";
const LARGEST_ANSWER: u64 = 64 << 20;
const USUAL_WAIT: Duration = Duration::from_secs(60);
const LONGEST_QUIET: Duration = Duration::from_secs(120);
const WORTH_ANOTHER_TRY: Duration = Duration::from_secs(5);
const CONNECT_WAIT: Duration = Duration::from_secs(8);
const FOLLOWS: u32 = 5;
const AGAIN_AFTER: [Duration; 2] = [Duration::from_millis(400), Duration::from_millis(1200)];

#[derive(Clone, Debug, Default)]
pub struct Place {
    pub base: String,
    pub token: Option<String>,
    pub device: Option<String>,
}

impl Place {
    pub fn here() -> Self {
        Self::at(HERE)
    }

    pub fn at(base: &str) -> Self {
        Self { base: base.trim_end_matches('/').to_string(), token: None, device: None }
    }

    pub fn paired(base: &str, token: &str, device: &str) -> Self {
        Self { token: some(token), device: some(device), ..Self::at(base) }
    }

    pub fn headers(&self) -> Vec<(String, String)> {
        let token = self.token.as_ref().map(|token| ("Authorization".to_string(), format!("Bearer {token}")));
        let device = self.device.as_ref().map(|device| ("Cookie".to_string(), format!("yoru_device={device}")));
        token.into_iter().chain(device).collect()
    }
}

fn some(text: &str) -> Option<String> {
    (!text.is_empty()).then(|| text.to_string())
}

#[derive(Debug, Default)]
struct Catalogue {
    saved: AtomicI64,
    returns: AtomicU64,
}

#[derive(Clone, Debug)]
pub struct Client {
    place: Arc<Place>,
    agent: ureq::Agent,
    wait: Option<Duration>,
    quiet: Option<Duration>,
    tries: usize,
    catalogue: Arc<Catalogue>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Answer<T> {
    pub value: T,
    pub saved: Option<i64>,
    pub refreshing: bool,
    pub live: bool,
}

impl<T> std::ops::Deref for Answer<T> {
    type Target = T;

    fn deref(&self) -> &T {
        &self.value
    }
}

impl<T> Answer<T> {
    pub fn map<U>(self, change: impl FnOnce(T) -> U) -> Answer<U> {
        Answer { value: change(self.value), saved: self.saved, refreshing: self.refreshing, live: self.live }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Raw {
    pub kind: String,
    pub bytes: Vec<u8>,
    pub whole: bool,
}

enum Load<'a> {
    Nothing,
    Rest(u64),
    Json(Value),
    Bytes(&'a str, &'a [u8]),
    File(&'a str, File),
}

#[derive(Deserialize)]
pub(crate) struct Items<T> {
    #[serde(default = "Vec::new")]
    pub items: Vec<T>,
}

#[derive(Deserialize)]
pub(crate) struct Results<T> {
    #[serde(default = "Vec::new")]
    pub results: Vec<T>,
}

pub struct Route {
    text: String,
    asked: bool,
}

impl Route {
    pub fn to(path: impl Into<String>) -> Self {
        let text = path.into();
        let asked = text.contains('?');
        Self { text, asked }
    }

    pub fn with(mut self, key: &str, value: impl std::fmt::Display) -> Self {
        self.text.push(if self.asked { '&' } else { '?' });
        self.asked = true;
        self.text.push_str(key);
        self.text.push('=');
        self.text.push_str(&escaped(&value.to_string()));
        self
    }

    pub fn maybe(self, key: &str, value: Option<impl std::fmt::Display>) -> Self {
        match value {
            Some(value) => self.with(key, value),
            None => self,
        }
    }

    pub fn text(self, key: &str, value: &str) -> Self {
        if value.is_empty() { self } else { self.with(key, value) }
    }

    pub fn number(self, key: &str, value: i64) -> Self {
        if value == 0 { self } else { self.with(key, value) }
    }

    pub fn flag(self, key: &str, on: bool, word: &str) -> Self {
        if on { self.with(key, word) } else { self }
    }

    pub fn list(self, key: &str, values: &[impl std::fmt::Display]) -> Self {
        let joined = values.iter().map(ToString::to_string).collect::<Vec<_>>().join(",");
        self.text(key, &joined)
    }
}

impl AsRef<str> for Route {
    fn as_ref(&self) -> &str {
        &self.text
    }
}

pub fn escaped(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.~".contains(&byte) {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

fn without_nulls(value: Value) -> Value {
    match value {
        Value::Object(fields) => Value::Object(
            fields.into_iter().filter(|(_, v)| !v.is_null()).map(|(k, v)| (k, without_nulls(v))).collect(),
        ),
        Value::Array(items) => Value::Array(items.into_iter().filter(|v| !v.is_null()).map(without_nulls).collect()),
        plain => plain,
    }
}

pub fn read<T: DeserializeOwned>(bytes: &[u8]) -> Result<T, serde_json::Error> {
    let blank = bytes.iter().all(u8::is_ascii_whitespace);
    let value = if blank { Value::Object(Default::default()) } else { serde_json::from_slice(bytes)? };
    serde_json::from_value(without_nulls(value))
}

fn host_of(base: &str) -> &str {
    let rest = base.split_once("://").map_or(base, |(_, rest)| rest);
    let rest = rest.split(['/', '?']).next().unwrap_or(rest);
    match rest.strip_prefix('[') {
        Some(v6) => v6.split(']').next().unwrap_or(v6),
        None => rest.split(':').next().unwrap_or(rest),
    }
}

pub fn this_computer(base: &str) -> bool {
    let host = host_of(base);
    host.eq_ignore_ascii_case("localhost") || host.parse::<std::net::IpAddr>().is_ok_and(|ip| ip.is_loopback())
}

pub fn at_home(base: &str) -> bool {
    let host = host_of(base);
    match host.parse::<std::net::IpAddr>() {
        Ok(std::net::IpAddr::V4(ip)) => ip.is_loopback() || ip.is_private() || ip.is_link_local(),
        Ok(std::net::IpAddr::V6(ip)) => ip.is_loopback() || ip.is_unique_local() || ip.is_unicast_link_local(),
        Err(_) => !host.contains('.') || host.to_ascii_lowercase().ends_with(".local"),
    }
}

fn system_name() -> &'static str {
    if cfg!(target_os = "windows") {
        concat!("Yoru/", env!("YORU_APP_VERSION"), " (Windows)")
    } else if cfg!(target_os = "macos") {
        concat!("Yoru/", env!("YORU_APP_VERSION"), " (Mac OS X)")
    } else if cfg!(target_os = "android") {
        concat!("Yoru/", env!("YORU_APP_VERSION"), " (Android)")
    } else {
        concat!("Yoru/", env!("YORU_APP_VERSION"), " (Linux)")
    }
}

pub(crate) fn trusts() -> ureq::tls::TlsConfig {
    let roots =
        if cfg!(target_os = "android") { ureq::tls::RootCerts::WebPki } else { ureq::tls::RootCerts::PlatformVerifier };
    ureq::tls::TlsConfig::builder().root_certs(roots).build()
}

pub(crate) fn settings_for(base: &str) -> ureq::config::Config {
    let proxy = if at_home(base) { None } else { ureq::Proxy::try_from_env() };
    let (packing, follows) = if this_computer(base) { ("identity", 0) } else { ("gzip", FOLLOWS) };
    ureq::Agent::config_builder()
        .max_redirects(follows)
        .timeout_connect(Some(CONNECT_WAIT))
        .http_status_as_error(false)
        .user_agent(system_name())
        .accept("application/json")
        .accept_encoding(packing)
        .proxy(proxy)
        .tls_config(trusts())
        .build()
}

pub fn new_device() -> String {
    use std::hash::{BuildHasher, RandomState};
    let state = RandomState::new();
    (0..4u64).map(|n| format!("{:016x}", state.hash_one(n))).collect()
}

impl Client {
    pub fn new(place: Place) -> Self {
        let agent = settings_for(&place.base).new_agent();
        let catalogue = Arc::default();
        let (wait, tries) = (Some(USUAL_WAIT), AGAIN_AFTER.len());
        Self { place: Arc::new(place), agent, wait, quiet: None, tries, catalogue }
    }

    pub fn base(&self) -> &str {
        &self.place.base
    }

    pub fn place(&self) -> &Place {
        &self.place
    }

    pub fn is_here(&self) -> bool {
        this_computer(&self.place.base)
    }

    pub fn within(&self, seconds: u64) -> Self {
        Self { wait: Some(Duration::from_secs(seconds)), ..self.clone() }
    }

    pub fn patient(&self) -> Self {
        Self { wait: None, ..self.clone() }
    }

    pub(crate) fn quiet_for(&self, longest: Duration) -> Self {
        Self { quiet: Some(longest), ..self.clone() }
    }

    fn saving(&self) -> Self {
        Self { wait: None, quiet: self.quiet.or(Some(LONGEST_QUIET)), ..self.clone() }
    }

    pub fn once(&self) -> Self {
        Self { tries: 0, ..self.clone() }
    }

    pub fn catalogue_saved(&self) -> Option<i64> {
        Some(self.catalogue.saved.load(Ordering::Relaxed)).filter(|&at| at > 0)
    }

    pub(crate) fn catalogue_back(&self) {
        if self.catalogue.saved.swap(0, Ordering::Relaxed) > 0 {
            self.catalogue.returns.fetch_add(1, Ordering::Relaxed);
        }
    }

    pub fn catalogue_returns(&self) -> u64 {
        self.catalogue.returns.load(Ordering::Relaxed)
    }

    pub fn link(&self, path: &str) -> String {
        if path.contains("://") { path.to_string() } else { format!("{}{}", self.place.base, path) }
    }

    pub(crate) fn get<T: DeserializeOwned>(&self, route: impl AsRef<str>) -> Reply<T> {
        Ok(self.look(route)?.value)
    }

    pub(crate) fn look<T: DeserializeOwned>(&self, route: impl AsRef<str>) -> Reply<Answer<T>> {
        let route = route.as_ref();
        let mut turn = 0;
        loop {
            let begun = Instant::now();
            match self.ask(Method::GET, route, Load::Nothing) {
                Err(fault) if turn < self.tries && fault.passes() && begun.elapsed() < WORTH_ANOTHER_TRY => {
                    std::thread::sleep(AGAIN_AFTER[turn]);
                    turn += 1;
                }
                answer => return answer,
            }
        }
    }

    pub(crate) fn post<T: DeserializeOwned>(&self, route: impl AsRef<str>, body: Value) -> Reply<T> {
        Ok(self.ask(Method::POST, route.as_ref(), Load::Json(body))?.value)
    }

    pub(crate) fn poke<T: DeserializeOwned>(&self, route: impl AsRef<str>) -> Reply<T> {
        Ok(self.ask(Method::POST, route.as_ref(), Load::Nothing)?.value)
    }

    pub(crate) fn put<T: DeserializeOwned>(&self, route: impl AsRef<str>, body: Value) -> Reply<T> {
        Ok(self.ask(Method::PUT, route.as_ref(), Load::Json(body))?.value)
    }

    pub(crate) fn delete<T: DeserializeOwned>(&self, route: impl AsRef<str>) -> Reply<T> {
        Ok(self.ask(Method::DELETE, route.as_ref(), Load::Nothing)?.value)
    }

    pub(crate) fn send_bytes<T: DeserializeOwned>(&self, path: &str, kind: &str, bytes: &[u8]) -> Reply<T> {
        Ok(self.ask(Method::POST, path, Load::Bytes(kind, bytes))?.value)
    }

    pub(crate) fn send_file<T: DeserializeOwned>(&self, path: &str, kind: &str, file: &Path) -> Reply<T> {
        let file = File::open(file).map_err(|err| Fault::own_file(&err))?;
        Ok(self.patient().ask(Method::POST, path, Load::File(kind, file))?.value)
    }

    fn request(&self, method: Method, path: &str) -> ureq::http::request::Builder {
        let link = self.link(path);
        let ours =
            link.strip_prefix(&self.place.base).is_some_and(|rest| rest.is_empty() || rest.starts_with(['/', '?']));
        let mut request = Request::builder().method(method).uri(&link);
        if !ours {
            return request;
        }
        if let Some(token) = &self.place.token {
            request = request.header("Authorization", format!("Bearer {token}"));
        }
        if let Some(device) = &self.place.device {
            request = request.header("Cookie", format!("yoru_device={device}"));
        }
        if let Some(key) = owner::key_for(&link) {
            request = request.header(owner::HEADER, key);
        }
        request
    }

    fn run<B: ureq::AsSendBody>(&self, request: Result<Request<B>, ureq::http::Error>) -> Reply<Response<ureq::Body>> {
        let request = request.map_err(|err| Fault::unreachable(&err.to_string()))?;
        let request = self.agent.configure_request(request);
        let request = request.timeout_global(self.wait).timeout_per_read(self.quiet).build();
        self.agent.run(request).map_err(|err| Fault::unreachable(&err.to_string()))
    }

    fn send(&self, method: Method, path: &str, load: Load) -> Reply<Response<ureq::Body>> {
        if owner::too_early(&self.link(path)) {
            return Err(Fault::unreachable("this phone's server is starting"));
        }
        let request = self.request(method, path);
        match load {
            Load::Nothing => self.run(request.body(())),
            Load::Rest(from) => {
                let request = request.header("Accept-Encoding", "identity");
                self.run(request.header("Range", format!("bytes={from}-")).body(()))
            }
            Load::Json(body) => {
                self.run(request.header("Content-Type", "application/json").body(body.to_string().into_bytes()))
            }
            Load::Bytes(kind, bytes) => self.run(request.header("Content-Type", kind).body(bytes)),
            Load::File(kind, file) => self.run(request.header("Content-Type", kind).body(file)),
        }
    }

    fn ask<T: DeserializeOwned>(&self, method: Method, path: &str, load: Load) -> Reply<Answer<T>> {
        let looking = method == Method::GET;
        let answer = self.send(method, path, load)?;
        let (parts, body) = answer.into_parts();
        let bytes = whole(body)?;
        #[cfg(test)]
        tests::heard(path, &bytes);
        if !parts.status.is_success() {
            return Err(Fault::answered(parts.status.as_u16(), &bytes));
        }
        let value = read(&bytes).map_err(|err| Fault::unreadable(path, &err))?;
        let mut answer = Answer { value, saved: None, refreshing: false, live: false };
        if looking {
            self.note(&parts.headers, &mut answer);
        }
        Ok(answer)
    }

    fn note<T>(&self, headers: &HeaderMap, answer: &mut Answer<T>) {
        let named = |name: &str| headers.get(name).and_then(|v| v.to_str().ok());
        answer.saved = named("x-yoru-saved").and_then(|v| v.parse().ok());
        answer.refreshing = named("x-yoru-refreshing").is_some();
        answer.live = named("x-yoru-live").is_some();
        if let Some(at) = answer.saved {
            self.catalogue.saved.store(at, Ordering::Relaxed);
        } else if answer.live {
            self.catalogue_back();
        }
    }

    pub fn raw(&self, path: &str) -> Reply<Raw> {
        let answer = self.send(Method::GET, path, Load::Nothing)?;
        let (parts, body) = answer.into_parts();
        let kind = parts.headers.get("content-type").and_then(|v| v.to_str().ok()).unwrap_or_default().to_string();
        let half = parts.headers.get("x-yoru-complete").is_some_and(|told| told.as_bytes() == b"false");
        let bytes = whole(body)?;
        if !parts.status.is_success() {
            return Err(Fault::answered(parts.status.as_u16(), &bytes));
        }
        Ok(Raw { kind, bytes, whole: !half })
    }

    pub(crate) fn fetch(&self, path: &str, range: Option<&str>) -> Reply<Response<ureq::Body>> {
        let request = self.request(Method::GET, path).header("Accept-Encoding", "identity");
        let request = range.into_iter().fold(request, |request, range| request.header("Range", range));
        self.run(request.body(()))
    }

    pub fn text(&self, path: &str) -> Reply<String> {
        Ok(String::from_utf8_lossy(&self.raw(path)?.bytes).into_owned())
    }

    pub fn save(&self, path: &str, to: &Path, arrived: impl FnMut(u64) -> bool) -> Reply<u64> {
        self.save_by(path, &to.with_added_extension("part"), to, arrived)
    }

    pub fn save_by(&self, path: &str, part: &Path, to: &Path, mut arrived: impl FnMut(u64) -> bool) -> Reply<u64> {
        let answer = self.saving().send(Method::GET, path, Load::Nothing)?;
        let (parts, body) = answer.into_parts();
        if !parts.status.is_success() {
            return Err(Fault::answered(parts.status.as_u16(), &whole(body)?));
        }
        let wrote = pour(&mut body.into_reader(), part, 0, &mut arrived);
        let kept = wrote.and_then(|bytes| renamed(part, to, bytes));
        if kept.is_err() {
            let _ = std::fs::remove_file(part);
        }
        kept
    }

    pub fn save_on(&self, path: &str, part: &Path, to: &Path, mut arrived: impl FnMut(u64) -> bool) -> Reply<u64> {
        let had = std::fs::metadata(part).map_or(0, |file| file.len());
        let yoru = self.saving();
        let mut answer = yoru.send(Method::GET, path, if had > 0 { Load::Rest(had) } else { Load::Nothing })?;
        if had > 0 && answer.status() == StatusCode::RANGE_NOT_SATISFIABLE {
            if ranged(answer.headers()).1 == Some(had) {
                return renamed(part, to, had);
            }
            answer = yoru.send(Method::GET, path, Load::Nothing)?;
        }
        let (parts, body) = answer.into_parts();
        if !parts.status.is_success() {
            return Err(Fault::answered(parts.status.as_u16(), &whole(body)?));
        }
        let from = if parts.status == StatusCode::PARTIAL_CONTENT { had } else { 0 };
        if from > 0 && ranged(&parts.headers).0 != Some(from) {
            let _ = std::fs::remove_file(part);
            return Err(Fault::cut("the rest of the file began somewhere else"));
        }
        if !arrived(from) {
            return Err(Fault::stopped());
        }
        let wrote = pour(&mut body.into_reader(), part, from, &mut arrived);
        let kept = wrote.and_then(|bytes| renamed(part, to, bytes));
        if kept.as_ref().is_err_and(|fault| fault.trouble == Trouble::OwnFile) {
            let _ = std::fs::remove_file(part);
        }
        kept
    }
}

fn renamed(part: &Path, to: &Path, bytes: u64) -> Reply<u64> {
    std::fs::rename(part, to).map(|()| bytes).map_err(|err| Fault::own_file(&err))
}

fn ranged(headers: &HeaderMap) -> (Option<u64>, Option<u64>) {
    let told = headers.get("content-range").and_then(|told| told.to_str().ok());
    let Some((range, whole)) = told.and_then(|told| told.strip_prefix("bytes ")?.split_once('/')) else {
        return (None, None);
    };
    (range.split_once('-').and_then(|(from, _)| from.parse().ok()), whole.parse().ok())
}

fn whole(mut body: ureq::Body) -> Reply<Vec<u8>> {
    body.with_config().limit(LARGEST_ANSWER).read_to_vec().map_err(|err| Fault::cut(&err.to_string()))
}

fn opened_at(part: &Path, begin: u64) -> std::io::Result<File> {
    let mut file = File::options().write(true).create(true).truncate(begin == 0).open(part)?;
    file.seek(SeekFrom::Start(begin))?;
    Ok(file)
}

fn pour(from: &mut impl Read, part: &Path, begin: u64, arrived: &mut impl FnMut(u64) -> bool) -> Reply<u64> {
    let mut file = opened_at(part, begin).map_err(|err| Fault::own_file(&err))?;
    let mut piece = vec![0; 256 << 10];
    let mut bytes = begin;
    loop {
        let got = from.read(&mut piece).map_err(|err| Fault::cut(&err.to_string()))?;
        if got == 0 {
            return Ok(bytes);
        }
        file.write_all(&piece[..got]).map_err(|err| Fault::own_file(&err))?;
        bytes += got as u64;
        if !arrived(bytes) {
            return Err(Fault::stopped());
        }
    }
}

pub fn now_millis() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64)
}

pub fn now_seconds() -> i64 {
    now_millis() / 1000
}

pub(crate) fn begun() -> Instant {
    static BEGUN: OnceLock<Instant> = OnceLock::new();
    *BEGUN.get_or_init(Instant::now)
}

#[derive(Debug, Default)]
pub(crate) struct Halt {
    state: Mutex<Wanted>,
    changed: Condvar,
}

#[derive(Debug, Default)]
struct Wanted {
    stop: bool,
    now: bool,
}

impl Halt {
    fn state(&self) -> MutexGuard<'_, Wanted> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn now(&self) {
        self.state().stop = true;
        self.changed.notify_all();
    }

    pub fn wake(&self) {
        self.state().now = true;
        self.changed.notify_all();
    }

    pub fn halted(&self) -> bool {
        self.state().stop
    }

    pub fn rest(&self, time: Duration) -> bool {
        let rested = self.changed.wait_timeout_while(self.state(), time, |wanted| !wanted.stop && !wanted.now);
        let mut wanted = rested.unwrap_or_else(PoisonError::into_inner).0;
        wanted.now = false;
        wanted.stop
    }
}
