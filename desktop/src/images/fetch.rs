use std::io::Read;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use ureq::http::{HeaderMap, Request, StatusCode};

use super::shelf::Stamp;
use crate::server::owner;

const LARGEST: u64 = 20 << 20;
const PIECE: usize = 64 << 10;
const WORTH_FINISHING: u64 = 192 << 10;
const USUAL_KEEP: u64 = 24 * 3600;
const LONGEST_KEEP: u64 = 365 * 24 * 3600;
const RETRY: Duration = Duration::from_secs(2);
const LONGEST_RETRY: u64 = 30;
const KINDS: &str = "image/webp,image/png,image/jpeg,image/gif;q=0.9,*/*;q=0.1";

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Place {
    pub base: String,
    pub headers: Vec<(String, String)>,
}

#[derive(Debug, PartialEq)]
pub enum Got {
    New { bytes: Vec<u8>, stamp: Stamp, keep: bool },
    Same { until: u64 },
}

#[derive(Debug, PartialEq)]
pub enum Miss {
    Later(Duration),
    Never,
    Stopped,
}

pub struct Web {
    outside: ureq::Agent,
    home: ureq::Agent,
    place: Mutex<Place>,
}

fn agent(home: bool) -> ureq::Agent {
    let plain = ureq::Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(8)))
        .timeout_recv_response(Some(Duration::from_secs(15)))
        .timeout_per_read(Some(Duration::from_secs(10)))
        .timeout_global(Some(Duration::from_secs(60)))
        .http_status_as_error(false)
        .user_agent("Yoru")
        .accept(KINDS)
        .accept_encoding("identity")
        .tls_config(crate::server::trusts())
        .max_idle_connections_per_host(8);
    if home { plain.proxy(None).max_redirects(0).build() } else { plain.max_redirects(4).build() }.new_agent()
}

fn named<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    headers.get(name)?.to_str().ok()
}

fn keep(headers: &HeaderMap) -> Option<u64> {
    let rules = named(headers, "cache-control").unwrap_or_default().to_ascii_lowercase();
    let rules: Vec<&str> = rules.split(',').map(str::trim).collect();
    if rules.contains(&"no-store") {
        return None;
    }
    if rules.contains(&"no-cache") {
        return Some(0);
    }
    let told = rules.iter().find_map(|rule| rule.strip_prefix("max-age=")?.trim_matches('"').parse::<u64>().ok());
    let age = named(headers, "age").and_then(|age| age.parse().ok()).unwrap_or(0);
    let usual = if rules.contains(&"immutable") { LONGEST_KEEP } else { USUAL_KEEP };
    Some(told.map_or(usual, |told| told.saturating_sub(age)).min(LONGEST_KEEP))
}

fn wait(headers: &HeaderMap) -> Duration {
    let told = named(headers, "retry-after").and_then(|wait| wait.trim().parse::<u64>().ok());
    told.map_or(RETRY, |told| Duration::from_secs(told.clamp(1, LONGEST_RETRY)))
}

fn passes(status: StatusCode) -> bool {
    status.is_server_error() || [408, 425, 429].contains(&status.as_u16())
}

fn whole(body: ureq::Body, stop: &AtomicBool) -> Result<Vec<u8>, Miss> {
    let told = body.content_length();
    if told.is_some_and(|told| told > LARGEST) {
        return Err(Miss::Never);
    }
    let mut from = body.into_reader();
    let mut bytes = Vec::with_capacity(told.unwrap_or(0).min(LARGEST) as usize);
    let mut piece = vec![0; PIECE];
    loop {
        let left = told.map_or(u64::MAX, |told| told.saturating_sub(bytes.len() as u64));
        if left > WORTH_FINISHING && stop.load(Ordering::Relaxed) {
            return Err(Miss::Stopped);
        }
        let got = from.read(&mut piece).map_err(|_| Miss::Later(RETRY))?;
        if got == 0 {
            return if bytes.is_empty() || left > 0 && told.is_some() { Err(Miss::Later(RETRY)) } else { Ok(bytes) };
        }
        bytes.extend_from_slice(&piece[..got]);
        if bytes.len() as u64 > LARGEST {
            return Err(Miss::Never);
        }
    }
}

impl Web {
    pub fn new(place: Place) -> Self {
        Self { outside: agent(false), home: agent(true), place: Mutex::new(place) }
    }

    pub fn move_to(&self, place: Place) {
        *self.place.lock().unwrap_or_else(PoisonError::into_inner) = place;
    }

