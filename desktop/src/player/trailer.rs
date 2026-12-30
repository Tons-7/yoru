use std::time::Duration;

use futures::StreamExt as _;
use gpui::prelude::*;
use gpui::{
    AnyElement, AnyWindowHandle, App, Bounds, Context, EventEmitter, FocusHandle, Focusable, MouseButton,
    NavigationDirection, Pixels, Role, SharedString, Subscription, Task, Window, black, canvas, div, white,
};
use gpui_kit::TestSupportExt as _;

use super::Back;
use super::bits::{control, glass};
use super::media::number_of;
use crate::look::{Words, u};
use crate::parts::BAR;
use crate::parts::button::{button, spinner};
use crate::parts::caption::{lights_room, moves_window, window_buttons};
use crate::parts::layers;
use crate::state::folder;
use crate::state::store::here;
use crate::system::web::{Area, Page, Told, Web, ready};
use crate::system::{News, post};

const PLAYER: &str = "https://www.youtube-nocookie.com/embed/";
const TOP: f32 = 64.;
const BOTTOM: f32 = 76.;
const SIDE: f32 = 24.;
const SHAPE: f32 = 16. / 9.;
const TOO_SLOW: Duration = Duration::from_secs(20);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Clip {
    pub title: SharedString,
    pub ids: Vec<String>,
}

pub struct Shut;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    Getting,
    Showing,
    Failed,
}

pub struct Trailer {
    pub clip: Clip,
    at: usize,
    state: State,
    web: Option<Web>,
    whole: bool,
    made_full: bool,
    focus: FocusHandle,
    stage: FocusHandle,
    window: AnyWindowHandle,
    news: Task<()>,
    _seen: [Subscription; 2],
}

impl EventEmitter<Shut> for Trailer {}

