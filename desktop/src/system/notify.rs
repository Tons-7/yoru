use std::io;
use std::path::{Path, PathBuf};

use super::link::Link;

pub use platform::Notices;

const MOST: usize = 3;
const MANY: &str = "yoru-many";
const LARGEST_PICTURE: usize = 3 << 20;
const KEPT_PICTURES: usize = 24;
const PICTURE: &str = "alert-";

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Alert {
    pub id: i64,
    pub kind: String,
    pub show: i64,
    pub episode: u32,
    pub title: String,
    pub body: String,
    pub name: String,
    pub read: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    Download,
    UpNext,
    Follow,
    Plan,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Notice {
    pub tag: String,
    pub title: String,
    pub body: String,
    pub link: Link,
    pub buttons: Vec<Button>,
    pub picture: Option<PathBuf>,
    pub quiet: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Click {
    pub tag: String,
    pub button: Option<Button>,
}

impl Button {
    const ALL: [Self; 4] = [Self::Download, Self::UpNext, Self::Follow, Self::Plan];

    fn id(self) -> &'static str {
        match self {
            Self::Download => "download",
            Self::UpNext => "upnext",
            Self::Follow => "follow",
            Self::Plan => "plan",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Download => "Download",
            Self::UpNext => "Up next",
            Self::Follow => "Follow",
            Self::Plan => "Add to Plan to watch",
        }
    }

    fn read(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|button| button.id() == id)
    }
}

impl Alert {
    pub fn tag(&self) -> String {
        format!("yoru-{}", self.id)
    }

    fn link(&self) -> Link {
        let settings = |tab: &str| Link::Page { name: "settings", query: format!("tab={tab}") };
        match self.kind.as_str() {
            "update" => settings("About"),
            "restore" => settings("Library"),
            _ if self.show == 0 => Link::Page { name: "notifications", query: String::new() },
            "delay" | "season" => Link::Show(self.show),
            _ => Link::Watch { show: self.show, episode: self.episode.max(1) },
        }
    }

    fn notice(&self) -> Notice {
        let release = self.kind == "release";
        let named = release && !self.name.is_empty();
        let (title, body) = if named { (&self.name, &self.title) } else { (&self.title, &self.body) };
        let buttons = match self.kind.as_str() {
            "release" if self.show != 0 => vec![Button::Download, Button::UpNext],
            "season" if self.show != 0 => vec![Button::Follow, Button::Plan],
            _ => Vec::new(),
        };
        let (title, body) = (title.clone(), body.clone());
        Notice { tag: self.tag(), title, body, link: self.link(), buttons, picture: None, quiet: false }
    }
}

pub fn fresh(feed: &[Alert], seen: Option<i64>) -> (Vec<Notice>, i64) {
    let newest = feed.iter().map(|alert| alert.id).max().or(seen).unwrap_or(0);
    let Some(seen) = seen else { return (Vec::new(), newest) };
    let mut new: Vec<_> = feed.iter().filter(|alert| alert.id > seen && !alert.read).collect();
    new.sort_by_key(|alert| alert.id);
    if new.len() <= MOST {
        return (new.into_iter().map(Alert::notice).collect(), newest);
    }
    let many = Notice {
        tag: MANY.into(),
        title: format!("{} new alerts", new.len()),
        body: "Open Yoru to see them.".into(),
        link: Link::Page { name: "notifications", query: String::new() },
        buttons: Vec::new(),
        picture: None,
        quiet: false,
    };
    (vec![many], newest)
}

pub fn keep_picture(folder: &Path, id: i64, bytes: &[u8]) -> io::Result<PathBuf> {
    let kind = match bytes {
        [0xff, 0xd8, 0xff, ..] => "jpg",
        [0x89, b'P', b'N', b'G', ..] => "png",
        _ => return Err(io::ErrorKind::InvalidData.into()),
    };
    if bytes.len() > LARGEST_PICTURE {
        return Err(io::ErrorKind::FileTooLarge.into());
    }
    std::fs::create_dir_all(folder)?;
    let path = folder.join(format!("{PICTURE}{id}.{kind}"));
    std::fs::write(&path, bytes)?;
    let mut kept: Vec<_> = std::fs::read_dir(folder)?
        .flatten()
        .filter(|entry| entry.file_name().to_string_lossy().starts_with(PICTURE) && entry.path() != path)
        .filter_map(|entry| Some((entry.metadata().ok()?.modified().ok()?, entry.path())))
        .collect();
    kept.sort();
    for (_, old) in kept.iter().rev().skip(KEPT_PICTURES - 1) {
        let _ = std::fs::remove_file(old);
    }
    Ok(path)
}

fn plain(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for letter in text.chars() {
        match letter {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            '\n' | '\t' => out.push(' '),
            '\u{fffe}' | '\u{ffff}' => {}
            letter if letter.is_control() => {}
            letter => out.push(letter),
        }
    }
    out
}

