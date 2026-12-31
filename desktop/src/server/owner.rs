use std::sync::{PoisonError, RwLock};

pub const HEADER: &str = "X-Yoru-Owner";

static HELD: RwLock<Option<Held>> = RwLock::new(None);

struct Held {
    base: String,
    key: Option<String>,
}

impl Held {
    fn new(base: &str, key: Option<&str>) -> Option<Self> {
        let base = base.trim_end_matches('/');
        let key = key.filter(|key| !key.is_empty() && !key.contains(char::is_control));
        (!base.is_empty()).then(|| Self { base: base.to_string(), key: key.map(str::to_string) })
    }

    fn fits(&self, link: &str) -> bool {
        link.strip_prefix(&self.base).is_some_and(|rest| rest.is_empty() || rest.starts_with(['/', '?']))
    }
}

pub fn expect(base: &str) {
    *HELD.write().unwrap_or_else(PoisonError::into_inner) = Held::new(base, None);
}

pub fn hold(base: &str, key: &str) {
    *HELD.write().unwrap_or_else(PoisonError::into_inner) = Held::new(base, Some(key));
}

pub fn key_for(link: &str) -> Option<String> {
    let held = HELD.read().unwrap_or_else(PoisonError::into_inner);
    held.as_ref().filter(|held| held.fits(link)).and_then(|held| held.key.clone())
}

pub fn too_early(link: &str) -> bool {
    let held = HELD.read().unwrap_or_else(PoisonError::into_inner);
    held.as_ref().is_some_and(|held| held.key.is_none() && held.fits(link))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_key_goes_only_to_its_own_server() {
        let held = Held::new("http://127.0.0.1:4396/", Some("secret")).unwrap();
        for ours in ["http://127.0.0.1:4396", "http://127.0.0.1:4396/api/health", "http://127.0.0.1:4396?a=1"] {
            assert!(held.fits(ours), "{ours}");
        }
        let others = [
            "https://friend.example/api/rooms/a",
            "http://127.0.0.1:43960/api",
            "http://127.0.0.1:4396.friend.example/",
            "http://127.0.0.1:4396@friend.example/",
            "http://127.0.0.1:4395/",
            "/api/health",
            "",
        ];
        for other in others {
            assert!(!held.fits(other), "{other}");
        }
    }

    #[test]
    fn a_broken_key_is_not_kept() {
        let kept = |key| Held::new("http://127.0.0.1:4396", Some(key)).and_then(|held| held.key);
        assert_eq!(kept("secret").as_deref(), Some("secret"));
        assert_eq!((kept(""), kept("a\r\nCookie: b")), (None, None));
        assert!(Held::new("", Some("secret")).is_none());
    }
}
