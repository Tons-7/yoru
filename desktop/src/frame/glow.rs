use gpui::prelude::*;
use gpui::{Bounds, BoxShadow, ContentMask, Corners, Hsla, Pixels, Size, canvas, point, px, size};

use crate::look::Look;

fn light(screen: Size<Pixels>, colour: Hsla, middle: f32, wide: f32, low: f32) -> (Bounds<Pixels>, BoxShadow) {
    let (across, down) = (screen.width, screen.height);
    let box_size = size(across * wide, down * 0.4);
    let origin = point(across * middle - box_size.width / 2., down * low - box_size.height);
    let blur = down * 0.2;
    let shadow = BoxShadow {
        color: colour,
        offset: point(px(0.), px(0.)),
        blur_radius: blur,
        spread_radius: px(0.),
        inset: false,
    };
    (Bounds::new(origin, box_size), shadow)
}

pub fn glow(look: &Look, shown: f32) -> impl IntoElement + use<> {
    let [wide, corner] = look.glow.map(|colour| colour.opacity(shown));
    canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            if wide.a <= 0. {
                return;
            }
            let screen = window.viewport_size();
            window.with_content_mask(Some(ContentMask { bounds }), |window| {
                for (bounds, shadow) in [light(screen, wide, 0.5, 0.6, 0.03), light(screen, corner, 1., 0.36, 0.06)] {
                    window.paint_drop_shadows(bounds, Corners::all(px(200.)), &[shadow]);
                }
            });
        },
    )
    .absolute()
    .inset_0()
}