impl Focusable for Trailer {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

pub fn on_youtube(id: &str) -> String {
    format!("https://www.youtube.com/watch?v={id}")
}

pub fn plays_here() -> bool {
    ready()
}

fn page_of(id: &str) -> String {
    let id: String = id.chars().filter(|one| one.is_ascii_alphanumeric() || "-_".contains(*one)).collect();
    format!(
        r#"<!doctype html><html lang="en"><head><meta charset="utf-8"><title>Trailer</title>
<meta name="referrer" content="strict-origin-when-cross-origin">
<style>html,body{{margin:0;height:100%;background:#000;overflow:hidden}}iframe{{display:block;border:0;width:100%;height:100%}}</style>
</head><body><iframe title="Trailer" src="{PLAYER}{id}?autoplay=1&amp;rel=0" onload="this.focus()"
allow="autoplay; encrypted-media; fullscreen; picture-in-picture" allowfullscreen></iframe></body></html>"#
    )
}

fn leads_out(address: &str) -> bool {
    let Some(rest) = address.strip_prefix("https://") else { return false };
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
    ["youtube.com", "youtu.be", "google.com"]
        .iter()
        .any(|site| host == *site || host.strip_suffix(site).is_some_and(|before| before.ends_with('.')))
}

fn fitted(width: f32, height: f32) -> (f32, f32, f32, f32) {
    let wide = width.min(height * SHAPE).max(0.);
    let tall = wide / SHAPE;
    ((width - wide) / 2., (height - tall).max(0.) / 2., wide, tall)
}

fn on_screen(room: Bounds<Pixels>, whole: bool, scale: f32) -> Area {
    let (width, height) = (f32::from(room.size.width), f32::from(room.size.height));
    let (left, top, wide, tall) = if whole { (0., 0., width, height) } else { fitted(width, height) };
    let dot = |side: f32| (side * scale).round() as i32;
    (dot(f32::from(room.origin.x) + left), dot(f32::from(room.origin.y) + top), dot(wide), dot(tall))
}

impl Trailer {
    pub fn new(clip: Clip, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (focus, stage) = (cx.focus_handle(), cx.focus_handle());
        focus.focus(window, cx);
        let entered = cx.on_focus(&stage, window, |trailer: &mut Self, _, _| {
            if let Some(web) = &trailer.web {
                web.enter();
            }
        });
        let moved = cx.observe_window_bounds(window, |trailer: &mut Self, _, _| {
            if let Some(web) = &trailer.web {
                web.moved();
            }
        });
        let mut trailer = Self {
            clip,
            at: 0,
            state: State::Getting,
            web: None,
            whole: false,
            made_full: false,
            focus,
            stage,
            window: window.window_handle(),
            news: Task::ready(()),
            _seen: [entered, moved],
        };
        trailer.open(window, cx);
        trailer
    }

    fn id(&self) -> &str {
        self.clip.ids.get(self.at).map_or("", String::as_str)
    }

    fn open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.web = None;
        (self.whole, self.state) = (false, State::Getting);
        let page = Page {
            address: here(cx).read(cx).yoru().link("/trailer"),
            html: page_of(self.id()),
            quiet: crate::hidden(),
        };
        let (tell, news) = post();
        let made = number_of(window)
            .zip(folder("web"))
            .map(|(window, folder)| Web::open(window, &folder, page, tell).map_err(|error| error.to_string()));
        match made {
            Some(Ok(web)) => self.web = Some(web),
            Some(Err(error)) => {
                eprintln!("trailer: {error}");
                self.state = State::Failed;
            }
            None => self.state = State::Failed,
        }
        self.news = self.listen(news, cx);
        cx.notify();
    }

    fn listen(&self, mut news: News<Told>, cx: &mut Context<Self>) -> Task<()> {
        let home = self.window;
        cx.spawn(async move |trailer, cx| {
            let late = cx.background_executor().timer(TOO_SLOW);
            let late = trailer.update(cx, |_, cx| {
                cx.spawn(async move |trailer, cx| {
                    late.await;
                    trailer.update(cx, |trailer: &mut Self, cx| trailer.gave_up(cx)).ok();
                })
            });
            while let Some(told) = news.next().await {
                let heard = home.update(cx, |_, window, cx| {
                    trailer.update(cx, |trailer, cx| trailer.heard(told, window, cx)).is_ok()
                });
                if !heard.unwrap_or_default() {
                    return;
                }
            }
            drop(late);
        })
    }

    fn gave_up(&mut self, cx: &mut Context<Self>) {
        if self.state == State::Getting {
            (self.state, self.web) = (State::Failed, None);
            cx.notify();
        }
    }

    fn heard(&mut self, told: Told, window: &mut Window, cx: &mut Context<Self>) {
        match told {
            Told::Shown => {
                self.state = State::Showing;
                self.stage.focus(window, cx);
            }
            Told::Broken(why) => {
                eprintln!("trailer: {why}");
                (self.state, self.web) = (State::Failed, None);
                self.fill(false, window);
                self.focus.focus(window, cx);
            }
            Told::Full(whole) => self.fill(whole, window),
            Told::Leave => return self.shut(window, cx),
            Told::Out { forward } => {
                if let Some(web) = &self.web {
                    web.leave();
                }
                self.stage.focus(window, cx);
                if forward {
                    window.focus_next(cx);
                } else {
                    window.focus_prev(cx);
                }
            }
            Told::Outside(address) if leads_out(&address) => cx.open_url(&address),
            Told::Outside(_) => {}
        }
        cx.notify();
    }

    fn fill(&mut self, whole: bool, window: &mut Window) {
        self.whole = whole;
        if whole && !window.is_fullscreen() {
            self.made_full = true;
            crate::turn_full_screen(window);
        } else if !whole && std::mem::take(&mut self.made_full) && window.is_fullscreen() {
            crate::turn_full_screen(window);
        }
    }

    pub fn shut(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.fill(false, window);
        self.web = None;
        cx.emit(Shut);
    }

    fn outside(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        cx.open_url(&on_youtube(self.id()));
        self.shut(window, cx);
    }

    fn other(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.at = (self.at + 1) % self.clip.ids.len().max(1);
        self.open(window, cx);
    }

    fn top_bar(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let line = if self.at == 0 { "Trailer" } else { "The other trailer" };
        let leave = |window: &mut Window, _: &mut App| crate::turn_full_screen(window);
        let named = div()
            .flex()
            .flex_col()
            .min_w_0()
            .px(u(8.))
            .child(div().strong_words().text_color(white()).truncate().child(self.clip.title.clone()))
            .child(div().small_words().text_color(glass(0.75)).child(line));
        div()
            .id("top-bar")
            .flex_none()
            .h(u(TOP))
            .flex()
            .items_start()
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .items_center()
                    .ml(lights_room(window))
                    .pl(u(16.))
                    .pt(u(8.))
                    .gap(u(4.))
                    .child(
                        control("back", "arrow-left", "Back")
                            .tip("Back (Esc)")
                            .on_click(cx.listener(|trailer, _, window, cx| trailer.shut(window, cx))),
                    )
                    .child(named),
            )
            .child(moves_window(div().id("drag").h(u(BAR)).w(u(120.)).flex_none()))
            .when(!window.is_fullscreen(), |it| it.child(window_buttons(white(), glass(0.16), leave, window, cx)))
    }

    fn bottom_bar(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let other = button("other", if self.at == 0 { "The other trailer" } else { "The first trailer" })
            .icon("skip-forward")
            .on_click(cx.listener(|trailer, _, window, cx| trailer.other(window, cx)));
        let youtube = button("youtube", "Watch on YouTube")
            .icon("external-link")
            .on_click(cx.listener(|trailer, _, window, cx| trailer.outside(window, cx)));
        div()
            .id("bottom-bar")
            .flex_none()
            .h(u(BOTTOM))
            .flex()
            .items_center()
            .justify_center()
            .gap(u(8.))
            .children((self.clip.ids.len() > 1).then_some(other))
            .child(youtube)
    }

    fn middle(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let words = match self.state {
            State::Showing => return None,
            State::Getting => "Getting the trailer",
            State::Failed => "YouTube didn't open here",
        };
        let failed = self.state == State::Failed;
        let again = button("again", "Try again")
            .main()
            .on_click(cx.listener(|trailer, _, window, cx| trailer.open(window, cx)));
        let card = div()
            .id("trailer-says")
            .role(Role::Status)
            .aria_label(words)
            .flex()
            .flex_col()
            .items_center()
            .gap(u(20.))
            .when(!failed, |it| it.child(spinner("getting", 32., white())))
            .child(div().strong_words().text_color(white()).child(words))
            .children(failed.then_some(again));
        Some(card.test_support().into_any_element())
    }
}

impl Render for Trailer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (view, whole) = (cx.weak_entity(), self.whole);
        let shows = self.state == State::Showing && !layers::any(window, cx);
        let picture = canvas(
            move |room, window, cx| {
                view.read_with(cx, |trailer, _| {
                    if let Some(web) = &trailer.web {
                        web.lay(on_screen(room, whole, window.scale_factor()));
                        web.show(shows);
                    }
                })
                .ok();
            },
            |_, _, _, _| {},
        );
        let stage =
            div()
                .id("stage")
                .track_focus(&self.stage)
                .tab_index(0)
                .role(Role::Group)
                .aria_label("The trailer, in YouTube's player")
                .relative()
                .flex_1()
                .min_h_0()
                .when(!whole, |it| it.mx(u(SIDE)))
                .child(picture.absolute().inset_0())
                .children(self.middle(cx).map(|card| {
                    div().absolute().inset_0().flex().items_center().justify_center().p(u(SIDE)).child(card)
                }));
        div()
            .id("trailer")
            .role(Role::Dialog)
            .aria_label(format!("Trailer of {}", self.clip.title))
            .key_context("Player")
            .track_focus(&self.focus)
            .on_action(cx.listener(|trailer, _: &Back, window, cx| trailer.shut(window, cx)))
            .on_mouse_down(
                MouseButton::Navigate(NavigationDirection::Back),
                cx.listener(|trailer, _, window, cx| {
                    cx.stop_propagation();
                    trailer.shut(window, cx);
                }),
            )
            .absolute()
            .inset_0()
            .occlude()
            .flex()
            .flex_col()
            .bg(black())
            .text_color(white())
            .text_face()
            .children((!whole).then(|| self.top_bar(window, cx)))
            .child(stage)
            .children((!whole).then(|| self.bottom_bar(cx)))
    }
}