    fn place(&self) -> Place {
        self.place.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    pub fn full(&self, url: &str) -> String {
        if url.starts_with('/') {
            return format!("{}{url}", self.place().base.trim_end_matches('/'));
        }
        url.to_string()
    }

    pub fn get(&self, url: &str, before: Option<&Stamp>, now: u64, stop: &AtomicBool) -> Result<Got, Miss> {
        if !url.starts_with("https://") && !url.starts_with("http://") {
            return Err(Miss::Never);
        }
        let place = self.place();
        let base = place.base.trim_end_matches('/');
        let ours = !base.is_empty() && url.strip_prefix(base).is_some_and(|rest| rest.starts_with(['/', '?']));
        let mut request = Request::get(url);
        if ours && owner::too_early(url) {
            return Err(Miss::Later(RETRY));
        }
        if ours {
            for (name, value) in &place.headers {
                request = request.header(name, value);
            }
            if let Some(key) = owner::key_for(url) {
                request = request.header(owner::HEADER, key);
            }
        }
        if let Some(before) = before {
            if !before.tag.is_empty() {
                request = request.header("If-None-Match", &before.tag);
            }
            if !before.changed.is_empty() {
                request = request.header("If-Modified-Since", &before.changed);
            }
        }
        let request = request.body(()).map_err(|_| Miss::Never)?;
        let agent = if ours { &self.home } else { &self.outside };
        let (parts, body) = agent.run(request).map_err(|_| Miss::Later(RETRY))?.into_parts();
        let kept = keep(&parts.headers);
        let until = now.saturating_add(kept.unwrap_or(0));
        if before.is_some() && parts.status == StatusCode::NOT_MODIFIED {
            return Ok(Got::Same { until });
        }
        if parts.status != StatusCode::OK {
            return Err(if passes(parts.status) { Miss::Later(wait(&parts.headers)) } else { Miss::Never });
        }
        let bytes = whole(body, stop)?;
        let text = |name| named(&parts.headers, name).unwrap_or_default().to_string();
        let stamp = Stamp { tag: text("etag"), changed: text("last-modified"), until };
        Ok(Got::New { bytes, stamp, keep: kept.is_some() })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn headers(lines: &[(&'static str, &'static str)]) -> HeaderMap {
        lines.iter().map(|(name, value)| (name.parse().unwrap(), value.parse().unwrap())).collect()
    }

    #[test]
    fn pictures_are_kept_as_long_as_the_server_says() {
        assert_eq!(keep(&headers(&[("cache-control", "public, max-age=600")])), Some(600));
        assert_eq!(keep(&headers(&[("cache-control", "max-age=600"), ("age", "100")])), Some(500));
        assert_eq!(keep(&headers(&[("cache-control", "max-age=600"), ("age", "900")])), Some(0));
        assert_eq!(keep(&headers(&[("cache-control", "Private, No-Cache")])), Some(0));
        assert_eq!(keep(&headers(&[("cache-control", "no-store, max-age=9")])), None);
        assert_eq!(keep(&headers(&[("cache-control", "immutable")])), Some(LONGEST_KEEP));
        assert_eq!(keep(&headers(&[("cache-control", "max-age=99999999999")])), Some(LONGEST_KEEP));
        assert_eq!(keep(&headers(&[("cache-control", "max-age=soon")])), Some(USUAL_KEEP));
        assert_eq!(keep(&headers(&[])), Some(USUAL_KEEP));
    }

    #[test]
    fn only_passing_troubles_are_worth_another_try() {
        for (status, again) in [(500, true), (503, true), (429, true), (408, true), (404, false), (301, false)] {
            assert_eq!(passes(StatusCode::from_u16(status).unwrap()), again, "{status}");
        }
        assert_eq!(wait(&headers(&[("retry-after", "5")])), Duration::from_secs(5));
        assert_eq!(wait(&headers(&[("retry-after", "86400")])), Duration::from_secs(30));
        assert_eq!(wait(&headers(&[("retry-after", "Tue, 29 Dec 2026")])), RETRY);
    }

    #[test]
    fn only_web_addresses_are_asked() {
        let web = Web::new(Place { base: "http://127.0.0.1:1/".into(), headers: Vec::new() });
        let stop = AtomicBool::new(false);
        for odd in ["file:///c:/a.png", "data:image/png;base64,AA", "ftp://a/b", "", "http://", "http://a b/"] {
            assert_eq!(web.get(odd, None, 0, &stop), Err(Miss::Never), "{odd}");
        }
        assert_eq!(web.full("/api/profile/avatar?v=2"), "http://127.0.0.1:1/api/profile/avatar?v=2");
        assert_eq!(web.full("https://a/b.jpg"), "https://a/b.jpg");
    }
}
