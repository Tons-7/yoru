use std::cell::{Cell, RefCell};
use std::ops::Range;
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::rc::Rc;
use std::sync::Arc;

use anyhow::{Result, anyhow};
use futures::channel::oneshot::Receiver;
use gpui::{
    Bounds, Capslock, ComposedScene, DevicePixels, DispatchEventResult, Edges, GpuSpecs, KeyDownEvent, KeyUpEvent,
    Keystroke, Modifiers, MouseButton, MouseDownEvent, MouseUpEvent, PinchEvent, Pixels, PlatformAtlas,
    PlatformCompositionSurface, PlatformDisplay, PlatformInput, PlatformInputHandler, PlatformSurfaceAttachment,
    PlatformWindow, Point, PromptButton, PromptLevel, RequestFrameOptions, Scene, Size, TextInputStateChange,
    TouchEvent, TouchId, TouchPhase, WindowAppearance, WindowBackgroundAppearance, WindowBounds, WindowControlArea,
    WindowInsets, WindowVisibility, px, size,
};
use gpui_renderer_wgpu::{GpuContext, WgpuRenderer};
use raw_window_handle::{DisplayHandle, HandleError, HasDisplayHandle, HasWindowHandle, WindowHandle};

use super::gpu::{self, Glass};
use super::under::Under;

const TRIES: u32 = 60;
const STILL: f32 = 8.;
const NEAR_THE_LINE: f32 = 28.;

pub struct Slot<T>(RefCell<Option<T>>);

impl<T> Default for Slot<T> {
    fn default() -> Self {
        Self(RefCell::new(None))
    }
}

impl<T> Slot<T> {
    fn set(&self, value: T) {
        drop(self.0.replace(Some(value)));
    }

    fn with<R>(&self, call: impl FnOnce(&mut T) -> R) -> Option<R> {
        let mut value = self.0.take()?;
        let result = catch_unwind(AssertUnwindSafe(|| call(&mut value)));
        self.0.borrow_mut().get_or_insert(value);
        Some(result.unwrap_or_else(|panic| resume_unwind(panic)))
    }
}

type OnResize = Box<dyn FnMut(Size<Pixels>, f32)>;
type OnInput = Box<dyn FnMut(PlatformInput) -> DispatchEventResult>;

struct Drawing {
    context: GpuContext,
    renderer: WgpuRenderer,
}

pub struct Pane {
    glass: RefCell<Option<Glass>>,
    drawing: RefCell<Option<Drawing>>,
    under: Under,
    words: RefCell<String>,
    solid: Cell<bool>,
    pixels: Cell<(u32, u32)>,
    scale: Cell<f32>,
    edges: Cell<[f32; 4]>,
    finger: Cell<Point<Pixels>>,
    pressed: Cell<Point<Pixels>>,
    press: Cell<u64>,
    held: Cell<bool>,
    typing: RefCell<Option<PlatformInputHandler>>,
    writing: Cell<bool>,
    written: RefCell<Option<(String, usize, usize)>>,
    whole: Cell<bool>,
    asked: Cell<bool>,
    refused: Cell<bool>,
    failed: Cell<u32>,
    on_frame: Slot<Box<dyn FnMut(RequestFrameOptions)>>,
    on_input: Slot<OnInput>,
    on_resize: Slot<OnResize>,
    on_insets: Slot<Box<dyn FnMut(WindowInsets)>>,
    on_seen: Slot<Box<dyn FnMut(WindowVisibility)>>,
}

impl Default for Pane {
    fn default() -> Self {
        Self {
            glass: RefCell::default(),
            drawing: RefCell::default(),
            under: Under::default(),
            words: RefCell::default(),
            solid: Cell::new(false),
            pixels: Cell::new((1, 1)),
            scale: Cell::new(1.),
            edges: Cell::default(),
            finger: Cell::default(),
            pressed: Cell::default(),
            press: Cell::new(0),
            held: Cell::new(false),
            typing: RefCell::default(),
            writing: Cell::new(false),
            written: RefCell::default(),
            whole: Cell::new(true),
            asked: Cell::new(false),
            refused: Cell::new(false),
            failed: Cell::new(0),
            on_frame: Slot::default(),
            on_input: Slot::default(),
            on_resize: Slot::default(),
            on_insets: Slot::default(),
            on_seen: Slot::default(),
        }
    }
}

