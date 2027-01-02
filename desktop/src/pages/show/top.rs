use gpui::prelude::*;
use gpui::{
    AnyElement, App, Context, Div, Entity, FocusHandle, Focusable, SharedString, Window, div, linear_color_stop,
    linear_gradient,
};

use super::about::{About, paragraphs};
use super::acts;
use super::bits::{Letters, Where, held, link};
use super::download::{Choose, Download, Shape};
use super::links;
use super::more;
use super::plan::{self, Fits, Plan, Told};
use super::play::PlayButton;
use super::whole::{Whole, clock};
use crate::actions::Focus;
use crate::images::picture;
use crate::look::{self, Class, Look, Words, u};
use crate::pages::home::room::faded;
use crate::parts::button::{Button, button, icon_button};
use crate::parts::card::CORNER;
use crate::parts::controls::skeleton;
use crate::parts::flight::landing;
use crate::parts::layers::At;
use crate::parts::settle::{arrives, widens};
use crate::parts::stage::{Art, Kind, Scene, chip};
use crate::parts::{BAR, Space, tip};
use crate::rules::show::{
    Fact, ThisShow, delay_hint, facts_line, list_label, list_spoken, other_titles, score_button, score_spoken, synopsis,
};
use crate::server::episodes::Episode;
use crate::server::shows::Page;
use crate::state::fetching::PrefsOf;
use crate::state::store::{Watch, watch};

const NARROW: f32 = 1200.;
const MORE: f32 = 100.;
const ROW: f32 = 56.;
const LINE: f32 = 20.;
const APART: f32 = 8.;
const LETTER: f32 = 7.6;
const BETWEEN: f32 = 8.;
const DOT: f32 = 12.;
const CHIP: f32 = 16.;
const GLOW: f32 = 0.22;
const GLOW_END: f32 = 0.45;

fn glow(written: Option<&str>, tall: f32, from: f32, cx: &App) -> Option<Div> {
    let look = look::of(cx);
    let colour = look::cover_colour(written).filter(|_| !look.plain)?;
    let across = linear_gradient(
        90.,
        linear_color_stop(colour.opacity(0.), from.clamp(0., 0.95)),
        linear_color_stop(colour.opacity(GLOW), 1.),
    );
    let up = linear_gradient(0., linear_color_stop(look.page, 0.), linear_color_stop(look.page.opacity(0.), GLOW_END));
    let shade = div().absolute().inset_0().bg(up);
    Some(div().absolute().left_0().top_0().w_full().h(u(tall)).bg(across).child(shade))
}

pub struct Top {
    whole: Entity<Whole>,
    scene: Entity<Scene>,
    play: Entity<PlayButton>,
    download: Entity<Download>,
    usual: Watch<PrefsOf>,
    list_at: Where,
    score_at: Where,
    more_at: Where,
    about: Entity<About>,
}

impl Focusable for Top {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.play.focus_handle(cx)
    }
}

impl Top {
    pub fn new(whole: Entity<Whole>, choose: Choose, about: Entity<About>, cx: &mut Context<Self>) -> Self {
        cx.observe(&whole, |_, _, cx| cx.notify()).detach();
        cx.observe(&about, |_, _, cx| cx.notify()).detach();
        let (own, get) = (whole.clone(), whole.clone());
        Self {
            whole,
            scene: cx.new(|_| Scene::new()),
            play: cx.new(|cx| PlayButton::new(own, cx)),
            download: cx.new(|cx| Download::new(get, choose, cx)),
            usual: watch(PrefsOf(0), cx),
            list_at: Where::default(),
            score_at: Where::default(),
            more_at: Where::default(),
            about,
        }
    }

    pub fn getter(&self) -> Entity<Download> {
        self.download.clone()
    }

    pub fn list(&self, focus: Focus, window: &mut Window, cx: &mut App) {
        let small = Space::of(window).class == Class::S;
        let at = if focus == Focus::Score && !small { &self.score_at } else { &self.list_at };
        acts::list(&self.whole, focus, At::Under(at.get()), window, cx);
    }