fn file_link(path: &Path) -> Option<String> {
    let mut link = String::from("file:///");
    for byte in path.to_str()?.replace('\\', "/").bytes() {
        if byte.is_ascii_alphanumeric() || b"/:-_.~".contains(&byte) {
            link.push(byte as char);
        } else {
            link.push_str(&format!("%{byte:02X}"));
        }
    }
    Some(link)
}

fn card(notice: &Notice, links: bool) -> String {
    let mut card = String::from("<toast");
    if links {
        card.push_str(&format!(" activationType=\"protocol\" launch=\"{}\"", plain(&notice.link.address())));
    }
    card.push_str("><visual><binding template=\"ToastGeneric\">");
    for text in [&notice.title, &notice.body].into_iter().filter(|text| !text.is_empty()) {
        card.push_str(&format!("<text>{}</text>", plain(text)));
    }
    if let Some(picture) = notice.picture.as_deref().and_then(file_link) {
        card.push_str(&format!("<image placement=\"hero\" src=\"{picture}\"/>"));
    }
    card.push_str("</binding></visual>");
    if !notice.buttons.is_empty() {
        card.push_str("<actions>");
        for button in &notice.buttons {
            card.push_str(&format!("<action content=\"{}\" arguments=\"{}\"/>", button.label(), button.id()));
        }
        card.push_str("</actions>");
    }
    if notice.quiet {
        card.push_str("<audio silent=\"true\"/>");
    }
    card.push_str("</toast>");
    card
}

#[cfg(windows)]
mod platform {
    use std::collections::VecDeque;

    use windows::Data::Xml::Dom::XmlDocument;
    use windows::Foundation::TypedEventHandler;
    use windows::UI::Notifications::{
        NotificationSetting, ToastActivatedEventArgs, ToastNotification, ToastNotificationManager, ToastNotifier,
    };
    use windows::core::{HSTRING, IInspectable, Interface, Ref, Result, h};

    use super::super::{Post, identity};
    use super::{Button, Click, Notice, card};

    const REMEMBERED: usize = 32;

    pub struct Notices {
        notifier: ToastNotifier,
        post: Post<Click>,
        links: bool,
        shown: VecDeque<(ToastNotification, bool)>,
    }

    impl Notices {
        pub fn new(post: Post<Click>, links: bool) -> Result<Self> {
            let notifier = ToastNotificationManager::CreateToastNotifierWithId(&identity::APP.into())?;
            Ok(Self { notifier, post, links, shown: VecDeque::new() })
        }

        pub fn allowed(&self) -> bool {
            self.notifier.Setting().is_ok_and(|setting| setting == NotificationSetting::Enabled)
        }

        pub(super) fn made(&self, notice: &Notice) -> Result<ToastNotification> {
            let page = XmlDocument::new()?;
            page.LoadXml(&card(notice, self.links).into())?;
            let toast = ToastNotification::CreateToastNotification(&page)?;
            toast.SetTag(&HSTRING::from(&notice.tag))?;
            toast.SetGroup(h!("yoru"))?;
            let (post, tag) = (self.post.clone(), notice.tag.clone());
            toast.Activated(&TypedEventHandler::new(move |_, event: Ref<IInspectable>| {
                let asked = event.ok()?.cast::<ToastActivatedEventArgs>()?.Arguments()?;
                post.send(Click { tag: tag.clone(), button: Button::read(&asked.to_string_lossy()) });
                Ok(())
            }))?;
            Ok(toast)
        }

        pub fn show(&mut self, notice: &Notice) -> Result<()> {
            let toast = self.made(notice)?;
            self.notifier.Show(&toast)?;
            if self.shown.len() == REMEMBERED {
                self.shown.pop_front();
            }
            self.shown.push_back((toast, !self.links || !notice.buttons.is_empty()));
            Ok(())
        }

        pub fn close(&mut self, tag: &str) -> Result<()> {
            let tag = HSTRING::from(tag);
            self.shown.retain(|(toast, _)| toast.Tag().is_ok_and(|shown| shown != tag));
            ToastNotificationManager::History()?.RemoveGroupedTagWithId(&tag, h!("yoru"), &identity::APP.into())
        }
    }

    impl Drop for Notices {
        fn drop(&mut self) {
            for (toast, _) in self.shown.iter().filter(|(_, needs_us)| *needs_us) {
                let _ = self.notifier.Hide(toast);
            }
        }
    }
}

#[cfg(not(windows))]
mod platform {
    use anyhow::Result;

    use super::super::Post;
    use super::{Click, Notice};

    pub struct Notices;

    impl Notices {
        pub fn new(_: Post<Click>, _: bool) -> Result<Self> {
            Ok(Self)
        }

        pub fn allowed(&self) -> bool {
            false
        }

        pub fn show(&mut self, _: &Notice) -> Result<()> {
            Ok(())
        }

