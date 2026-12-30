use std::sync::LazyLock;

use x11rb::connection::Connection as _;
use x11rb::protocol::randr::ConnectionExt as _;
use x11rb::protocol::xproto::{AtomEnum, ConfigureWindowAux, ConnectionExt as _, InputFocus};
use x11rb::rust_connection::RustConnection;

use super::{Spot, nearest};

struct Xorg {
    line: RustConnection,
    root: u32,
    area: u32,
    desktop: u32,
    blender: u32,
}

static XORG: LazyLock<Option<Xorg>> = LazyLock::new(|| {
    let wayland = std::env::var_os("WAYLAND_DISPLAY").is_some_and(|name| !name.is_empty());
    if wayland { None } else { Xorg::open() }
});

fn cut(room: Spot, by: Spot) -> Option<Spot> {
    let (left, top) = (room.left.max(by.left), room.top.max(by.top));
    let (wide, tall) = (room.right().min(by.right()) - left, room.bottom().min(by.bottom()) - top);
    (wide > 0. && tall > 0.).then_some(Spot { left, top, wide, tall })
}

impl Xorg {
    fn open() -> Option<Self> {
        let (line, screen) = x11rb::connect(None).ok()?;
        let root = line.setup().roots.get(screen)?.root;
        let atom = |name: &str| Some(line.intern_atom(false, name.as_bytes()).ok()?.reply().ok()?.atom);
        let (area, desktop) = (atom("_NET_WORKAREA")?, atom("_NET_CURRENT_DESKTOP")?);
        let blender = atom(&format!("_NET_WM_CM_S{screen}"))?;
        Some(Self { line, root, area, desktop, blender })
    }

    fn spot(&self, window: u32) -> Option<Spot> {
        let size = self.line.get_geometry(window).ok()?;
        let place = self.line.translate_coordinates(window, self.root, 0, 0).ok()?;
        let (size, place) = (size.reply(), place.reply());
        let (size, place) = (size.ok()?, place.ok()?);
        Some(Spot {
            left: place.dst_x as f32,
            top: place.dst_y as f32,
            wide: size.width as f32,
            tall: size.height as f32,
        })
    }

    fn put(&self, window: u32, spot: Spot) -> Option<()> {
        let whole = |side: f32| side.round() as i32;
        let long = |side: f32| side.round().max(1.) as u32;
        let to = ConfigureWindowAux::new()
            .x(whole(spot.left))
            .y(whole(spot.top))
            .width(long(spot.wide))
            .height(long(spot.tall));
        self.line.configure_window(window, &to).ok()?.ignore_error();
        self.line.flush().ok()
    }

    fn take_keys(&self, window: u32) -> Option<()> {
        let asked = self.line.set_input_focus(InputFocus::POINTER_ROOT, window, x11rb::CURRENT_TIME);
        asked.ok()?.ignore_error();
        self.line.flush().ok()
    }

    fn pointer(&self) -> Option<(f32, f32)> {
        let at = self.line.query_pointer(self.root).ok()?.reply().ok()?;
        at.same_screen.then_some((at.root_x as f32, at.root_y as f32))
    }

    fn blends(&self) -> Option<bool> {
        let inside_wayland = self.line.query_extension(b"XWAYLAND").ok()?.reply().ok()?.present;
        let owner = self.line.get_selection_owner(self.blender).ok()?.reply().ok()?.owner;
        Some(inside_wayland || owner != x11rb::NONE)
    }

    fn screens(&self) -> Option<Vec<Spot>> {
        let all = self.line.randr_get_monitors(self.root, true).ok()?.reply().ok()?;
        let lit = all.monitors.iter().filter(|screen| screen.width > 0 && screen.height > 0);
        Some(
            lit.map(|screen| Spot {
                left: screen.x as f32,
                top: screen.y as f32,
                wide: screen.width as f32,
                tall: screen.height as f32,
            })
            .collect(),
        )
    }

    fn numbers(&self, name: u32, from: u32, many: u32) -> Option<Vec<u32>> {
        let told = self.line.get_property(false, self.root, name, AtomEnum::CARDINAL, from, many).ok()?;
        Some(told.reply().ok()?.value32()?.collect())
    }

    fn free(&self) -> Option<Spot> {
        let desktop = self.numbers(self.desktop, 0, 1).and_then(|told| told.first().copied()).unwrap_or(0);
        let of = |desktop: u32| {
            let told = self.numbers(self.area, desktop.checked_mul(4)?, 4)?;
            let &[left, top, wide, tall] = told.as_slice() else { return None };
            Some(Spot { left: left as i32 as f32, top: top as i32 as f32, wide: wide as f32, tall: tall as f32 })
        };
        of(desktop).or_else(|| of(0))
    }

    fn room(&self, at: (f32, f32)) -> Option<Spot> {
        let screens = self.screens().filter(|screens| !screens.is_empty());
        let screens = screens.or_else(|| Some(vec![self.spot(self.root)?]))?;
        let screen = *screens.get(nearest(&screens, at)?)?;
        Some(self.free().and_then(|free| cut(screen, free)).unwrap_or(screen))
    }
}

fn number(window: isize) -> Option<u32> {
    u32::try_from(window).ok().filter(|window| *window != 0)
}

