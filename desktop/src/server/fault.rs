use std::collections::BTreeMap;

const UNREACHABLE: &str = "Can't reach Yoru. Check the connection and try again.";
const CUT: &str = "Yoru's answer was cut off. Try again.";
const NO_ROOM: u16 = 507;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trouble {
    Unreachable,
    Cut,
    Unreadable,
    NotPaired,
    NotApproved,
    NotAllowed,
    Missing,
    Conflict,
    CatalogueDown,
    DriveFull,
    Refused,
    Failed,
    OwnFile,
    Stopped,
}

shapes! {
    Details {
        error: String,
        code: String,
        needs: String,
        failed: i64,
        approval: String,
        anilist_down: bool,
        full_drive: String,
        busy: bool,
        existing: bool,
        modified: i64,
        allowed: Vec<String>,
        min: i64,
        max: i64,
        not_out: bool,
        unaired: bool,
        raw_available: bool,
        raw_title: String,
        paths: BTreeMap<String, String>,
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Fault {
    pub trouble: Trouble,
    pub status: u16,
    pub words: String,
    pub cause: String,
    pub details: Box<Details>,
}

impl std::fmt::Display for Fault {
    fn fmt(&self, out: &mut std::fmt::Formatter) -> std::fmt::Result {
        out.write_str(&self.words)
    }
}

impl std::error::Error for Fault {}

impl Fault {
    fn new(trouble: Trouble, words: &str, cause: &str) -> Self {
        Self { trouble, status: 0, words: words.into(), cause: cause.into(), details: Box::default() }
    }

    pub(crate) fn unreachable(cause: &str) -> Self {
        Self::new(Trouble::Unreachable, UNREACHABLE, cause)
    }

    pub(crate) fn cut(cause: &str) -> Self {
        Self::new(Trouble::Cut, CUT, cause)
    }

    pub(crate) fn unreadable(path: &str, cause: &serde_json::Error) -> Self {
        let place = path.split('?').next().unwrap_or(path);
        Self::new(
            Trouble::Unreadable,
            "Yoru's answer couldn't be read. Update both sides and try again.",
            &format!("{place}: {cause}"),
        )
    }

    pub(crate) fn own_file(cause: &std::io::Error) -> Self {
        use std::io::ErrorKind::{QuotaExceeded, StorageFull};
        let full = matches!(cause.kind(), StorageFull | QuotaExceeded);
        let own = Self::new(
            Trouble::OwnFile,
            "That file couldn't be opened or written. Check the folder and its free space.",
            &cause.to_string(),
        );
        Self { status: if full { NO_ROOM } else { 0 }, ..own }
    }

    pub fn no_room_here(&self) -> bool {
        self.trouble == Trouble::OwnFile && self.status == NO_ROOM
    }

    pub(crate) fn stopped() -> Self {
        Self::new(Trouble::Stopped, "Stopped.", "")
    }

    pub(crate) fn words(trouble: Trouble, words: &str) -> Self {
        Self::new(trouble, words, "")
    }

    pub(crate) fn answered(status: u16, body: &[u8]) -> Self {
        let details: Details = super::read(body).unwrap_or_else(|_| told_in(body));
        let trouble = match status {
            _ if details.anilist_down => Trouble::CatalogueDown,
            _ if !details.approval.is_empty() => Trouble::NotApproved,
            _ if !details.full_drive.is_empty() || status == 507 => Trouble::DriveFull,
            401 => Trouble::NotPaired,
            403 => Trouble::NotAllowed,
            404 => Trouble::Missing,
            409 => Trouble::Conflict,
            500.. => Trouble::Failed,
            _ => Trouble::Refused,
        };
        let words = match details.error.as_str() {
            "" => format!("Yoru couldn't answer just now ({status}). Try again."),
            told => sentence(told),
        };
        Self { trouble, status, words, cause: String::new(), details: Box::new(details) }
    }

    pub fn passes(&self) -> bool {
        matches!(self.trouble, Trouble::Unreachable | Trouble::Cut | Trouble::Failed)
    }

    pub fn away(&self) -> bool {
        self.trouble == Trouble::Unreachable
    }

    pub fn nobody_there(&self) -> bool {
        self.away() || self.status > 500 && self.details.error.is_empty()
    }
}

fn told_in(body: &[u8]) -> Details {
    let value: serde_json::Value = serde_json::from_slice(body).unwrap_or_default();
    let error = value.get("error").and_then(|told| told.as_str()).unwrap_or_default().to_string();
    Details { error, ..Details::default() }
}

fn sentence(told: &str) -> String {
    let mut letters = told.chars();
    match letters.next() {
        Some(first) if told.split(' ').next() != Some("mpv") => first.to_uppercase().to_string() + letters.as_str(),
        _ => told.to_string(),
    }
}