        pub fn close(&mut self, _: &str) -> Result<()> {
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn alert(id: i64, kind: &str) -> Alert {
        Alert {
            id,
            kind: kind.into(),
            show: 21,
            episode: 4,
            title: "Episode 4 is out".into(),
            body: "Body".into(),
            name: "One Piece".into(),
            read: false,
        }
    }

    #[test]
    fn each_kind_says_what_it_says_today() {
        let told = |kind| {
            let notice = alert(7, kind).notice();
            (notice.title, notice.body, notice.link.address(), notice.buttons)
        };
        let (episode, body) = ("Episode 4 is out".to_string(), "Body".to_string());
        let ready = vec![Button::Download, Button::UpNext];
        assert_eq!(told("release"), ("One Piece".into(), episode.clone(), "yoru://watch/21/4".into(), ready));
        assert_eq!(told("delay"), (episode.clone(), body.clone(), "yoru://anime/21".into(), vec![]));
        let new = vec![Button::Follow, Button::Plan];
        assert_eq!(told("season"), (episode.clone(), body.clone(), "yoru://anime/21".into(), new));
        assert_eq!(told("update"), (episode.clone(), body.clone(), "yoru://settings?tab=About".into(), vec![]));
        assert_eq!(told("restore"), (episode, body, "yoru://settings?tab=Library".into(), vec![]));
        let lost = Alert { show: 0, ..alert(7, "release") }.notice();
        assert_eq!((lost.link.address(), lost.buttons), ("yoru://notifications".into(), vec![]));
    }

    #[test]
    fn only_new_unread_alerts_show_and_a_flood_becomes_one() {
        let feed: Vec<_> = (1..=6).rev().map(|id| alert(id, "release")).collect();
        assert_eq!(fresh(&feed, None), (vec![], 6));
        assert_eq!(fresh(&feed, Some(6)), (vec![], 6));
        assert_eq!(fresh(&[], Some(9)), (vec![], 9));
        assert_eq!(fresh(&feed, Some(900)), (vec![], 6));
        let (some, seen) = fresh(&feed, Some(3));
        assert_eq!(
            (some.iter().map(|n| n.tag.as_str()).collect::<Vec<_>>(), seen),
            (vec!["yoru-4", "yoru-5", "yoru-6"], 6)
        );
        let (many, _) = fresh(&feed, Some(0));
        assert_eq!((many.len(), many[0].title.as_str()), (1, "6 new alerts"));
        let read: Vec<_> = feed.into_iter().map(|alert| Alert { read: true, ..alert }).collect();
        assert_eq!(fresh(&read, Some(0)), (vec![], 6));
    }

    #[test]
    fn old_pictures_make_room() {
        let folder = std::env::temp_dir().join(format!("yoru-notices-{}", std::process::id()));
        for id in 0..40 {
            keep_picture(&folder, id, b"\x89PNG....").unwrap();
        }
        assert!(folder.join("alert-39.png").is_file());
        assert_eq!(std::fs::read_dir(&folder).unwrap().count(), KEPT_PICTURES);
        assert!(keep_picture(&folder, 41, b"<html>").is_err());
        assert!(keep_picture(&folder, 41, &[0xff; LARGEST_PICTURE + 1]).is_err());
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn windows_reads_the_card_back_word_for_word() {
        use windows::Data::Xml::Dom::XmlDocument;

        let title = "Tom & \"Jerry\" <3 '日本'\u{1}\u{b}";
        let notice = Notice {
            title: title.into(),
            link: Link::Shared("https://a.b/together/x?k=1&m=<2>".into()),
            picture: Some(r"C:\Neuer Ordner é\a#1.png".into()),
            quiet: true,
            ..alert(7, "release").notice()
        };
        let page = XmlDocument::new().unwrap();
        page.LoadXml(&card(&notice, true).into()).unwrap();
        let words = page.GetElementsByTagName(&"text".into()).unwrap().Item(0).unwrap().InnerText().unwrap();
        assert_eq!(words.to_string(), "Tom & \"Jerry\" <3 '日本'");
        let toast = page.DocumentElement().unwrap();
        let read = |name: &str| toast.GetAttribute(&name.into()).unwrap().to_string();
        assert_eq!(read("launch"), notice.link.address());
        assert_eq!(read("activationType"), "protocol");
        assert!(card(&notice, true).contains("src=\"file:///C:/Neuer%20Ordner%20%C3%A9/a%231.png\""));
        assert!(!card(&notice, false).contains("protocol"));
    }

    #[cfg(windows)]
    #[test]
    fn a_notice_is_made_without_being_shown() {
        let (post, _news) = super::super::post();
        let notices = Notices::new(post, true).unwrap();
        let toast = notices.made(&alert(7, "season").notice()).unwrap();
        assert_eq!(toast.Tag().unwrap().to_string(), "yoru-7");
        assert_eq!(toast.Group().unwrap().to_string(), "yoru");
    }
}