impl Pane {
    pub fn words(&self) -> String {
        self.words.borrow().clone()
    }

    pub fn solid(&self) -> bool {
        self.solid.get()
    }

    pub fn scale(&self) -> f32 {
        self.scale.get()
    }

    pub fn ready(&self) -> bool {
        self.glass.borrow().is_some()
    }

    fn size(&self) -> Size<Pixels> {
        let ((width, height), scale) = (self.pixels.get(), self.scale.get());
        size(px(width as f32 / scale), px(height as f32 / scale))
    }

    fn seen(&self) -> WindowVisibility {
        if self.ready() { WindowVisibility::Visible } else { WindowVisibility::Hidden }
    }

    fn insets(&self) -> WindowInsets {
        let scale = self.scale.get();
        let [left, top, right, bottom] = self.edges.get().map(|edge| px(edge / scale));
        WindowInsets { safe_area: Edges { top, right, bottom, left }, ..WindowInsets::default() }
    }

    pub fn ask(&self) {
        if self.ready() && !self.asked.replace(true) {
            crate::ask_frame();
        }
    }

    fn ask_whole(&self) {
        self.whole.set(true);
        self.ask();
    }

    pub fn attach(&self, glass: Glass, pixels: (u32, u32), scale: f32) {
        let same = self.glass.borrow().as_ref() == Some(&glass);
        let turned = self.pixels.replace(pixels) != pixels;
        let scaled = self.scale.replace(scale) != scale;
        if let Some(drawing) = &mut *self.drawing.borrow_mut() {
            if same && !self.refused.get() {
                let (width, height) = pixels;
                drawing.renderer.update_drawable_size(size(DevicePixels(width as i32), DevicePixels(height as i32)));
            } else {
                self.renew(drawing, &glass);
            }
        }
        self.glass.replace(Some(glass));
        self.under.lay_again();
        self.failed.set(0);
        self.asked.set(false);
        if turned || scaled {
            self.on_resize.with(|call| call(self.size(), scale));
            self.on_insets.with(|call| call(self.insets()));
        }
        self.on_seen.with(|call| call(WindowVisibility::Visible));
        self.ask_whole();
    }

    pub fn detach(&self) {
        if let Some(drawing) = &mut *self.drawing.borrow_mut() {
            drawing.renderer.unconfigure_surface();
        }
        self.glass.take();
        self.asked.set(false);
        self.on_seen.with(|call| call(WindowVisibility::Hidden));
    }

    pub fn set_edges(&self, edges: [f32; 4]) {
        if self.edges.replace(edges) != edges {
            self.on_insets.with(|call| call(self.insets()));
            self.ask();
        }
    }

    pub fn touch(&self, event: TouchEvent) {
        let (at, phase) = (event.position, event.phase);
        if phase == TouchPhase::Started {
            self.pressed.set(at);
        }
        let away = at - self.pressed.get();
        let still = away.x.abs().max(away.y.abs()) < px(STILL);
        if phase != TouchPhase::Moved || !still {
            self.press.set(self.press.get().wrapping_add(1));
        }
        if self.held.get() {
            self.held.set(phase == TouchPhase::Moved);
            if phase != TouchPhase::Started {
                return;
            }
        }
        let tapped = phase == TouchPhase::Ended && still;
        self.finger.set(at);
        self.on_input.with(|call| call(PlatformInput::Touch(event)));
        if tapped {
            self.raise_the_keyboard(at);
        }
    }

    pub fn pinch(&self, event: PinchEvent) {
        if !self.held.get() {
            self.on_input.with(|call| call(PlatformInput::Pinch(event)));
        }
    }

    pub fn press_number(&self) -> u64 {
        self.press.get()
    }

