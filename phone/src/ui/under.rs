use std::any::Any;
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use anyhow::{Result, anyhow};
use gpui::{
    Bounds, ComposedScene, CompositionSurfaceId, DevicePixels, PlatformCompositionSurface,
    PlatformCompositionSurfaceContent, PlatformSurfaceAttachment, Point, Scene, size,
};
use gpui_renderer_wgpu::WgpuRenderer;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

use super::gpu::{self, Glass};

const PAGE: i32 = 1;
const LOWEST: i32 = -1000;

thread_local! {
    static NEXT: Cell<i32> = const { Cell::new(PAGE + 1) };
}

struct Place {
    id: i32,
    glass: Glass,
    bounds: Cell<Bounds<DevicePixels>>,
    order: Cell<i32>,
    shown: Cell<bool>,
}

impl Place {
    fn lay(&self) {
        let Bounds { origin, size } = self.bounds.get();
        let place = [origin.x.0, origin.y.0, size.width.0, size.height.0];
        crate::under_lay(self.id, place, self.order.get(), self.shown.get());
    }

    fn covers(&self, (width, height): (u32, u32)) -> bool {
        let Bounds { origin, size } = self.bounds.get();
        let ends = (origin.x.0 + size.width.0, origin.y.0 + size.height.0);
        self.shown.get() && origin.x.0 <= 0 && origin.y.0 <= 0 && ends.0 >= width as i32 && ends.1 >= height as i32
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        crate::under_drop(self.id);
    }
}

struct Film(Rc<Place>);

impl PlatformSurfaceAttachment for Film {
    fn set_bounds(&self, bounds: Bounds<DevicePixels>) -> Result<()> {
        if self.0.bounds.replace(bounds) != bounds {
            self.0.lay();
        }
        Ok(())
    }

    fn bounds(&self) -> Bounds<DevicePixels> {
        self.0.bounds.get()
    }

    fn set_parent_origin(&self, _: Point<DevicePixels>) -> Result<()> {
        Ok(())
    }

    fn set_visible(&self, shown: bool) -> Result<()> {
        if self.0.shown.replace(shown) != shown {
            self.0.lay();
        }
        Ok(())
    }

    fn platform_handle(&self) -> Result<Box<dyn Any>> {
        let window = self.0.glass.window_handle().map_err(|error| anyhow!("{error}"))?;
        Ok(Box::new(window.as_raw()))
    }
}

struct Page {
    renderer: WgpuRenderer,
    pixels: (u32, u32),
    shown: bool,
    _glass: Glass,
}

impl Page {
    fn new(above: &WgpuRenderer, pixels: (u32, u32)) -> Result<Self> {
        let glass = make(PAGE, pixels, true)?;
        let config = gpui_renderer_wgpu::WgpuSurfaceConfig { transparent: false, ..gpu::config(pixels) };
        Ok(Self { renderer: above.new_sharing_atlas(&glass, config)?, pixels, shown: false, _glass: glass })
    }

    fn fit(&mut self, pixels: (u32, u32)) {
        if self.pixels != pixels {
            self.renderer.update_drawable_size(size(DevicePixels(pixels.0 as i32), DevicePixels(pixels.1 as i32)));
            self.pixels = pixels;
            self.lay();
        }
    }

    fn show(&mut self, shown: bool) {
        if self.shown != shown {
            self.shown = shown;
            self.lay();
        }
    }

    fn lay(&self) {
        crate::under_lay(PAGE, [0, 0, self.pixels.0 as i32, self.pixels.1 as i32], LOWEST, self.shown);
    }
}

impl Drop for Page {
    fn drop(&mut self) {
        self.renderer.destroy();
        crate::under_drop(PAGE);
    }
}

fn make(id: i32, (width, height): (u32, u32), solid: bool) -> Result<Glass> {
    let made = crate::under_make(id, (width as i32, height as i32), solid);
    made.map(Glass).ok_or_else(|| anyhow!("the phone gave no layer"))
}

#[derive(Default)]
pub struct Under {
    base: Cell<Option<CompositionSurfaceId>>,
    films: RefCell<Vec<Weak<Place>>>,
    page: RefCell<Option<Page>>,
    torn: Cell<bool>,
}

impl Under {
    pub fn film(&self) -> Result<Rc<dyn PlatformSurfaceAttachment>> {
        let id = NEXT.replace(NEXT.get() + 1);
        let place = Rc::new(Place {
            id,
            glass: make(id, (16, 9), true)?,
            bounds: Cell::default(),
            order: Cell::new(-1),
            shown: Cell::new(true),
        });
        self.films.borrow_mut().push(Rc::downgrade(&place));
        Ok(Rc::new(Film(place)))
    }

    pub fn arrange(&self, surfaces: &[PlatformCompositionSurface]) {
        let ours = surfaces.iter().find(|one| matches!(one.content, PlatformCompositionSurfaceContent::Gpui));
        self.base.set(ours.map(|one| one.id));
        let count = surfaces.len() as i32;
        for (at, surface) in surfaces.iter().enumerate() {
            let PlatformCompositionSurfaceContent::Native(film) = &surface.content else { continue };
            let handle = film.platform_handle().ok().and_then(|handle| handle.downcast::<RawWindowHandle>().ok());
            let order = at as i32 - count;
            for place in self.films() {
                let same = handle.is_some()
                    && place.glass.window_handle().ok().map(|own| own.as_raw()) == handle.as_deref().copied();
                if same && place.order.replace(order) != order {
                    place.lay();
                }
            }
        }
    }

    pub fn lay_again(&self) {
        self.films().iter().for_each(|place| place.lay());
        if let Some(page) = &*self.page.borrow() {
            page.lay();
        }
    }

    pub fn forget(&self) {
        self.page.take();
    }

    fn films(&self) -> Vec<Rc<Place>> {
        let mut films = self.films.borrow_mut();
        films.retain(|place| place.strong_count() > 0);
        films.iter().filter_map(Weak::upgrade).collect()
    }

    pub fn split(&self, scene: &ComposedScene, above: &WgpuRenderer, pixels: (u32, u32)) -> Option<Scene> {
        self.torn.set(false);
        let (base, films) = (self.base.get()?, self.films());
        if films.iter().all(|place| !place.shown.get()) {
            self.page.take();
            return None;
        }
        let covered = films.iter().any(|place| place.covers(pixels));
        let (mut below, mut top) = (Scene::default(), Scene::default());
        for layer in scene.layers() {
            let into = if layer.surface == base { &mut below } else { &mut top };
            for range in &layer.ranges {
                if let Err(error) = into.replay_balanced(range.clone(), scene.scene()) {
                    log::error!("splitting the picture into layers: {error:#}");
                    return None;
                }
            }
        }
        below.finish();
        top.finish();
        let mut page = self.page.borrow_mut();
        if page.is_none() {
            match Page::new(above, pixels) {
                Ok(made) => *page = Some(made),
                Err(error) => log::error!("no layer for the page under the film: {error:#}"),
            }
        }
        if let Some(page) = &mut *page {
            page.fit(pixels);
            let drawn = covered || page.renderer.draw(&below) && !page.renderer.needs_redraw();
            self.torn.set(!drawn);
            page.show(!covered);
        }
        Some(top)
    }

    pub fn is_torn(&self) -> bool {
        self.torn.take()
    }
}
