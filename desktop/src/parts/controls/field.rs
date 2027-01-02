use std::rc::Rc;

use gpui::prelude::*;
use gpui::{AnyElement, App, ElementId, Entity, MouseButton, Role, SharedString, Window, div, px, transparent_black};
use gpui_kit::TestSupportExt as _;
use gpui_kit::component::input::{Input, InputState};

use super::super::button::icon_button;
use super::super::settle::under;
use super::super::sight::in_sight;
use super::super::{TARGET, icon, on_phone};
use crate::look::{self, Words, u};

type Cleared = Rc<dyn Fn(&mut Window, &mut App)>;

#[derive(IntoElement)]
pub struct Field {
    id: ElementId,
    state: Entity<InputState>,
    name: SharedString,
    label: bool,
    icon: Option<&'static str>,
    clears: bool,
    cleared: Option<Cleared>,
    help: SharedString,
    error: Option<SharedString>,
    width: Option<f32>,
    height: f32,
    centred: bool,
    off: Option<SharedString>,
    after: Option<AnyElement>,
}

pub fn field(id: impl Into<ElementId>, state: &Entity<InputState>, name: impl Into<SharedString>) -> Field {
    Field {
        id: id.into(),
        state: state.clone(),
        name: name.into(),
        label: false,
        icon: None,
        clears: false,
        cleared: None,
        help: SharedString::default(),
        error: None,
        width: None,
        height: 40.,
        centred: false,
        off: None,
        after: None,
    }
}

impl Field {
    pub fn labelled(self) -> Self {
        Self { label: true, ..self }
    }

    pub fn icon(self, icon: &'static str) -> Self {
        Self { icon: Some(icon), ..self }
    }

    pub fn search(self) -> Self {
        self.icon("search").clears()
    }

    pub fn clears(self) -> Self {
        Self { clears: true, ..self }
    }

    pub fn on_clear(self, cleared: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        Self { clears: true, cleared: Some(Rc::new(cleared)), ..self }
    }

    pub fn help(self, help: impl Into<SharedString>) -> Self {
        Self { help: help.into(), ..self }
    }

    pub fn error(self, error: impl Into<Option<SharedString>>) -> Self {
        Self { error: error.into().filter(|words| !words.is_empty()), ..self }
    }

    pub fn width(self, width: f32) -> Self {
        Self { width: Some(width), ..self }
    }

    pub fn tall(self) -> Self {
        Self { height: 48., ..self }
    }

    pub fn centred(self) -> Self {
        Self { centred: true, ..self }
    }

    pub fn off(self, why: impl Into<Option<SharedString>>) -> Self {
        Self { off: why.into(), ..self }
    }

    pub fn after(self, after: impl IntoElement) -> Self {
        Self { after: Some(after.into_any_element()), ..self }
    }
}