    pub fn rests(&self, press: u64, id: TouchId) {
        if self.press.get() != press {
            return;
        }
        let (button, position) = (MouseButton::Right, self.pressed.get());
        let down = MouseDownEvent { button, position, click_count: 1, ..MouseDownEvent::default() };
        let up = MouseUpEvent { button, position, click_count: 1, ..MouseUpEvent::default() };
        let opened =
            self.on_input.with(|call| call(PlatformInput::MouseDown(down))).is_some_and(|told| !told.propagate);
        self.on_input.with(|call| call(PlatformInput::MouseUp(up)));
        if opened {
            let phase = TouchPhase::Cancelled;
            let lost = TouchEvent { id, phase, position, predicted_position: None, force: None, timestamp: None };
            self.on_input.with(|call| call(PlatformInput::Touch(lost)));
            self.held.set(true);
            crate::buzz();
        }
        self.ask();
    }

    pub fn frame(&self) -> bool {
        let asked = self.asked.replace(false);
        if !self.ready() {
            return asked;
        }
        self.mend();
        let force_render = self.whole.replace(false);
        self.on_frame.with(|call| call(RequestFrameOptions { force_render, ..RequestFrameOptions::default() }));
        self.follow_the_field();
        asked
    }

    fn with_typing<R>(&self, work: impl FnOnce(&mut PlatformInputHandler) -> R) -> Option<R> {
        let mut typing = self.typing.take()?;
        let result = work(&mut typing);
        self.typing.borrow_mut().get_or_insert(typing);
        Some(result)
    }

    fn writes(&self, on: bool) {
        self.writing.set(on);
        self.written.take();
        if !on {
            crate::field(false, "", 0, 0);
        }
        self.ask();
    }

    fn follow_the_field(&self) {
        if !self.writing.get() {
            return;
        }
        let now = self.with_typing(|typing| {
            let caret = typing.selected_text_range(true)?.range;
            let text = typing.text_for_range(0..usize::MAX, &mut None).unwrap_or_default();
            Some((text, caret.start, caret.end))
        });
        let Some(now) = now.flatten() else { return };
        if self.written.borrow().as_ref() != Some(&now) {
            crate::field(true, &now.0, now.1, now.2);
            self.written.replace(Some(now));
        }
    }

    pub fn write(&self, place: Range<usize>, text: &str, whole: (String, usize, usize)) {
        if self.writing.get() && self.with_typing(|typing| typing.replace_text_in_range(Some(place), text)).is_some() {
            self.written.replace(Some(whole));
            self.ask();
        }
    }

    pub fn key(&self, keystroke: Keystroke) {
        let letter = keystroke.key_char.clone();
        let press = KeyDownEvent { keystroke: keystroke.clone(), is_held: false, prefer_character_input: false };
        let passed = self.on_input.with(|call| call(PlatformInput::KeyDown(press))).is_some_and(|told| told.propagate);
        if let Some(letter) = letter.filter(|_| passed && self.writing.get()) {
            self.with_typing(|typing| typing.replace_text_in_range(None, &letter));
        }
        self.on_input.with(|call| call(PlatformInput::KeyUp(KeyUpEvent { keystroke })));
        self.ask();
    }

    fn raise_the_keyboard(&self, tap: Point<Pixels>) {
        if !self.writing.get() {
            return;
        }
        let line = self.with_typing(|typing| {
            let caret = typing.selected_text_range(true)?.range;
            typing.bounds_for_range(caret)
        });
        if line.flatten().is_some_and(|line| (line.center().y - tap.y).abs() < px(NEAR_THE_LINE)) {
            crate::raise();
        }
    }

    fn mend(&self) {
        let glass = self.glass.borrow().clone();
        let mut drawing = self.drawing.borrow_mut();
        let (Some(glass), Some(drawing)) = (glass, &mut *drawing) else { return };
        if !drawing.renderer.device_lost() {
            if self.refused.get() && self.renew(drawing, &glass) {
                self.whole.set(true);
            }
            return;
        }
        self.under.forget();
        match drawing.renderer.recover(&glass) {
            Ok(()) => {
                self.refused.set(false);
                self.whole.set(true);
            }
            Err(error) => {
                log::error!("controls: the GPU did not come back: {error:#}");
                self.again();
            }
        }
    }