    pub fn more(&self, window: &mut Window, cx: &mut App) {
        let class = Space::of(window).class;
        let summary = self.whole.read(cx).page(cx).map(|page| self.summary(&page, cx)).unwrap_or_default();
        more::open(&self.whole, &self.download, class, summary, At::UnderRight(self.more_at.get()), window, cx);
    }

    pub fn download(&self, window: &mut Window, cx: &mut App) {
        let small = Space::of(window).class == Class::S;
        self.download.update(cx, |download, cx| {
            if small {
                download.stand_at(self.more_at.get());
            }
            download.press(window, cx);
        });
    }

    fn summary(&self, page: &Page, cx: &App) -> String {
        let prefs = self.whole.read(cx).prefs(cx);
        let alerts_off = self.usual.data(cx).is_some_and(|prefs| prefs.word("notify.enabled") == "false");
        ThisShow { follow: &page.notify, status: page.list_status, prefs: prefs.as_deref(), alerts_off }.summary()
    }

    fn buttons(&self, page: &Page, trailer: Option<Button>, space: Space, cx: &mut Context<Self>) -> Div {
        let class = space.class;
        let under = plan::under(space);
        let show = acts::show_of(page).now(cx);
        let tight = class == Class::L && space.page < NARROW;
        let gets = !self.download.read(cx).nothing_out(cx);
        let score = show.score.unwrap_or(0);
        let status = button("show-list", list_label(show.status))
            .icon(if show.status.is_some() { "bookmark-fill" } else { "bookmark" })
            .after("chevron-down")
            .name(list_spoken(show.status, &page.title))
            .on_click(cx.listener(|top, _, window, cx| top.list(Focus::Status, window, cx)));
        let rate = button("score", score_button(score))
            .icon(if score > 0 { "star-fill" } else { "star" })
            .name(format!("Your score: {}", score_spoken(score)))
            .on_click(cx.listener(|top, _, window, cx| top.list(Focus::Score, window, cx)));
        let shape = if class >= Class::L && !tight { Shape::Words } else { Shape::Icon };
        self.download.update(cx, |download, cx| download.shape(shape, cx));
        let more = icon_button("show-more", "ellipsis", "More")
            .backed()
            .on_click(cx.listener(|top, _, window, cx| top.more(window, cx)));
        div()
            .flex()
            .items_center()
            .gap(u(8.))
            .when(under, |all| all.w_full())
            .child(if under {
                held(&self.list_at, status.wide()).flex_1()
            } else {
                held(&self.list_at, widens("list-wide", list_label(show.status), status))
            })
            .when(class > Class::S, |all| {
                let rate = widens("score-wide", &score.to_string(), rate);
                all.child(held(&self.score_at, rate)).when(gets, |all| all.child(self.download.clone()))
            })
            .children(trailer.map(|trailer| div().flex_none().child(trailer)))
            .child(held(&self.more_at, more))
    }

    fn trailer(&self, cx: &App) -> Option<Button> {
        let whole = self.whole.clone();
        let trailer = button("trailer", "Trailer").icon("play");
        let trailer = trailer.on_click(move |_, window, cx| acts::trailer(&whole, window, cx));
        (!acts::videos(&self.whole, cx).is_empty()).then_some(trailer)
    }
}

fn fact(kind: Fact, words: String, page: &Page, look: &Look, cx: &App) -> AnyElement {
    let place = links::season(&page.facts);
    match (kind, place) {
        (Fact::Score, _) => chip(words, look.wait, cx).into_any_element(),
        (Fact::Status, _) if matches!(page.facts.status.as_str(), "RELEASING" | "NOT_YET_RELEASED") => {
            chip(words, look.air, cx).into_any_element()
        }
        (Fact::Delay, _) => {
            let hint = page.delay.as_ref().map(|delay| delay_hint(delay, &clock())).unwrap_or_default();
            div()
                .id(SharedString::from(format!("delay {words}")))
                .tooltip(tip(hint))
                .child(chip(words, look.wait, cx))
                .into_any_element()
        }
        (Fact::Season, Some(place)) => link("season", words, place, cx).into_any_element(),
        _ => div().child(words).into_any_element(),
    }
}

