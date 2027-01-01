use gpui::prelude::*;
use gpui::{App, Context, Div, Entity, SharedString, StyledText, TextRun, Window, div, font};

use super::bits::{BETWEEN, failed, head, padded, third};
use super::cast::face;
use super::follow::Follow;
use super::jump::There;
use super::whole::Whole;
use crate::look::{self, Class, Words, u};
use crate::parts::Space;
use crate::parts::button::button;
use crate::parts::controls::skeleton;
use crate::parts::settle::settle;
use crate::rules::library::person_name;
use crate::rules::show::{ROLES_SHOWN, THEMES_SHOWN, credits_title, staff, theme_episodes, themes};
use crate::server::shows::{Extra, Theme};
use crate::state::store::Look;

const FAILED: &str = "Couldn't load the music and staff.";
const LABEL: f32 = 128.;
const STAFF_BESIDE: f32 = 680.;

#[derive(Default)]
struct Open {
    openings: bool,
    endings: bool,
    staff: bool,
}

pub struct Credits {
    whole: Entity<Whole>,
    open: Open,
    follow: Follow,
}

pub fn there(look: &Look<Extra>) -> There {
    match look {
        Look::Loading => There::Coming,
        Look::Shown(extra) | Look::Old(extra, _) if credits_title(extra).is_none() => There::No,
        Look::Shown(_) | Look::Old(..) => There::Yes,
        Look::Failed(_) | Look::Away => There::Failed,
    }
}

fn told(theme: &Theme) -> [String; 3] {
    let by = if theme.artist.is_empty() { String::new() } else { format!(" by {}", theme.artist) };
    let episodes = match theme.episodes.is_empty() {
        true => String::new(),
        false => format!(" · {}", theme_episodes(&theme.episodes)),
    };
    [theme.title.clone(), by, episodes]
}

fn words(theme: &Theme, cx: &App) -> StyledText {
    let look = look::of(cx);
    let parts = told(theme);
    let run = |text: &String, color| TextRun {
        len: text.len(),
        font: font(look::TEXT),
        color,
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let runs = [run(&parts[0], look.text), run(&parts[1], look.body), run(&parts[2], look.muted)];
    let runs: Vec<_> = runs.into_iter().filter(|run| run.len > 0).collect();
    StyledText::new(parts.concat()).with_runs(runs)
}

fn roles_shown(wide: bool) -> usize {
    if wide { ROLES_SHOWN.next_multiple_of(2) } else { ROLES_SHOWN }
}

fn staff_room(content: f32, halved: bool) -> f32 {
    if halved { (content - BETWEEN) / 2. } else { content }
}

fn label(text: impl Into<SharedString>, cx: &App) -> Div {
    div().w(u(LABEL)).flex_none().body_words().text_color(look::of(cx).muted).child(text.into())
}

impl Credits {
    pub fn new(whole: Entity<Whole>, follow: Follow, cx: &mut Context<Self>) -> Self {
        cx.observe(&whole, |_, _, cx| cx.notify()).detach();
        Self { whole, open: Open::default(), follow }
    }

    pub fn there(&self, cx: &App) -> There {
        there(&self.whole.read(cx).extra(cx))
    }

    pub fn title(&self, cx: &App) -> &'static str {
        self.whole.read(cx).extra(cx).data().and_then(|extra| credits_title(extra)).unwrap_or("Music & staff")
    }

    fn more(
        &self,
        id: &'static str,
        words: String,
        open: bool,
        pick: fn(&mut Open) -> &mut bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let turn = cx.listener(move |credits, _, _, cx| {
            let own = pick(&mut credits.open);
            *own = !*own;
            cx.notify();
        });
        div().flex().ml(u(-16.)).child(button(id, words).plain().opens(open).on_click(turn))
    }

    fn list(
        &self,
        name: &'static str,
        all: &[Theme],
        open: bool,
        pick: fn(&mut Open) -> &mut bool,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let rows: Vec<_> = themes(name, all, open)
            .into_iter()
            .map(|(name, theme)| {
                div()
                    .flex()
                    .items_start()
                    .gap(u(16.))
                    .child(label(name, cx))
                    .child(div().flex_1().min_w_0().body_words().child(words(theme, cx)))
            })
            .collect();
        let id = if name == "Opening" { "all-openings" } else { "all-endings" };
        let more = (all.len() > THEMES_SHOWN).then(|| {
            let words = if open { "Show fewer".into() } else { format!("Show all {}", all.len()) };
            self.more(id, words, open, pick, cx)
        });
        (!all.is_empty()).then(|| {
            let rows = div().flex().flex_col().gap(u(12.)).children(rows);
            div().flex().flex_col().gap(u(12.)).child(settle((id, 0_usize), open, rows)).children(more)
        })
    }

    fn people(&self, extra: &Extra, wide: bool, window: &mut Window, cx: &mut Context<Self>) -> Option<Div> {
        let roles = staff(&extra.staff);
        let open = self.open.staff;
        let most = roles_shown(wide);
        let shown = if open { roles.len() } else { roles.len().min(most) };
        let mut rows = Vec::new();
        for (at, (role, people)) in roles.iter().take(shown).enumerate() {
            let faces = people.iter().map(|one| face(one.id, &person_name(&one.name), &one.image, role, None, cx));
            let row = div()
                .flex()
                .items_start()
                .gap(u(16.))
                .child(label(role.clone(), cx).pt(u(12.)))
                .child(div().id(("role", at)).flex_1().min_w_0().flex().flex_col().children(faces));
            rows.push(self.follow.hold(("staff", at), row, window, cx));
        }
        let more = (roles.len() > most).then(|| {
            let words = if open { "Show fewer" } else { "Show more staff" };
            self.more("all-staff", words.into(), open, |open| &mut open.staff, cx)
        });
        let rows = div().gap_y(u(4.)).children(rows).map(|all| match wide {
            true => all.grid().grid_cols(2).gap_x(u(BETWEEN)),
            false => all.flex().flex_col(),
        });
        (!roles.is_empty())
            .then(|| div().flex().flex_col().gap(u(4.)).child(settle("staff-fold", open, rows)).children(more))
    }
}

