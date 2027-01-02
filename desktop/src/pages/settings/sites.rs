use gpui::prelude::*;
use gpui::{App, Context, Entity, SharedString, Subscription, Window, div};
use gpui_kit::component::input::{InputEvent, InputState};

use super::act;
use super::bits::{answer, breaks, ear, gone, input, item, line, small, stack, told, typed, write};
use super::facts::Ground;
use super::follow::Follow;
use super::own;
use crate::look::{self, Words, u};
use crate::parts::button::{button, icon_button};
use crate::parts::card::Tone;
use crate::parts::controls::{Choice, field, select, toggle_pill};
use crate::parts::settle::{Beneath as _, slot, under};
use crate::server::live::Stale;
use crate::server::settings::{KnownSite, Site, Sites as KnownSites, Tested};
use crate::server::{Client, Reply};
use crate::state::fetching::SiteList;
use crate::state::store::{self, Change};
use crate::state::undo;

const ID: &str = "release-sites";
const ADD: &str = "site-add";
const TEST: &str = "site-test";
const NYAA: &str = "nyaa";
const KIND: &str = "Kind of site";
const ADDRESS: &str = "Site address";

fn kind_name(kind: &str) -> String {
    match kind {
        NYAA => "Nyaa-style".into(),
        "tokyotosho" => "TokyoTosho".into(),
        other => other.into(),
    }
}

fn usable(sites: &[KnownSite]) -> Vec<Site> {
    sites.iter().filter(|site| site.problem.is_empty()).map(Site::from).collect()
}

