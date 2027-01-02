use std::cell::Cell;
use std::ffi::c_void;

use gpui::Window;
use raw_window_handle::{HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle};
use wayland_client::backend::{Backend, ObjectId};
use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::wl_registry::{self, WlRegistry};
use wayland_client::protocol::wl_surface::WlSurface;
use wayland_client::{Connection, Dispatch, EventQueue, Proxy, QueueHandle, delegate_noop};
use wayland_protocols::wp::idle_inhibit::zv1::client::zwp_idle_inhibit_manager_v1::ZwpIdleInhibitManagerV1;
use wayland_protocols::wp::idle_inhibit::zv1::client::zwp_idle_inhibitor_v1::ZwpIdleInhibitorV1;

thread_local! {
    static LINE: Cell<Option<&'static Line>> = const { Cell::new(None) };
}

struct Desk;

struct Line {
    display: *mut c_void,
    bus: Connection,
    events: EventQueue<Desk>,
    idle: Option<ZwpIdleInhibitManagerV1>,
}

impl Dispatch<WlRegistry, GlobalListContents> for Desk {
    fn event(
        _: &mut Self,
        _: &WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

delegate_noop!(Desk: ignore ZwpIdleInhibitManagerV1);
delegate_noop!(Desk: ignore ZwpIdleInhibitorV1);

impl Line {
    fn open(display: *mut c_void) -> Option<&'static Self> {
        if let Some(line) = LINE.get().filter(|line| line.display == display) {
            return Some(line);
        }
        let bus = Connection::from_backend(unsafe { Backend::from_foreign_display(display.cast()) });
        let (globals, events) =
            registry_queue_init::<Desk>(&bus).inspect_err(|error| eprintln!("staying awake: {error}")).ok()?;
        let idle = globals.bind(&events.handle(), 1..=1, ()).ok();
        let line: &'static Self = Box::leak(Box::new(Self { display, bus, events, idle }));
        LINE.set(Some(line));
        Some(line)
    }
}

pub struct Lit {
    line: &'static Line,
    idle: &'static ZwpIdleInhibitManagerV1,
    surface: WlSurface,
    held: Option<ZwpIdleInhibitorV1>,
}

impl Lit {
    pub fn over(window: &Window) -> Option<Self> {
        let RawWindowHandle::Wayland(surface) = HasWindowHandle::window_handle(window).ok()?.as_raw() else {
            return None;
        };
        let RawDisplayHandle::Wayland(display) = HasDisplayHandle::display_handle(window).ok()?.as_raw() else {
            return None;
        };
        let line = Line::open(display.display.as_ptr())?;
        let idle = line.idle.as_ref()?;
        let id = unsafe { ObjectId::from_ptr(WlSurface::interface(), surface.surface.as_ptr().cast()) }.ok()?;
        Some(Self { line, idle, surface: WlSurface::from_id(&line.bus, id).ok()?, held: None })
    }

    pub fn hold(&mut self, on: bool) {
        if on == self.held.is_some() || !self.surface.is_alive() {
            return;
        }
        match self.held.take() {
            Some(held) => held.destroy(),
            None => self.held = Some(self.idle.create_inhibitor(&self.surface, &self.line.events.handle(), ())),
        }
        if let Err(error) = self.line.bus.flush() {
            eprintln!("staying awake: {error}");
        }
    }
}