pub fn spot(window: isize) -> Option<Spot> {
    XORG.as_ref()?.spot(number(window)?)
}

pub fn put(window: isize, spot: Spot) {
    if let (Some(xorg), Some(window)) = (XORG.as_ref(), number(window)) {
        xorg.put(window, spot);
    }
}

pub fn take_keys(window: isize) {
    if let (Some(xorg), Some(window)) = (XORG.as_ref(), number(window)) {
        xorg.take_keys(window);
    }
}

pub fn pointer() -> Option<(f32, f32)> {
    XORG.as_ref()?.pointer()
}

pub fn room(at: (f32, f32)) -> Option<Spot> {
    XORG.as_ref()?.room(at)
}

pub fn blends() -> bool {
    static BLENDS: LazyLock<bool> = LazyLock::new(|| XORG.as_ref().and_then(Xorg::blends).unwrap_or(true));
    *BLENDS
}

#[cfg(test)]
mod tests {
    use x11rb::COPY_DEPTH_FROM_PARENT;
    use x11rb::protocol::Event;
    use x11rb::protocol::xproto::{CreateWindowAux, PropMode, WindowClass};
    use x11rb::wrapper::ConnectionExt as _;

    use super::*;

    const SCREEN: Spot = Spot { left: 0., top: 0., wide: 1920., tall: 1080. };

    fn at(left: f32, top: f32, wide: f32, tall: f32) -> Spot {
        Spot { left, top, wide, tall }
    }

    #[test]
    fn panels_are_cut_off_a_screen() {
        assert_eq!(cut(SCREEN, at(0., 30., 3840., 1050.)), Some(at(0., 30., 1920., 1050.)));
        assert_eq!(cut(SCREEN, at(1920., 0., 1920., 1080.)), None);
    }

    fn made(xorg: &Xorg, spot: Spot) -> u32 {
        let window = xorg.line.generate_id().unwrap();
        let plain = CreateWindowAux::new().override_redirect(1);
        let (left, top, wide, tall) = (spot.left as i16, spot.top as i16, spot.wide as u16, spot.tall as u16);
        let (depth, kind) = (COPY_DEPTH_FROM_PARENT, WindowClass::INPUT_OUTPUT);
        xorg.line.create_window(depth, window, xorg.root, left, top, wide, tall, 0, kind, 0, &plain).unwrap();
        xorg.line.map_window(window).unwrap().check().unwrap();
        window
    }

    #[test]
    fn the_window_goes_where_it_is_put_and_nowhere_else() {
        if std::env::var_os("YORU_TEST_SCREEN").is_none() {
            return;
        }
        let xorg = XORG.as_ref().unwrap();
        let low = made(xorg, at(100., 100., 480., 270.));
        let high = made(xorg, at(120., 120., 480., 270.));
        xorg.line.set_input_focus(InputFocus::PARENT, high, x11rb::CURRENT_TIME).unwrap().check().unwrap();
        let order = || xorg.line.query_tree(xorg.root).unwrap().reply().unwrap().children;
        let before = order();
        assert_eq!(spot(low as isize), Some(at(100., 100., 480., 270.)));
        put(low as isize, at(-20.4, 60.6, 640., 360.));
        assert_eq!(spot(low as isize), Some(at(-20., 61., 640., 360.)));
        assert_eq!(order(), before);
        let keys = || xorg.line.get_input_focus().unwrap().reply().unwrap().focus;
        assert_eq!(keys(), high);
        take_keys(low as isize);
        assert_eq!((keys(), order()), (low, before));

        xorg.line.warp_pointer(x11rb::NONE, xorg.root, 0, 0, 0, 0, 700, 500).unwrap().check().unwrap();
        assert_eq!(pointer(), Some((700., 500.)));

        assert_eq!(room((700., 500.)), Some(SCREEN));
        assert_eq!(room((-900., 5000.)), Some(SCREEN));
        let areas = [0, 0, 1920, 1080, 60, 30, 1860, 1010];
        let told = |name: u32, words: &[u32]| {
            xorg.line.change_property32(PropMode::REPLACE, xorg.root, name, AtomEnum::CARDINAL, words).unwrap();
        };
        told(xorg.area, &areas);
        told(xorg.desktop, &[1]);
        assert_eq!(room((700., 500.)), Some(at(60., 30., 1860., 1010.)));
        told(xorg.desktop, &[7]);
        assert_eq!(room((700., 500.)), Some(SCREEN));

        xorg.line.destroy_window(low).unwrap().check().unwrap();
        put(low as isize, SCREEN);
        take_keys(low as isize);
        assert_eq!(spot(low as isize), None);
        while let Some(event) = xorg.line.poll_for_event().unwrap() {
            println!("heard {event:?}");
            assert!(!matches!(event, Event::Error(_)));
        }
        assert_eq!(spot(high as isize), Some(at(120., 120., 480., 270.)));
        assert_eq!((spot(0), spot(-1), spot(isize::MAX)), (None, None, None));

        assert_eq!(xorg.blends(), Some(false));
        xorg.line.set_selection_owner(high, xorg.blender, x11rb::CURRENT_TIME).unwrap().check().unwrap();
        assert_eq!(xorg.blends(), Some(true));
    }
}