fn plain(kind: Fact, page: &Page) -> bool {
    let airing = matches!(page.facts.status.as_str(), "RELEASING" | "NOT_YET_RELEASED");
    !matches!(kind, Fact::Score | Fact::Delay) && !(kind == Fact::Status && airing)
}

type Line = Vec<(Fact, String)>;

fn in_lines(all: Line, wide: impl Fn(&(Fact, String)) -> f32, free: f32) -> Vec<Line> {
    let (mut lines, mut filled) = (vec![Line::new()], 0.);
    for fact in all {
        let wide = wide(&fact);
        if filled > 0. && filled + wide > free {
            lines.push(Line::new());
            filled = 0.;
        }
        filled += wide;
        lines.last_mut().unwrap().push(fact);
    }
    lines
}

fn facts_that_fit(line: Line, bare: impl Fn(Fact) -> bool, free: f32, most: usize) -> Vec<Line> {
    let wide = |(kind, words): &(Fact, String)| {
        let beside = if bare(*kind) { DOT } else { CHIP };
        words.chars().count() as f32 * LETTER + BETWEEN + beside
    };
    let mut kept = line;
    if most > 1 {
        let parts =
            |(kind, words): (Fact, String)| words.split(" · ").map(|part| (kind, part.to_string())).collect::<Vec<_>>();
        kept = kept.into_iter().flat_map(parts).collect();
    }
    let without = |gone: &[Fact]| {
        let left = kept.iter().filter(|(kind, _)| !gone.contains(kind)).cloned().collect::<Line>();
        in_lines(left, wide, free)
    };
    let mut gone = Vec::new();
    for least in [Fact::Season, Fact::Rewatched, Fact::Format, Fact::Episodes, Fact::Score] {
        if without(&gone).len() > most {
            gone.push(least);
        }
    }
    for back in gone.clone().into_iter().rev() {
        let fewer: Vec<Fact> = gone.iter().copied().filter(|kind| *kind != back).collect();
        if without(&fewer).len() <= most {
            gone = fewer;
        }
    }
    let lines = without(&gone);
    if most > 1 { lines } else { vec![lines.into_iter().flatten().collect()] }
}

fn roomy(title: &str, plan: Plan, window: &Window) -> Plan {
    let lines = |plan: Plan| Letters::title(plan.title.0).lines(title, plan.title_width, window);
    let wider = plan.wider();
    if lines(plan) == 2 && lines(wider) == 1 { wider } else { plan }
}

fn laid(title: &str, others: bool, genres: bool, plan: Plan, window: &Window) -> (Plan, usize, Fits) {
    let plan = roomy(title, plan, window);
    let lines = |plan: Plan| Letters::title(plan.title.0).lines(title, plan.title_width, window);
    let plan = if lines(plan) > plan.lines { plan.long() } else { plan };
    let title_lines = lines(plan);
    (plan, title_lines, plan.fits(Told { title_lines, others, genres }))
}

fn told(page: &Page, plan: Plan, window: &Window) -> Fits {
    let others = !other_titles(&page.facts, &page.title).is_empty();
    laid(&page.title, others, !page.facts.genres.is_empty(), plan, window).2
}

pub fn shows_genres(page: &Page, window: &Window) -> bool {
    let space = Space::of(window);
    let plan = Plan::new(space, plan::room(space));
    let names = page.facts.genres.iter().map(|name| name.chars().count() as f32 * LETTER + 2. * BETWEEN + DOT);
    told(page, plan, window).genres && names.sum::<f32>() <= plan.title_width
}

fn story_of(page: &Page) -> String {
    let text = synopsis(&page.facts.description);
    if text.trim().is_empty() { "No description yet.".into() } else { text }
}

fn story_width(plan: Plan) -> f32 {
    plan.about_width - if plan.under { 0. } else { MORE }
}

