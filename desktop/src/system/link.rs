pub const SCHEME: &str = "yoru";

const LONGEST: usize = 4096;
const PAGES: [&str; 11] = [
    "browse",
    "downloads",
    "history",
    "library",
    "local",
    "notifications",
    "recent",
    "schedule",
    "settings",
    "stats",
    "you",
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Link {
    Home,
    Show(i64),
    Watch { show: i64, episode: u32 },
    Page { name: &'static str, query: String },
    Shared(String),
}

impl Link {
    pub fn read(text: &str) -> Option<Self> {
        let text = text.trim();
        if text.len() > LONGEST || text.chars().any(char::is_control) {
            return None;
        }
        let (scheme, rest) = text.split_once(':')?;
        if scheme.eq_ignore_ascii_case("https") || scheme.eq_ignore_ascii_case("http") {
            return rest.strip_prefix("//").filter(|site| !site.is_empty()).map(|_| Self::Shared(text.into()));
        }
        scheme.eq_ignore_ascii_case(SCHEME).then(|| Self::inside(rest))?
    }

    pub fn inside(path: &str) -> Option<Self> {
        let (path, query) = path.split_once('?').unwrap_or((path, ""));
        let mut parts = path.split('/').filter(|part| !part.is_empty());
        let place = parts.next().unwrap_or_default().to_ascii_lowercase();
        let (first, second, more) = (parts.next(), parts.next(), parts.next());
        if more.is_some() {
            return None;
        }
        match (place.as_str(), first, second) {
            ("", None, None) => Some(Self::Home),
            ("anime", Some(show), None) => Some(Self::Show(id(show)?)),
            ("watch", Some(show), episode) => {
                let episode = episode.map_or(Some(1), |n| n.parse().ok())?;
                Some(Self::Watch { show: id(show)?, episode })
            }
            (name, None, None) => {
                let name = PAGES.into_iter().find(|page| *page == name)?;
                Some(Self::Page { name, query: query.into() })
            }
            _ => None,
        }
    }

    pub fn first(args: &[String]) -> Option<Self> {
        args.iter().find_map(|arg| Self::read(arg))
    }

    pub fn address(&self) -> String {
        match self {
            Self::Home => format!("{SCHEME}://"),
            Self::Show(show) => format!("{SCHEME}://anime/{show}"),
            Self::Watch { show, episode } => format!("{SCHEME}://watch/{show}/{episode}"),
            Self::Page { name, query } if query.is_empty() => format!("{SCHEME}://{name}"),
            Self::Page { name, query } => format!("{SCHEME}://{name}?{query}"),
            Self::Shared(link) => link.clone(),
        }
    }
}

fn id(text: &str) -> Option<i64> {
    text.parse().ok().filter(|id| *id != 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_come_back_as_they_went() {
        for link in [
            Link::Home,
            Link::Show(21),
            Link::Show(-5114),
            Link::Watch { show: 154587, episode: 28 },
            Link::Page { name: "notifications", query: String::new() },
            Link::Page { name: "settings", query: "tab=About".into() },
            Link::Shared("https://a.trycloudflare.com/together/abc123?k=Zz".into()),
        ] {
            assert_eq!(Link::read(&link.address()), Some(link));
        }
    }

    #[test]
    fn what_browsers_add_does_no_harm() {
        assert_eq!(Link::read("YORU://Watch/21/3/"), Some(Link::Watch { show: 21, episode: 3 }));
        assert_eq!(Link::read("yoru:/anime/21"), Some(Link::Show(21)));
        assert_eq!(Link::read("yoru:///watch/21"), Some(Link::Watch { show: 21, episode: 1 }));
        assert_eq!(
            Link::read("yoru://settings/?tab=About").map(|l| l.address()).as_deref(),
            Some("yoru://settings?tab=About")
        );
    }

    #[test]
    fn anything_else_is_left_alone() {
        let long = format!("yoru://browse?q={}", "a".repeat(LONGEST));
        for text in [
            "",
            "--tray",
            "C:\\film.mkv",
            "file:///C:/film.mkv",
            "https:",
            "https://",
            "yoru://anime/0",
            "yoru://anime/x",
            "yoru://watch/1/-2",
            "yoru://watch/1/2/3",
            "yoru://exit",
            "yoru://settings/deep",
            "yoru://browse?q=\u{7}",
            &long,
        ] {
            assert_eq!(Link::read(text), None, "{text}");
        }
    }

    #[test]
    fn the_link_is_found_between_other_arguments() {
        let args = ["yoru.exe", "--quiet", "yoru://anime/9"].map(String::from);
        assert_eq!(Link::first(&args), Some(Link::Show(9)));
    }
}