    fn renew(&self, drawing: &mut Drawing, glass: &Glass) -> bool {
        let renewed = drawing.renew(glass, self.pixels.get());
        if let Err(error) = &renewed {
            log::error!("controls: the new surface was refused: {error:#}");
        }
        self.refused.set(renewed.is_err());
        renewed.is_ok()
    }

    fn again(&self) {
        let failed = self.failed.get() + 1;
        self.failed.set(failed);
        if failed <= TRIES {
            self.ask_whole();
        } else {
            log::error!("controls: {TRIES} frames in a row were not drawn");
        }
    }
}

impl Drawing {
    fn renew(&mut self, glass: &Glass, pixels: (u32, u32)) -> Result<()> {
        let context = self.context.borrow();
        let context = context.as_ref().ok_or_else(|| anyhow!("the GPU is gone"))?;
        self.renderer.replace_surface(glass, gpu::config(pixels), &context.instance)
    }
}

pub struct PhoneWindow {
    pane: Rc<Pane>,
    atlas: Arc<dyn PlatformAtlas>,
}

impl PhoneWindow {
    pub fn new(pane: &Rc<Pane>) -> Result<Self> {
        let glass = pane.glass.borrow().clone().ok_or_else(|| anyhow!("there is no surface yet"))?;
        let gpu::Opened { context, renderer, words, solid } = gpu::open(&glass, pane.pixels.get())?;
        let atlas = renderer.sprite_atlas().clone();
        pane.words.replace(words);
        pane.solid.set(solid);
        pane.drawing.replace(Some(Drawing { context, renderer }));
        Ok(Self { pane: pane.clone(), atlas })
    }
}

impl HasWindowHandle for PhoneWindow {
    fn window_handle(&self) -> std::result::Result<WindowHandle<'_>, HandleError> {
        Err(HandleError::Unavailable)
    }
}

impl HasDisplayHandle for PhoneWindow {
    fn display_handle(&self) -> std::result::Result<DisplayHandle<'_>, HandleError> {
        Ok(DisplayHandle::android())
    }
}

impl PlatformWindow for PhoneWindow {
    fn bounds(&self) -> Bounds<Pixels> {
        Bounds::new(Point::default(), self.pane.size())
    }

    fn is_maximized(&self) -> bool {
        true
    }

    fn window_bounds(&self) -> WindowBounds {
        WindowBounds::Fullscreen(self.bounds())
    }

    fn content_size(&self) -> Size<Pixels> {
        self.pane.size()
    }

    fn resize(&mut self, _: Size<Pixels>) {}

    fn scale_factor(&self) -> f32 {
        self.pane.scale()
    }

    fn appearance(&self) -> WindowAppearance {
        WindowAppearance::Dark
    }

    fn display(&self) -> Option<Rc<dyn PlatformDisplay>> {
        None
    }

    fn mouse_position(&self) -> Point<Pixels> {
        self.pane.finger.get()
    }

    fn modifiers(&self) -> Modifiers {
        Modifiers::default()
    }

    fn capslock(&self) -> Capslock {
        Capslock { on: false }
    }

    fn set_input_handler(&mut self, handler: PlatformInputHandler) {
        self.pane.typing.replace(Some(handler));
    }

    fn take_input_handler(&mut self) -> Option<PlatformInputHandler> {
        self.pane.typing.take()
    }

    fn text_input_state_changed(&self, change: TextInputStateChange) {
        match change {
            TextInputStateChange::FocusGained => self.pane.writes(true),
            TextInputStateChange::FocusLost => self.pane.writes(false),
            TextInputStateChange::SelectionChanged | TextInputStateChange::ContentChanged => self.pane.ask(),
        }
    }

    fn show_soft_keyboard(&self) {
        crate::raise();
    }

    fn prompt(&self, _: PromptLevel, _: &str, _: Option<&str>, _: &[PromptButton]) -> Option<Receiver<usize>> {
        None
    }

    fn activate(&self) {}

    fn is_active(&self) -> bool {
        true
    }