impl Render for Credits {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let space = Space::of(window);
        let whole = div();
        let title = self.title(cx);
        let look = self.whole.read(cx).extra(cx);
        let extra = match (there(&look), look.data()) {
            (There::Coming, _) => {
                return whole
                    .child(head(title, "", div(), space, cx))
                    .child(padded(space).child(skeleton("credits-grey").block(None, 256.)));
            }
            (There::Failed, _) => {
                let own = self.whole.clone();
                let again = move |cx: &mut App| own.update(cx, |whole, cx| whole.extra_again(cx));
                return whole.child(head(title, "", div(), space, cx)).child(failed(
                    "credits-again",
                    FAILED,
                    again,
                    space,
                    cx,
                ));
            }
            (There::Yes, Some(extra)) => extra.clone(),
            _ => return whole,
        };
        let openings = self.list("Opening", &extra.openings, self.open.openings, |open| &mut open.openings, cx);
        let endings = self.list("Ending", &extra.endings, self.open.endings, |open| &mut open.endings, cx);
        let music = (openings.is_some() || endings.is_some())
            .then(|| div().flex().flex_col().gap(u(20.)).pt(u(12.)).children(openings).children(endings));
        let music = music.map(|music| self.follow.hold("music", music, window, cx));
        let third = third(space);
        let two = space.class >= Class::L;
        let wide = third.is_some() || staff_room(space.content, two && music.is_some()) >= STAFF_BESIDE;
        let people = self.people(&extra, wide, window, cx);
        let beside = third.filter(|_| people.is_some());
        let column = |it: Div| div().map(|side| if two { side.flex_1().min_w_0() } else { side.w_full() }).child(it);
        let first = |it: Div| match beside {
            Some(wide) => div().flex_none().w(u(wide)).child(it),
            None => column(it),
        };
        whole.child(head(title, "", div(), space, cx)).child(
            padded(space)
                .flex()
                .gap(u(if two { BETWEEN } else { 24. }))
                .when(!two, |both| both.flex_col())
                .children(music.map(first))
                .children(people.map(column)),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_theme_reads_as_one_line() {
        let theme = Theme { title: "Haru".into(), artist: "Yorushika".into(), episodes: "17-28".into() };
        assert_eq!(told(&theme).concat(), "Haru by Yorushika · Eps 17 to 28");
        assert_eq!(told(&Theme { title: "Haru".into(), ..Theme::default() }).concat(), "Haru");
    }

    #[test]
    fn two_columns_of_staff_end_level() {
        assert_eq!(roles_shown(false), ROLES_SHOWN);
        assert!(roles_shown(true).is_multiple_of(2) && roles_shown(true) >= ROLES_SHOWN);
    }

    #[test]
    fn staff_goes_into_two_columns_only_where_they_fit() {
        assert!(staff_room(1627., true) >= STAFF_BESIDE);
        assert!(staff_room(1280., true) < STAFF_BESIDE);
        assert!(staff_room(1280., false) >= STAFF_BESIDE);
        assert!(staff_room(360., false) < STAFF_BESIDE);
    }

    #[test]
    fn nothing_told_is_left_out() {
        assert_eq!(there(&Look::Shown(std::sync::Arc::new(Extra::default()))), There::No);
        assert_eq!(there(&Look::Away), There::Failed);
    }
}
