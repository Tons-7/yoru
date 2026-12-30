use gpui::{AppContext as _, Context, Task};

use crate::server::{Client, Reply};
use crate::state::store;

pub fn ask<V: 'static, T: Send + 'static>(
    cx: &mut Context<V>,
    work: impl FnOnce(&Client) -> Reply<T> + Send + 'static,
    then: impl FnOnce(&mut V, Reply<T>, &mut Context<V>) + 'static,
) -> Task<()> {
    let yoru = store::here(cx).read(cx).yoru().clone();
    away(cx, move || work(&yoru), then)
}

pub fn away<V: 'static, T: Send + 'static>(
    cx: &mut Context<V>,
    work: impl FnOnce() -> T + Send + 'static,
    then: impl FnOnce(&mut V, T, &mut Context<V>) + 'static,
) -> Task<()> {
    let done = cx.background_spawn(async move { work() });
    cx.spawn(async move |this, cx| {
        let got = done.await;
        this.update(cx, |view, cx| then(view, got, cx)).ok();
    })
}

const NAMES: [(&str, &[&str]); 14] = [
    ("English", &["en", "eng", "english"]),
    ("Spanish", &["es", "spa", "spanish"]),
    ("Portuguese", &["pt", "por", "portuguese"]),
    ("French", &["fr", "fre", "fra", "french"]),
    ("German", &["de", "ger", "deu", "german"]),
    ("Italian", &["it", "ita", "italian"]),
    ("Russian", &["ru", "rus", "russian"]),
    ("Arabic", &["ar", "ara", "arabic"]),
    ("Chinese", &["zh", "chi", "zho", "chinese"]),
    ("Korean", &["ko", "kor", "korean"]),
    ("Indonesian", &["id", "ind", "indonesian"]),
    ("Vietnamese", &["vi", "vie", "vietnamese"]),
    ("Thai", &["th", "tha", "thai"]),
    ("Japanese", &["ja", "jpn", "jap", "japanese"]),
];

pub fn language(tag: &str) -> Option<String> {
    let main = tag.trim().split(['-', '_']).next().unwrap_or_default().to_lowercase();
    if main.is_empty() || main == "und" {
        return None;
    }
    let known = NAMES.iter().find(|(_, tags)| tags.contains(&main.as_str()));
    Some(known.map_or_else(|| main.to_uppercase(), |(name, _)| (*name).to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn languages_have_names() {
        assert_eq!(language("pt-BR").as_deref(), Some("Portuguese"));
        assert_eq!(language("ENG").as_deref(), Some("English"));
        assert_eq!(language("pol").as_deref(), Some("POL"));
        assert_eq!((language("und"), language(" ")), (None, None));
    }
}