#[cfg(test)]
mod tests {
    use gpui::{point, px, size};

    use super::*;

    #[test]
    fn the_player_keeps_its_shape_in_any_window() {
        assert_eq!(fitted(1600., 900.), (0., 0., 1600., 900.));
        assert_eq!(fitted(2000., 900.), (200., 0., 1600., 900.));
        assert_eq!(fitted(1600., 1000.), (0., 50., 1600., 900.));
        assert_eq!(fitted(0., 0.), (0., 0., 0., 0.));
    }

    #[test]
    fn it_is_laid_in_the_dots_of_the_screen() {
        let room = Bounds::new(point(px(24.), px(64.)), size(px(1600.), px(900.)));
        assert_eq!(on_screen(room, false, 1.5), (36, 96, 2400, 1350));
        let tall = Bounds::new(point(px(0.), px(0.)), size(px(1600.), px(1000.)));
        assert_eq!(on_screen(tall, true, 1.), (0, 0, 1600, 1000));
    }

    #[test]
    fn the_page_holds_only_the_video_asked_for() {
        let page = page_of("tR8YH0G67Rk");
        assert!(page.contains(r#"src="https://www.youtube-nocookie.com/embed/tR8YH0G67Rk?autoplay=1&amp;rel=0""#));
        assert!(page.contains("html,body{margin:0;"));
        assert!(!page_of(r#"a"><script>"#).contains("<script>"));
    }

    #[test]
    fn only_youtube_links_lead_out() {
        for fine in ["https://www.youtube.com/watch?v=a", "https://youtu.be/a", "https://policies.google.com/terms"] {
            assert!(leads_out(fine), "{fine}");
        }
        for odd in
            ["http://www.youtube.com/", "https://notyoutube.com/", "file:///c:/a.exe", "https://a.com/youtube.com"]
        {
            assert!(!leads_out(odd), "{odd}");
        }
    }
}
