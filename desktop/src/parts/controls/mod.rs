#![allow(dead_code)]

mod chip;
mod choices;
mod field;
mod filters;
mod notice;
mod pill;
mod pull;
mod row;
mod segments;
mod select;
mod skeleton;
mod slider;
mod stars;
mod stepper;
mod switch;
mod tabs;

use std::rc::Rc;

use gpui::prelude::*;
use gpui::{App, Context, ElementId, Entity, Window};

#[allow(unused_imports)]
pub use self::{
    chip::chip,
    choices::Choice,
    field::{Field, field},
    filters::{Filters, filters},
    notice::{Notice, notice},
    pill::{Pill, TogglePill, pill, toggle_pill},
    row::{SettingGroup, SettingRow, setting_group, setting_row},
    segments::{FLOATS, Segments, segments},
    select::{Select, select},
    skeleton::{Skeleton, skeleton},
    slider::{Slider, slider},
    stars::{Stars, stars},
    stepper::{Stepper, stepper},
    switch::{Switch, switch, track},
    tabs::{PageTabs, faded_ends, page_tabs},
};

type Did<T> = Rc<dyn Fn(T, &mut Window, &mut App)>;

fn kept<T: 'static>(
    id: impl Into<ElementId>,
    window: &mut Window,
    cx: &mut App,
    make: impl FnOnce(&mut Window, &mut Context<T>) -> T,
) -> Entity<T> {
    window.with_global_id(id.into(), |id, window| {
        window.with_element_state(id, |held: Option<Entity<T>>, window| {
            let held = held.unwrap_or_else(|| cx.new(|cx| make(window, cx)));
            (held.clone(), held)
        })
    })
}

fn along(key: &str, at: Option<usize>, count: usize) -> Option<usize> {
    let last = count.checked_sub(1)?;
    match key {
        "right" | "down" => Some(at.map_or(0, |at| if at >= last { 0 } else { at + 1 })),
        "left" | "up" => Some(at.map_or(last, |at| if at == 0 { last } else { at - 1 })),
        "home" => Some(0),
        "end" => Some(last),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arrows_go_round_and_home_and_end_reach_the_ends() {
        assert_eq!(along("right", Some(2), 3), Some(0));
        assert_eq!(along("left", Some(0), 3), Some(2));
        assert_eq!(along("down", None, 3), Some(0));
        assert_eq!(along("end", Some(0), 3), Some(2));
        assert_eq!(along("home", Some(2), 3), Some(0));
        assert_eq!(along("a", Some(2), 3), None);
        assert_eq!(along("right", None, 0), None);
    }
}