fn row_name(sites: &[KnownSite], at: usize) -> SharedString {
    let site = Site::from(&sites[at]);
    let twins = sites[..at].iter().filter(|other| Site::from(*other) == site).count();
    format!("site-{}-{}-{}-{twins}", site.r#type, site.url, site.adult).into()
}

fn put_back(now: Vec<Site>, at: usize, site: Site) -> Option<Vec<Site>> {
    if now.contains(&site) {
        return None;
    }
    let mut next = now;
    next.insert(at.min(next.len()), site);
    Some(next)
}

fn tested_words(got: &Tested) -> String {
    let results = if got.count == 1 { "result" } else { "results" };
    format!("{} {results} · {:.1} s", got.count, got.ms as f64 / 1000.)
}

fn save(id: &str, sites: Vec<Site>, then: impl Fn(&mut App) + 'static, cx: &mut App) {
    send(id, move |yoru| yoru.save_sites(&sites), then, cx);
}

fn send(
    id: &str,
    run: impl Fn(&Client) -> Reply<KnownSites> + Send + Sync + 'static,
    then: impl Fn(&mut App) + 'static,
    cx: &mut App,
) {
    let change = Change::new(run).makes_old(Stale::everything());
    let took = move |got: &KnownSites, cx: &mut App| {
        let got = got.clone();
        store::amend::<SiteList>(move |_, now| *now = got.clone(), cx);
        then(cx);
    };
    act::send(id, change, took, cx);
}

pub struct Sites {
    ground: Entity<Ground>,
    kind: String,
    url: Entity<InputState>,
    adult: bool,
    tested: Option<(Site, Tested)>,
    _ears: [Subscription; 2],
}

impl Sites {
    pub fn new(ground: &Entity<Ground>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let url = input("example.org", "", window, cx);
        let typing = cx.subscribe_in(&url, window, |sites: &mut Self, _, event: &InputEvent, window, cx| match event {
            InputEvent::PressEnter { .. } => sites.add(window, cx),
            InputEvent::Change => {
                if !own::busy(TEST, cx) {
                    own::done(TEST, cx);
                }
                cx.notify();
            }
            _ => {}
        });
        let ears = [typing, ear(ground, cx)];
        Self { ground: ground.clone(), kind: NYAA.into(), url, adult: false, tested: None, _ears: ears }
    }

    fn known(&self, cx: &App) -> Vec<KnownSite> {
        let sites = self.ground.read(cx).sites.as_ref().and_then(|sites| sites.data(cx));
        sites.map(|sites| sites.sites.clone()).unwrap_or_default()
    }

    fn site(&self, cx: &App) -> Site {
        let adult = self.adult && self.kind == NYAA;
        Site { r#type: self.kind.clone(), url: typed(&self.url, cx), adult }
    }

    fn add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let site = self.site(cx);
        if site.url.is_empty() || own::busy(ADD, cx) {
            return;
        }
        let mut next = usable(&self.known(cx));
        next.push(site);
        let (view, handle) = (cx.weak_entity(), window.window_handle());
        let clear = move |cx: &mut App| {
            let view = view.clone();
            let _ = handle.update(cx, |_, window, cx| {
                let _ = view.update(cx, |sites, cx| {
                    sites.tested = None;
                    write(&sites.url, "", window, cx);
                    cx.notify();
                });
            });
        };
        save(ADD, next, clear, cx);
    }

    fn test(&mut self, cx: &mut Context<Self>) {
        let site = self.site(cx);
        if site.url.is_empty() {
            return;
        }
        self.tested = None;
        let (asked, view) = (site.clone(), cx.weak_entity());
        let took = move |got: &Tested, cx: &mut App| {
            let (site, got) = (site.clone(), got.clone());
            let _ = view.update(cx, |sites, cx| {
                sites.tested = Some((site, got));
                cx.notify();
            });
        };
        act::ask_yoru(TEST, move |yoru| yoru.test_site(&asked), took, cx);
    }

    fn raise(&self, at: usize, cx: &mut App) {
        let mut sites = self.known(cx);
        if at == 0 || at >= sites.len() {
            return;
        }
        sites.swap(at, at - 1);
        let words = format!("{} is now number {at}", sites[at - 1].url);
        save(ID, usable(&sites), move |cx| own::tell(ID, words.clone(), cx), cx);
    }

    fn remove(&self, at: usize, cx: &mut App) {
        let mut sites = self.known(cx);
        if at >= sites.len() {
            return;
        }
        let taken = sites.remove(at);
        let site = Site::from(&taken);
        let back = move |cx: &mut App| {
            let (site, words) = (site.clone(), format!("Removed {}", site.url));
            let key = format!("site {}", site.url);
            let undone = move |cx: &mut App| {
                let back = move |yoru: &Client| {
                    let now = yoru.sites()?;
                    match put_back(usable(&now.sites), at, site.clone()) {
                        Some(next) => yoru.save_sites(&next),
                        None => Ok(now),
                    }
                };
                send(ID, back, |_| {}, cx);
            };
            undo::offer(words, &key, undone, cx);
        };
        save(ID, usable(&sites), back, cx);
    }

    fn form(&self, kinds: &[String], cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let site = self.site(cx);
        let (testing, adding, away) = (own::busy(TEST, cx), own::busy(ADD, cx), gone(cx));
        let empty = site.url.is_empty().then(|| SharedString::from("Type the site's address first"));
        let off = away.or(empty);
        let choices: Vec<Choice> = kinds.iter().map(|kind| Choice::new(kind.clone(), kind_name(kind))).collect();
        let (turned, picked) = (cx.entity(), cx.entity());
        let result = self.tested.as_ref().filter(|(asked, _)| *asked == site).map(|(_, got)| {
            let tone = if got.count > 0 { Tone::Good } else { Tone::Wait };
            told("site-tested", tone, tested_words(got), cx)
        });
        let kind = select("site-kind", KIND, self.kind.clone(), choices).on_change(move |kind, _, cx| {
            picked.update(cx, |sites, cx| {
                if !own::busy(TEST, cx) {
                    own::done(TEST, cx);
                }
                sites.kind = kind.to_string();
                cx.notify();
            });
        });
        let named = |words: &'static str| div().flex().flex_col().gap(u(4.)).child(small(words, cx));
        stack()
            .pt(u(8.))
            .child(
                line()
                    .items_end()
                    .child(named(KIND).child(div().flex().child(kind)))
                    .child(named(ADDRESS).flex_1().min_w(u(220.)).child(field("site-url", &self.url, ADDRESS)))
                    .when(self.kind == NYAA, |all| {
                        all.child(toggle_pill("site-adult", "Adult titles only", self.adult).on_change(
                            move |adult, _, cx| {
                                turned.update(cx, |sites, cx| {
                                    sites.adult = adult;
                                    cx.notify();
                                });
                            },
                        ))
                    }),
            )
            .child(
                line()
                    .justify_end()
                    .child(
                        button("site-test", if testing { "Testing…" } else { "Test" })
                            .busy(testing)
                            .off(off.clone())
                            .on_click(cx.listener(|sites, _, _, cx| sites.test(cx))),
                    )
                    .child(
                        button("site-add", if adding { "Adding…" } else { "Add" })
                            .main()
                            .busy(adding)
                            .off(off)
                            .on_click(cx.listener(|sites, _, window, cx| sites.add(window, cx))),
                    ),
            )
            .beneath(under("result-slot", 8., result))
            .child(under("test-slot", 8., answer(TEST, cx)))
            .child(under("add-slot", 8., answer(ADD, cx)))
    }
}

impl Render for Sites {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = look::of(cx).clone();
        let ground = self.ground.read(cx);
        let (host, follow) = (ground.host(cx), ground.follow.clone());
        let Some(all) = ground.sites.as_ref().and_then(|sites| sites.data(cx)) else {
            return stack().child(small("Loading…", cx));
        };
        let away = gone(cx);
        let saving = own::busy(ID, cx).then(|| SharedString::from("Saving…"));
        let off = away.or(saving);
        let many = all.sites.len() > 1;
        let rows: Vec<_> = all
            .sites
            .iter()
            .enumerate()
            .map(|(at, site)| {
                let first = at == 0 && many;
                let first = if first { " · first choice when several sites have the same release" } else { "" };
                let about = format!("{}{first}", kind_name(&site.r#type));
                let up_off = off.clone().or_else(|| (at == 0).then(|| "Already first".into()));
                let problem = (!site.problem.is_empty())
                    .then(|| format!("{}. Left out when the list is next saved.", site.problem));
                item(row_name(&all.sites, at), site.url.clone(), about, cx)
                    .when(site.adult, |row| {
                        row.child(div().small_words().text_color(look.muted).child("Adult titles only"))
                    })
                    .when(host, |row| {
                        let up = icon_button("site-up", "arrow-up", format!("Move {} up", site.url))
                            .off(up_off)
                            .on_click(cx.listener(move |sites, _, _, cx| sites.raise(at, cx)));
                        let remove = icon_button("site-remove", "trash", format!("Remove {}", site.url))
                            .off(off.clone())
                            .on_click(cx.listener(move |sites, _, _, cx| sites.remove(at, cx)));
                        let gap = if many { 4. } else { 0. };
                        row.child(
                            div().flex().flex_none().gap(u(gap)).when(many, |tools| tools.child(up)).child(remove),
                        )
                    })
                    .children(problem.map(|words| told(("site-problem", at), Tone::Bad, words, cx)))
            })
            .collect();
        let rows = Follow::each(follow.as_ref(), "site", rows, cx);
        let nothing = match (rows.is_empty(), host) {
            (false, _) => None,
            (_, true) => Some("Yoru ships with no torrent sites. Add one below: its feed type and address."),
            _ => Some("No release sites yet. Add one on the computer Yoru runs on."),
        };
        let from = (!all.saved && !all.sites.is_empty()).then(|| {
            let file = if all.config_path.is_empty() { "config.toml" } else { &all.config_path };
            let file = breaks(file);
            format!("From {file}. A change here moves the list into Yoru, and config.toml's blocks are then ignored.")
        });
        let elsewhere = (!host && !all.sites.is_empty()).then_some("Change sites from the computer Yoru runs on.");
        let form = host.then(|| self.form(&all.kinds, cx));
        stack()
            .gap(u(0.))
            .children(rows)
            .children(nothing.map(|words| small(words, cx)))
            .children(from.map(|words| small(words, cx).pt(u(8.))))
            .child(slot("answer-slot", answer(ID, cx)))
            .children(elsewhere.map(|words| small(words, cx).pt(u(8.))))
            .children(form)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn site(url: &str) -> Site {
        Site { r#type: NYAA.into(), url: url.into(), adult: false }
    }

    #[test]
    fn a_removed_site_goes_back_to_its_place_once() {
        let now = vec![site("a"), site("c")];
        let next = put_back(now.clone(), 1, site("b")).unwrap();
        assert_eq!(next.iter().map(|site| site.url.as_str()).collect::<Vec<_>>(), ["a", "b", "c"]);
        assert!(put_back(next, 1, site("b")).is_none());
        assert_eq!(put_back(now, 9, site("z")).unwrap().last().unwrap().url, "z");
    }

    #[test]
    fn a_broken_site_is_left_out_when_the_list_is_saved() {
        let known = |url: &str, problem: &str| KnownSite {
            r#type: NYAA.into(),
            url: url.into(),
            problem: problem.into(),
            ..KnownSite::default()
        };
        assert_eq!(usable(&[known("a", ""), known("b", "no such type")]), [site("a")]);
    }

    #[test]
    fn a_site_keeps_its_name_when_it_moves_up() {
        let known = |url: &str| KnownSite { r#type: NYAA.into(), url: url.into(), ..KnownSite::default() };
        let (before, after) = ([known("a"), known("b"), known("b")], [known("b"), known("a"), known("b")]);
        assert_eq!(row_name(&before, 1), row_name(&after, 0));
        assert_ne!(row_name(&before, 1), row_name(&before, 2));
    }

    #[test]
    fn a_test_says_what_came_back() {
        assert_eq!(tested_words(&Tested { count: 1, ms: 840 }), "1 result · 0.8 s");
        assert_eq!(tested_words(&Tested { count: 75, ms: 1230 }), "75 results · 1.2 s");
    }
}