impl RenderOnce for Field {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let look = look::of(cx).clone();
        let off = self.off.is_some();
        self.state.update(cx, |state, _| {
            state.set_clean_on_escape(self.clears && !off);
            state.set_context_menu_enabled(!on_phone());
        });
        let state = self.state.read(cx);
        let letters = state.value().len();
        let filled = letters > 0;
        let focused = !off && state.presentation().focus_handle().is_focused(window);
        let edge = match (&self.error, focused) {
            (Some(_), _) => look.bad,
            (None, true) => look.accent_text,
            (None, false) => look.edge,
        };
        let ring = if focused { look.ring } else { 1. };
        let clear = (self.clears && filled && !off).then(|| {
            let (state, cleared) = (self.state.clone(), self.cleared.clone());
            icon_button("clear", "x", "Clear").on_click(move |_, window, cx| {
                state.update(cx, |state, cx| {
                    state.clean(window, cx);
                    state.focus(window, cx);
                });
                if let Some(cleared) = &cleared {
                    cleared(window, cx);
                }
            })
        });
        let tail = clear.is_some() || self.after.is_some();
        let typed = self.state.clone();
        let input = Input::new(&self.state)
            .appearance(false)
            .aria_label(self.name.clone())
            .disabled(off)
            .h(u(self.height - 4.))
            .px(px(0.))
            .text_size(u(14.))
            .text_color(look.text)
            .when(self.centred, |input| input.text_center());
        let words = self.off.filter(|why| !why.is_empty()).unwrap_or(self.help);
        let error = self.error.map(|error| {
            div()
                .id("error")
                .role(Role::Alert)
                .aria_label(error.clone())
                .flex()
                .items_start()
                .gap(u(6.))
                .small_words()
                .text_color(look.bad)
                .child(icon("circle-alert").size(u(16.)).mt(u(1.)).text_color(look.bad))
                .child(div().flex_1().min_w_0().child(error))
                .test_support()
        });
        let body = div()
            .w_full()
            .flex()
            .flex_col()
            .gap(u(4.))
            .when(self.label, |all| all.child(div().label_words().text_color(look.text).child(self.name.clone())))
            .child(
                div().min_h(u(TARGET)).w_full().flex().items_center().child(
                    div()
                        .id("box")
                        .relative()
                        .w_full()
                        .h(u(self.height))
                        .pl(u(if self.icon.is_some() { 12. } else { 14. }))
                        .pr(u(if tail { 0. } else { 14. }))
                        .flex()
                        .items_center()
                        .gap(u(8.))
                        .rounded(u(10.))
                        .bg(look.card)
                        .when(off, |all| all.opacity(0.4))
                        .when(!off, |all| {
                            all.cursor_text().on_mouse_down(MouseButton::Left, move |_, window, cx| {
                                if !typed.read(cx).presentation().focus_handle().is_focused(window) {
                                    typed.update(cx, |state, cx| state.focus(window, cx));
                                    window.prevent_default();
                                }
                            })
                        })
                        .child(
                            div()
                                .absolute()
                                .inset_0()
                                .rounded(u(10.))
                                .border(px(ring))
                                .border_color(edge)
                                .bg(transparent_black()),
                        )
                        .when(focused && on_phone(), |all| all.child(in_sight(self.state.entity_id(), letters)))
                        .children(self.icon.map(|name| icon(name).size(u(18.)).text_color(look.quiet)))
                        .child(div().flex_1().min_w_0().child(input))
                        .children(tail.then(|| {
                            div()
                                .flex()
                                .flex_none()
                                .items_center()
                                .cursor_default()
                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                .children(clear)
                                .children(self.after)
                        }))
                        .test_support(),
                ),
            )
            .when(!words.is_empty(), |all| all.child(div().small_words().text_color(look.muted).child(words)));
        div()
            .id(self.id)
            .map(|all| match self.width {
                Some(width) => all.w(u(width)).max_w_full().flex_none(),
                None => all.w_full(),
            })
            .child(body)
            .child(under("error-slot", 4., error))
    }
}

#[cfg(test)]
mod tests {
    use gpui::{Context, TestAppContext, point, size};
    use gpui_kit::component::Root;
    use gpui_kit::test::TestWindowExt as _;

    use super::*;

    struct One(Entity<InputState>);

    impl Render for One {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().p(px(40.)).child(field("words", &self.0, "Words").icon("search").width(300.))
        }
    }

    #[gpui_kit::test]
    fn a_click_at_the_edge_of_a_field_is_enough_to_type(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        cx.update(|cx| look::apply(look::Taste::default(), cx));
        for at in [point(px(3.), px(3.)), point(px(150.), px(38.)), point(px(150.), px(20.))] {
            let kept: Rc<std::cell::RefCell<Option<Entity<InputState>>>> = Rc::default();
            let made = kept.clone();
            let window = cx.open_window(size(px(600.), px(400.)), move |window, cx| {
                let state = cx.new(|cx| InputState::new(window, cx));
                *made.borrow_mut() = Some(state.clone());
                let one = cx.new(|_| One(state));
                Root::new(one, window, cx)
            });
            let state = kept.borrow().clone().unwrap();
            cx.update_window(window.into(), |_, window, cx| {
                window.render_frame(cx);
                assert!(!state.read(cx).presentation().focus_handle().is_focused(window));
                window.click_at("box", at, cx);
                assert!(state.read(cx).presentation().focus_handle().is_focused(window), "{at:?}");
            })
            .unwrap();
        }
    }
}