    fn visibility(&self) -> WindowVisibility {
        self.pane.seen()
    }

    fn is_hovered(&self) -> bool {
        false
    }

    fn background_appearance(&self) -> WindowBackgroundAppearance {
        WindowBackgroundAppearance::Transparent
    }

    fn set_title(&mut self, _: &str) {}

    fn set_background_appearance(&self, _: WindowBackgroundAppearance) {}

    fn minimize(&self) {}

    fn zoom(&self) {}

    fn toggle_fullscreen(&self) {}

    fn is_fullscreen(&self) -> bool {
        true
    }

    fn frame_waker(&self) -> Option<Rc<dyn Fn()>> {
        let pane = Rc::downgrade(&self.pane);
        Some(Rc::new(move || {
            if let Some(pane) = pane.upgrade() {
                pane.ask();
            }
        }))
    }

    fn on_request_frame(&self, call: Box<dyn FnMut(RequestFrameOptions)>) {
        self.pane.on_frame.set(call);
    }

    fn on_input(&self, call: Box<dyn FnMut(PlatformInput) -> DispatchEventResult>) {
        self.pane.on_input.set(call);
    }

    fn on_active_status_change(&self, _: Box<dyn FnMut(bool)>) {}

    fn on_visibility_change(&self, call: Box<dyn FnMut(WindowVisibility)>) {
        self.pane.on_seen.set(call);
    }

    fn on_hover_status_change(&self, _: Box<dyn FnMut(bool)>) {}

    fn on_resize(&self, call: Box<dyn FnMut(Size<Pixels>, f32)>) {
        self.pane.on_resize.set(call);
    }

    fn on_moved(&self, _: Box<dyn FnMut()>) {}

    fn on_display_changed(&self, _: Box<dyn FnMut()>) {}

    fn on_should_close(&self, _: Box<dyn FnMut() -> bool>) {}

    fn on_hit_test_window_control(&self, _: Box<dyn FnMut() -> Option<WindowControlArea>>) {}

    fn on_close(&self, _: Box<dyn FnOnce()>) {}

    fn on_appearance_changed(&self, _: Box<dyn FnMut()>) {}

    fn draw(&self, scene: &Scene) {
        let drawn = match &mut *self.pane.drawing.borrow_mut() {
            Some(drawing) => drawing.renderer.draw(scene) && !drawing.renderer.needs_redraw(),
            None => return,
        };
        if drawn {
            self.pane.failed.set(0);
        } else if self.pane.ready() {
            self.pane.again();
        }
    }

    fn draw_composed(&self, scene: ComposedScene<'_>) {
        let top = match &*self.pane.drawing.borrow() {
            Some(drawing) => self.pane.under.split(&scene, &drawing.renderer, self.pane.pixels.get()),
            None => return,
        };
        self.draw(top.as_ref().unwrap_or(scene.scene()));
    }

    fn enable_window_composition(&self) -> Result<()> {
        anyhow::ensure!(!self.pane.solid(), "this phone can't lay a film under the page");
        Ok(())
    }

    fn create_native_surface(&self) -> Result<Rc<dyn PlatformSurfaceAttachment>> {
        self.pane.under.film()
    }

    fn set_composition_order(&self, surfaces: &[PlatformCompositionSurface]) -> Result<()> {
        self.pane.under.arrange(surfaces);
        Ok(())
    }

    fn schedule_frame(&self) {
        self.pane.ask();
    }

    fn sprite_atlas(&self) -> Arc<dyn PlatformAtlas> {
        self.atlas.clone()
    }

    fn is_subpixel_rendering_supported(&self) -> bool {
        false
    }

    fn gpu_specs(&self) -> Option<GpuSpecs> {
        self.pane.drawing.borrow().as_ref()?.renderer.gpu_specs()
    }

    fn update_ime_position(&self, _: Bounds<Pixels>) {}

    fn insets(&self) -> WindowInsets {
        self.pane.insets()
    }

    fn on_insets_changed(&self, call: Box<dyn FnMut(WindowInsets)>) {
        self.pane.on_insets.set(call);
    }
}