fn in_a_row(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[derive(Clone, Copy, Debug, Default)]
struct Fold {
    lines: usize,
    short: f32,
    extra: f32,
    shown: f32,
}

fn facts(page: &Page, episodes: &[Episode], free: f32, most: usize, cx: &App) -> Div {
    let look = look::of(cx).clone();
    let all = facts_line(page, episodes, &clock());
    let lines = facts_that_fit(all, |kind| plain(kind, page), free, most).into_iter().map(|line| {
        let mut all: Vec<AnyElement> = Vec::new();
        let mut before = false;
        for (kind, words) in line {
            let bare = plain(kind, page);
            if before && bare {
                all.push(div().child("·").into_any_element());
            }
            before = bare;
            all.push(fact(kind, words, page, &look, cx));
        }
        div().h(u(plan::FACTS)).flex().items_center().gap(u(BETWEEN)).children(all)
    });
    div()
        .mt(u(8.))
        .flex()
        .flex_col()
        .gap(u(plan::FACTS_APART))
        .label_words()
        .whitespace_nowrap()
        .text_color(look.text)
        .children(lines)
}

fn genres_that_fit(names: &[String], room: f32) -> usize {
    let mut filled = 0.;
    let fits = names.iter().take_while(|name| {
        filled += name.chars().count() as f32 * LETTER;
        let on = filled <= room;
        filled += 2. * BETWEEN + DOT;
        on
    });
    fits.count().max(1)
}

fn genres(page: &Page, room: f32, cx: &App) -> Div {
    let look = look::of(cx);
    let mut all: Vec<AnyElement> = Vec::new();
    for (at, name) in page.facts.genres.iter().take(genres_that_fit(&page.facts.genres, room)).enumerate() {
        if at > 0 {
            all.push(div().child("·").into_any_element());
        }
        all.push(link(("top-genre", at), name.clone(), links::genre(name), cx).into_any_element());
    }
    div()
        .mt(u(8.))
        .h(u(20.))
        .flex()
        .items_center()
        .gap(u(8.))
        .body_words()
        .whitespace_nowrap()
        .overflow_x_hidden()
        .text_color(look.body)
        .children(all)
}

impl Top {
    fn story(&self, page: &Page, plan: Plan, fold: Fold, cx: &App) -> Option<Div> {
        let look = look::of(cx);
        let wide = story_width(plan);
        let text = if fold.shown > 0. {
            let all = div().w(u(wide)).flex().flex_col().gap(u(APART)).children(paragraphs(&story_of(page)));
            div().h(u(fold.short + fold.extra)).overflow_hidden().child(all)
        } else {
            div().line_clamp(fold.lines).text_ellipsis().child(in_a_row(&story_of(page)))
        };
        let text = text.w(u(wide)).flex_none();
        if fold.lines == 0 {
            let shown = div().mt(u(8.)).body_words().text_color(look.body).child(text);
            return (fold.shown > 0.).then_some(shown);
        }
        let open = self.about.read(cx).is_open();
        let more = button("read-more", if open { "Less" } else { "More" }).plain().after(if open {
            "chevron-up"
        } else {
            "chevron-down"
        });
        if plan.under {
            let more = div().mt(u(-8.)).ml(u(-16.)).flex().child(self.turns(more, open));
            let all = div().mt(u(8.)).w(u(wide)).flex().flex_col().body_words().text_color(look.body);
            return Some(all.child(text).child(more));
        }
        Some(
            div()
                .mt(u(8.))
                .w(u(plan.about_width))
                .flex()
                .items_end()
                .body_words()
                .text_color(look.body)
                .child(text)
                .child(div().flex_none().my(u(-12.)).child(self.turns(more, open))),
        )
    }

    fn turns(&self, more: Button, open: bool) -> Button {
        let about = self.about.clone();
        more.name(if open { "Hide the description and facts" } else { "Show the whole description and facts" })
            .opens(open)
            .on_click(move |_, window, cx| about.update(cx, |about, cx| about.turn(window, cx)))
    }

    fn fold(&self, page: &Page, plan: Plan, window: &mut Window, cx: &mut Context<Self>) -> Fold {
        let shown = self.about.clone().update(cx, |about, cx| about.shown("story", window, cx));
        let lines = told(page, plan, window).synopsis;
        if shown <= 0. && !plan.under {
            return Fold { lines, ..Fold::default() };
        }
        let text = story_of(page);
        let tall = |text: &str| Letters::BODY.lines(text, story_width(plan), window) as f32 * LINE;
        let short = tall(&in_a_row(&text)).min(lines as f32 * LINE);
        let all = paragraphs(&text);
        let whole = all.iter().map(|text| tall(text)).sum::<f32>() + APART * (all.len().max(1) - 1) as f32;
        Fold { lines, short, extra: (whole - short).max(0.) * shown, shown }
    }

    fn words(&self, plan: Plan, fold: Fold, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let look = look::of(cx).clone();
        let own = self.whole.read(cx);
        let (page, title) = (own.page(cx), own.known(cx).title);
        let others = page.as_ref().map(|page| other_titles(&page.facts, &page.title)).unwrap_or_default();
        let genred = page.as_ref().is_some_and(|page| !page.facts.genres.is_empty());
        let (plan, title_lines, fits) = laid(&title, !others.is_empty(), genred, plan, window);
        let with_genres = fits.genres;
        let (size, line) = plan.title;
        let cut = title_lines > plan.lines;
        let title_width = match cut {
            true => plan.title_width,
            false => Letters::title(size).balanced(&title, plan.title_width, window),
        };
        let column =
            div().absolute().left(u(plan.left)).top(u(plan.top)).w(u(plan.title_width)).text_color(look.text).child(
                if title.is_empty() {
                    skeleton("title-grey").block(280., line).into_any_element()
                } else {
                    div()
                        .id("title")
                        .role(gpui::Role::Heading)
                        .aria_label(SharedString::from(title.clone()))
                        .w(u(title_width))
                        .title_words()
                        .text_size(u(size))
                        .line_height(u(line))
                        .when(cut, |it| it.line_clamp(plan.lines).text_ellipsis().tooltip(tip(title.clone())))
                        .child(title)
                        .into_any_element()
                },
            );
        let Some(page) = page else {
            return column.child(div().pt(u(12.)).child(skeleton("facts-grey").block(320., 20.)));
        };
        let episodes = self.whole.read(cx).episodes(cx);
        let episodes: &[Episode] = episodes.as_ref().map_or(&[], |list| &list.items);
        column
            .when(!others.is_empty(), |it| {
                let others = others.join(" · ");
                it.child(
                    div()
                        .id("other-titles")
                        .h(u(20.))
                        .small_words()
                        .text_color(look.body)
                        .truncate()
                        .tooltip(tip(others.clone()))
                        .child(others),
                )
            })
            .child(facts(&page, episodes, plan.free, fits.facts, cx))
            .when(with_genres, |it| it.child(genres(&page, plan.title_width, cx)))
            .children((!plan.under).then(|| self.story(&page, plan, fold, cx)).flatten())
    }
}

impl Render for Top {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let space = Space::of(window);
        let room = plan::room(space);
        let (page, card) = (self.whole.read(cx).page(cx), self.whole.read(cx).card(cx));
        let known = self.whole.read(cx).known(cx);
        let plan = roomy(&known.title, Plan::new(space, room), window);
        let art = match (&page, &card) {
            (Some(page), _) => Art::of_page(page),
            (None, Some(card)) => Art::of_card(card),
            _ => None,
        };
        let only_cover = art.as_ref().is_some_and(|art| art.kind == Kind::Cover);
        let art = art.filter(|_| !only_cover);
        let has_art = art.is_some();
        let narrow = plan.title_width.min(plan.about_width.max(plan.title_width * 0.8));
        let wide = Letters::title(plan.title.0).lines(&known.title, narrow, window) > 1;
        let text_right = plan.left + if wide { plan.title_width } else { narrow };
        let behind = faded(room.text_to(text_right), art.as_ref().map(|art| art.kind));
        self.scene.update(cx, |scene, cx| scene.show(art, behind, cx));
        let part = text_right / room.width;
        let light = only_cover.then(|| glow(known.colour.as_deref(), room.height, part, cx)).flatten();
        let cover = picture(known.cover.map(SharedString::from))
            .colour(known.colour.map(SharedString::from))
            .bg(look::of(cx).card)
            .absolute()
            .left(u(space.left()))
            .top(u(plan.top))
            .w(u(plan.cover.0))
            .h(u(plan.cover.1))
            .rounded(u(CORNER))
            .shadow(look::of(cx).lifted());
        let fold = page.as_ref().map(|page| self.fold(page, plan, window, cx)).unwrap_or_default();
        let words = self.words(plan, fold, window, cx);
        let trailer = self.trailer(cx).filter(|_| space.class > Class::S);
        let (on_art, beside) = if has_art { (trailer, None) } else { (None, trailer) };
        let lit = arrives("trailer-here", on_art.is_some(), window, cx);
        let on_art = on_art.map(|trailer| {
            let place = div().absolute().top(u(BAR + 12.)).right(u(space.class.side()));
            place.opacity(lit).child(trailer.on_picture().pill())
        });
        let come = arrives("buttons-here", page.is_some(), window, cx);
        let rest = page.as_ref().map(|page| self.buttons(page, beside, space, cx).opacity(come));
        let buttons = div()
            .absolute()
            .left(u(plan.buttons_left))
            .top(u(room.buttons + if plan.under { 0. } else { fold.extra }))
            .flex()
            .map(|all| match plan.under {
                true => all.w(u(space.content)).flex_col().gap(u(12.)),
                false => all.h(u(48.)).items_center().gap(u(8.)),
            })
            .child(self.play.clone())
            .children(rest)
            .children((page.is_some() && fold.lines == 0).then(|| {
                let open = self.about.read(cx).is_open();
                self.turns(icon_button("read-more", "info", "About").backed(), open)
            }));
        let under = page.as_ref().filter(|_| plan.under).and_then(|page| self.story(page, plan, fold, cx));
        let below = match (plan.under, page.is_some()) {
            (true, true) => fold.short.max(LINE) + 40. + ROW,
            (true, false) => 3. * LINE + 40. + ROW,
            _ => 0.,
        };
        div()
            .relative()
            .w_full()
            .h(u(room.after + below + fold.extra))
            .child(self.scene.clone())
            .children(light)
            .child(landing(self.whole.read(cx).id, cover))
            .child(words)
            .children(on_art)
            .child(buttons)
            .children(
                under.map(|story| div().absolute().left(u(space.left())).top(u(room.buttons + 56. + ROW)).child(story)),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_whole_genres_are_shown() {
        let names = ["Action", "Drama", "Fantasy", "Mystery"].map(String::from);
        assert_eq!(genres_that_fit(&names, 600.), 4);
        assert_eq!(genres_that_fit(&names, 209.), 3);
        assert_eq!(genres_that_fit(&names, 10.), 1);
    }

    #[test]
    fn a_narrow_window_keeps_the_facts_that_matter_most() {
        let line = |delayed: bool| {
            let mut line = vec![
                (Fact::Score, "★ 8.5"),
                (Fact::Format, "TV"),
                (Fact::Season, "Spring 2026"),
                (Fact::Episodes, "12 of 24 out"),
                (Fact::Rewatched, "Rewatched ×1"),
                (Fact::Status, "Airing · Ep 13 Wed, Dec 31"),
            ];
            if delayed {
                line.push((Fact::Delay, "Ep 13 delayed"));
            }
            line.into_iter().map(|(kind, words)| (kind, words.to_string())).collect::<Vec<_>>()
        };
        let bare = |kind: Fact| !matches!(kind, Fact::Score | Fact::Status | Fact::Delay);
        let kept = |delayed: bool, free: f32| {
            let lines = facts_that_fit(line(delayed), bare, free, 1);
            lines.into_iter().flatten().map(|(kind, _)| kind).collect::<Vec<_>>()
        };
        let phone = facts_that_fit(line(true), bare, 209., 3);
        let words = |line: &Line| line.iter().map(|(_, words)| words.as_str()).collect::<Vec<_>>().join(", ");
        assert_eq!(
            phone.iter().map(words).collect::<Vec<_>>(),
            ["★ 8.5, TV, Airing", "Ep 13 Wed, Dec 31", "Ep 13 delayed"]
        );
        assert_eq!(kept(false, 1355.).len(), 6);
        assert_eq!(kept(false, 628.), [Fact::Score, Fact::Format, Fact::Episodes, Fact::Rewatched, Fact::Status]);
        assert_eq!(kept(false, 436.), [Fact::Score, Fact::Format, Fact::Episodes, Fact::Status]);
        assert_eq!(kept(true, 436.), [Fact::Score, Fact::Status, Fact::Delay]);
    }
}
