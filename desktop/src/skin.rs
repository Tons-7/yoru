use futures::StreamExt as _;
use gpui::{App, AppContext, Context, Entity, Global, Task};
use gpui_kit::base::apply_system_reduce_motion;

use crate::look::{self, System, Taste};
use crate::pages::settings::{self, own};
use crate::rules::theme::{Colour, Theme, Wallpaper};
use crate::server::settings::Prefs;
use crate::state::fetching::PrefsOf;
use crate::state::store::{Watch, watch};
use crate::system::motion::{self, Comfort, Follower};

struct Worn(#[allow(dead_code)] Entity<Skin>);

impl Global for Worn {}

struct Skin {
    prefs: Watch<PrefsOf>,
    comfort: Comfort,
    _follower: Option<Follower>,
    _news: Option<Task<()>>,
}

fn system(comfort: &Comfort) -> Option<System> {
    let [window, window_text, button, button_text, chosen, chosen_text, link, off] =
        comfort.colours.filter(|_| comfort.contrast)?.map(Colour::rgb);
    Some(System { window, window_text, button, button_text, chosen, chosen_text, link, off })
}

pub fn taste(prefs: Option<&Prefs>, comfort: &Comfort) -> Taste {
    let word = |key: &str| prefs.map_or("", |prefs| prefs.word(key));
    let accent = Colour::parse(word("display.accent"));
    let theme = match Theme::of(word("display.theme")) {
        Theme::Custom if accent.is_none() => Theme::default(),
        theme => theme,
    };
    Taste {
        theme,
        accent: accent.filter(|_| theme == Theme::Custom),
        pure_black: word("display.black") == "true",
        strong: comfort.contrast,
        system: system(comfort),
        wallpaper: None,
    }
}

fn on_wallpaper(taste: Taste, comfort: &Comfort, asked: bool) -> Taste {
    match comfort.wallpaper.filter(|_| asked).map(Wallpaper::of) {
        None => taste,
        wallpaper => Taste { theme: Theme::Wallpaper, accent: None, wallpaper, ..taste },
    }
}

pub fn worn(prefs: Option<&Prefs>, comfort: &Comfort, cx: &App) -> Taste {
    on_wallpaper(taste(prefs, comfort), comfort, own::get(own::WALLPAPER, cx) == "1")
}

impl Skin {
    fn new(cx: &mut Context<Self>) -> Self {
        let (follower, news) = motion::follow().ok().unzip();
        let news = news.map(|mut news| {
            cx.spawn(async move |skin, cx| {
                while let Some(comfort) = news.next().await {
                    let told = skin.update(cx, |skin: &mut Self, cx| {
                        if cfg!(target_os = "android") {
                            settings::follow_comfort(cx);
                            if skin.comfort.day_clock != comfort.day_clock {
                                cx.refresh_windows();
                            }
                        } else if skin.comfort.still != comfort.still {
                            apply_system_reduce_motion(cx);
                        }
                        if !cfg!(target_os = "android") && skin.comfort.text != comfort.text {
                            motion::keep_text(comfort.text);
                            settings::follow_comfort(cx);
                        }
                        skin.comfort = comfort;
                        skin.wear(cx);
                    });
                    if told.is_err() {
                        return;
                    }
                }
            })
        });
        cx.observe_self(Self::wear).detach();
        if cfg!(target_os = "android") {
            let own = own::install(cx);
            cx.observe(&own, |skin, _, cx| skin.wear(cx)).detach();
        }
        let skin = Self { prefs: watch(PrefsOf(0), cx), comfort: motion::now(), _follower: follower, _news: news };
        skin.put_on(cx);
        skin
    }

    fn wear(&mut self, cx: &mut Context<Self>) {
        self.put_on(cx);
    }

    fn put_on(&self, cx: &mut App) {
        let prefs = self.prefs.data(cx);
        look::apply(worn(prefs.as_deref(), &self.comfort, cx), cx);
    }
}

pub fn wear(cx: &mut App) {
    let skin = cx.new(Skin::new);
    cx.set_global(Worn(skin));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn prefs(set: &[(&str, &str)]) -> Prefs {
        let own = |(key, value): &(&str, &str)| (key.to_string(), value.to_string());
        Prefs { effective: set.iter().map(own).collect(), ..Prefs::default() }
    }

    #[test]
    fn every_saved_theme_is_worn() {
        for theme in Theme::ALL {
            let saved =
                prefs(&[("display.theme", theme.id()), ("display.black", "true"), ("display.accent", "#cc5384")]);
            let taste = taste(Some(&saved), &Comfort::default());
            assert_eq!((taste.theme, taste.pure_black), (theme, true));
            assert_eq!(taste.accent.is_some(), theme == Theme::Custom);
        }
    }

    #[test]
    fn a_custom_theme_without_a_colour_is_the_usual_one() {
        let saved = prefs(&[("display.theme", "custom"), ("display.accent", "")]);
        assert_eq!(taste(Some(&saved), &Comfort::default()), Taste::default());
        assert_eq!(taste(None, &Comfort::default()), Taste::default());
    }

    #[test]
    fn the_wallpaper_is_worn_only_when_asked_and_known() {
        let saved = taste(Some(&prefs(&[("display.theme", "tide"), ("display.black", "true")])), &Comfort::default());
        let colours = [0xe4f7d8, 0xcdeeb8, 0xb1d29d, 0x96b784, 0x4a683b, 0x335025, 0x2f312c];
        let known = Comfort { wallpaper: Some(colours), ..Comfort::default() };
        assert_eq!(on_wallpaper(saved, &Comfort::default(), true), saved);
        assert_eq!(on_wallpaper(saved, &known, false), saved);
        let worn = on_wallpaper(saved, &known, true);
        assert_eq!((worn.theme, worn.pure_black), (Theme::Wallpaper, true));
        assert_eq!(worn.wallpaper, Some(Wallpaper::of(colours)));
    }

    #[test]
    fn a_contrast_theme_of_the_system_wins() {
        let colours = Some([0x000000, 0xffffff, 0x101010, 0xffff00, 0x00ffff, 0x000001, 0x8080ff, 0x00ff00]);
        let comfort = Comfort { contrast: true, colours, ..Comfort::default() };
        let worn = taste(Some(&prefs(&[("display.theme", "moon")])), &comfort).system.unwrap();
        assert_eq!((worn.window, worn.button_text), (Colour::BLACK, Colour::rgb(0xffff00)));
        let calm = Comfort { contrast: false, ..comfort };
        assert_eq!(taste(None, &calm).system, None);
    }
}
