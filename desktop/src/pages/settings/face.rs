use std::cell::Cell;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use gpui::prelude::*;
use gpui::{
    AnyElement, App, Bounds, Context, Corners, Entity, FocusHandle, Focusable, HitboxBehavior, KeyDownEvent,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, RenderImage, Role, ScrollDelta,
    ScrollEvent, ScrollSource, SharedString, Subscription, Window, canvas, div, point, px, size,
};
use gpui_kit::TestSupportExt as _;
use image::codecs::jpeg::JpegEncoder;
use image::{DynamicImage, Frame, ImageDecoder as _, ImageFormat, ImageReader, Limits};
use image::{Rgb, RgbImage, RgbaImage, imageops};

use super::act;
use super::bits::{Below, answer, ear, gone, line, pick, silent, small, stack, told};
use super::facts::Ground;
use super::own;
use crate::images::picture;
use crate::look::{self, Words, u};
use crate::parts::button::button;
use crate::parts::card::Tone;
use crate::parts::controls::slider;
use crate::parts::settle::{Beneath as _, under};
use crate::parts::touch::{Touch, Toucher};
use crate::parts::{icon, layers, ring_inside};
use crate::server::settings::Profile;
use crate::state::fetching::MyProfile;
use crate::state::store;

const PICTURE: &str = "profile-picture";
const UNREADABLE: &str = "That picture couldn't be opened. Try a JPEG, PNG or WebP.";
const LARGEST_FILE: u64 = 64 << 20;
const LARGEST_SIDE: u32 = 1600;
const FACE: u32 = 128;
const FACE_BYTES: usize = 30_000;
const STAGE: (f32, f32) = (440., 320.);
const CIRCLE: f32 = 0.84;
const MOST_ZOOM: f32 = 4.;
const UNDER: [u8; 3] = [0x32, 0x37, 0x45];

struct Opened {
    picture: Arc<RgbaImage>,
    shown: Arc<RenderImage>,
    moving: bool,
}

fn open(file: &Path) -> Option<Opened> {
    if std::fs::metadata(file).ok()?.len() > LARGEST_FILE {
        return None;
    }
    let bytes = std::fs::read(file).ok()?;
    let mut reader = ImageReader::new(Cursor::new(bytes)).with_guessed_format().ok()?;
    let moving = reader.format() == Some(ImageFormat::Gif);
    let mut limits = Limits::default();
    (limits.max_image_width, limits.max_image_height) = (Some(16384), Some(16384));
    limits.max_alloc = Some(400 << 20);
    reader.limits(limits);
    let mut decoder = reader.into_decoder().ok()?;
    let turned = decoder.orientation().ok()?;
    let mut picture = DynamicImage::from_decoder(decoder).ok()?;
    picture.apply_orientation(turned);
    if picture.width().max(picture.height()) > LARGEST_SIDE {
        picture = picture.thumbnail(LARGEST_SIDE, LARGEST_SIDE);
    }
    let picture = picture.into_rgba8();
    let mut shown = picture.clone();
    shown.pixels_mut().for_each(|pixel| pixel.0.swap(0, 2));
    Some(Opened { picture: Arc::new(picture), shown: Arc::new(RenderImage::new([Frame::new(shown)])), moving })
}

fn base64(bytes: &[u8]) -> String {
    const LETTERS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for three in bytes.chunks(3) {
        let whole = three.iter().fold(0u32, |sum, byte| sum << 8 | u32::from(*byte)) << (8 * (3 - three.len()));
        for place in 0..4 {
            let letter = LETTERS[(whole >> (18 - 6 * place) & 63) as usize];
            out.push(if place <= three.len() { letter as char } else { '=' });
        }
    }
    out
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Crop {
    x: u32,
    y: u32,
    side: u32,
}

fn packed(picture: &RgbaImage, crop: Crop) -> Option<String> {
    let cut = imageops::crop_imm(picture, crop.x, crop.y, crop.side, crop.side).to_image();
    let small = imageops::resize(&cut, FACE, FACE, imageops::FilterType::CatmullRom);
    let solid = RgbImage::from_fn(FACE, FACE, |x, y| {
        let [r, g, b, a] = small.get_pixel(x, y).0;
        let over = |top: u8, under: u8| ((top as u32 * a as u32 + under as u32 * (255 - a as u32)) / 255) as u8;
        Rgb([over(r, UNDER[0]), over(g, UNDER[1]), over(b, UNDER[2])])
    });
    [90, 82, 60].into_iter().find_map(|quality| {
        let mut bytes = Vec::new();
        JpegEncoder::new_with_quality(&mut bytes, quality).encode_image(&solid).ok()?;
        (bytes.len() < FACE_BYTES).then(|| format!("data:image/jpeg;base64,{}", base64(&bytes)))
    })
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Framed {
    wide: f32,
    tall: f32,
    zoom: f32,
    x: f32,
    y: f32,
}

impl Framed {
    fn new(wide: u32, tall: u32) -> Self {
        Self { wide: wide.max(1) as f32, tall: tall.max(1) as f32, zoom: 1., x: 0., y: 0. }
    }

    fn circle() -> f32 {
        STAGE.0.min(STAGE.1) * CIRCLE
    }

    fn scale(self) -> f32 {
        Self::circle() / self.wide.min(self.tall) * self.zoom
    }

    fn held(self) -> Self {
        let most = |side: f32| ((side * self.scale() - Self::circle()) / 2.).max(0.);
        let (across, down) = (most(self.wide), most(self.tall));
        Self { x: self.x.clamp(-across, across), y: self.y.clamp(-down, down), ..self }
    }

    fn moved(self, x: f32, y: f32) -> Self {
        Self { x: self.x + x, y: self.y + y, ..self }.held()
    }

    fn zoomed(self, zoom: f32) -> Self {
        let zoom = zoom.clamp(1., MOST_ZOOM);
        let by = zoom / self.zoom;
        Self { zoom, x: self.x * by, y: self.y * by, ..self }.held()
    }

    fn crop(self) -> Crop {
        let side = (Self::circle() / self.scale()).min(self.wide).min(self.tall);
        let place = |whole: f32, moved: f32| {
            (whole / 2. - moved / self.scale() - side / 2.).clamp(0., (whole - side).max(0.)).floor() as u32
        };
        Crop { x: place(self.wide, self.x), y: place(self.tall, self.y), side: (side.floor() as u32).max(1) }
    }
}

pub struct Editor {
    opened: Option<Opened>,
    problem: Option<SharedString>,
    framed: Framed,
    pulled: Rc<Cell<Option<Point<Pixels>>>>,
    wide: Rc<Cell<Pixels>>,
    toucher: Toucher,
    focus: FocusHandle,
}

fn part(wide: Pixels) -> f32 {
    if wide > px(0.) { f32::from(wide) / STAGE.0 } else { 1. }
}

impl Focusable for Editor {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Editor {
    pub fn show(file: PathBuf, window: &mut Window, cx: &mut App) {
        let view = cx.new(|cx| {
            let opening = cx.background_spawn(async move { open(&file) });
            cx.spawn(async move |editor, cx| {
                let opened = opening.await;
                let _ = editor.update(cx, |editor: &mut Self, cx| {
                    match &opened {
                        Some(opened) => editor.framed = Framed::new(opened.picture.width(), opened.picture.height()),
                        None => editor.problem = Some(UNREADABLE.into()),
                    }
                    editor.opened = opened;
                    cx.notify();
                });
            })
            .detach();
            Self {
                opened: None,
                problem: None,
                framed: Framed::new(1, 1),
                pulled: Rc::default(),
                wide: Rc::default(),
                toucher: Toucher::default(),
                focus: cx.focus_handle(),
            }
        });
        layers::dialog("Edit picture", view, 488., window, cx);
    }

    fn turn(&mut self, framed: Framed, cx: &mut Context<Self>) {
        if self.opened.is_some() && self.framed != framed {
            self.framed = framed;
            cx.notify();
        }
    }

    fn key(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let step = if event.keystroke.modifiers.shift { 40. } else { 10. };
        let (x, y) = match event.keystroke.key.as_str() {
            "left" => (step, 0.),
            "right" => (-step, 0.),
            "up" => (0., step),
            "down" => (0., -step),
            _ => return,
        };
        cx.stop_propagation();
        self.turn(self.framed.moved(x, y), cx);
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(opened) = &self.opened else { return };
        let Some(data) = packed(&opened.picture, self.framed.crop()) else {
            self.problem = Some("That picture couldn't be made small enough.".into());
            return cx.notify();
        };
        window.defer(cx, move |window, cx| {
            layers::close(window, cx);
            upload(data, cx);
        });
    }

    fn stage(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let look = look::of(cx);
        let ring = ring_inside(look);
        let (framed, pulled, view) = (self.framed, self.pulled.clone(), cx.entity());
        let shown = self.opened.as_ref().map(|opened| opened.shown.clone());
        let ready = shown.is_some();
        let lit = self.focus.is_focused(window) && window.last_input_was_keyboard();
        let (wide, touched, fingered) = (self.wide.clone(), cx.entity(), self.pulled.clone());
        let touches = self.toucher.area({
            let wide = wide.clone();
            move |touch, _, cx| match touch {
                Touch::Down(at) => fingered.set(Some(at)),
                Touch::Move(at) => {
                    let by = at - fingered.replace(Some(at)).unwrap_or(at);
                    let one = part(wide.get());
                    touched.update(cx, |editor, cx| {
                        let next = editor.framed.moved(f32::from(by.x) / one, f32::from(by.y) / one);
                        editor.turn(next, cx);
                    });
                }
                Touch::Up(_) | Touch::Lost => fingered.set(None),
            }
        });
        let painted = canvas(
            |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
            move |bounds: Bounds<Pixels>, hitbox, window, cx| {
                let one = part(bounds.size.width);
                if wide.replace(bounds.size.width) != bounds.size.width {
                    let whole = view.entity_id();
                    window.defer(cx, move |_, cx| cx.notify(whole));
                }
                if let Some(shown) = shown {
                    let scale = framed.scale() * one;
                    let whole = size(px(framed.wide * scale), px(framed.tall * scale));
                    let middle = bounds.center() + point(px(framed.x * one), px(framed.y * one));
                    let place = Bounds { origin: middle - point(whole.width / 2., whole.height / 2.), size: whole };
                    let _ = window.paint_image(place, place, Corners::default(), shown, 0, false);
                }
                let id = hitbox.id;
                window.on_mouse_event({
                    let pulled = pulled.clone();
                    move |event: &MouseDownEvent, phase, window, _| {
                        if phase.bubble() && event.button == MouseButton::Left && hitbox.is_hovered(window) {
                            pulled.set(Some(event.position));
                            window.capture_pointer(id);
                        }
                    }
                });
                window.on_mouse_event({
                    let (pulled, view) = (pulled.clone(), view.clone());
                    move |event: &MouseMoveEvent, phase, _, cx| {
                        let Some(before) = pulled.get().filter(|_| phase.bubble()) else { return };
                        if event.pressed_button != Some(MouseButton::Left) {
                            return pulled.set(None);
                        }
                        pulled.set(Some(event.position));
                        let by = event.position - before;
                        view.update(cx, |editor, cx| {
                            let next = editor.framed.moved(f32::from(by.x) / one, f32::from(by.y) / one);
                            editor.turn(next, cx);
                        });
                    }
                });
                window.on_mouse_event(move |_: &MouseUpEvent, _, _, _| pulled.set(None));
            },
        )
        .absolute()
        .inset_0();
        let shade = gpui::black().opacity(0.6);
        let one = part(self.wide.get());
        let circle = Framed::circle() * one * 16. / f32::from(window.rem_size());
        div()
            .id("picture-stage")
            .role(Role::Group)
            .aria_label("Picture position: arrow keys move it")
            .test_support()
            .track_focus(&self.focus)
            .tab_index(0)
            .relative()
            .w(u(STAGE.0))
            .max_w_full()
            .h(u(STAGE.1))
            .overflow_hidden()
            .rounded(u(10.))
            .bg(look.page)
            .when(ready, |all| all.cursor_grab())
            .on_key_down(cx.listener(Self::key))
            .on_scroll(cx.listener(|editor, event: &ScrollEvent, _, cx| {
                let down = match event.delta {
                    ScrollDelta::Lines(lines) | ScrollDelta::Pages(lines) => lines.y,
                    ScrollDelta::Pixels(pixels) => f32::from(pixels.y),
                };
                cx.stop_propagation();
                if down != 0. && event.source != ScrollSource::Touch {
                    let by = if down > 0. { 1.1 } else { 1. / 1.1 };
                    editor.turn(editor.framed.zoomed(editor.framed.zoom * by), cx);
                }
            }))
            .child(painted)
            .child(
                div().absolute().inset_0().flex().items_center().justify_center().child(
                    div()
                        .flex_none()
                        .size(u(circle + 800.))
                        .rounded_full()
                        .border(u(400.))
                        .border_color(shade)
                        .child(div().size_full().rounded_full().border_2().border_color(gpui::white().opacity(0.85))),
                ),
            )
            .child(div().absolute().inset_0().rounded(u(10.)).when(lit, |all| all.shadow(ring)))
            .child(touches)
    }
}

impl Render for Editor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let ready = self.opened.is_some();
        let moving = self.opened.as_ref().is_some_and(|opened| opened.moving);
        let help = "Drag or use the arrow keys to move it. The slider zooms.";
        let help = if moving { format!("{help} A GIF is saved as a still picture.") } else { help.to_string() };
        let view = cx.entity();
        let off = (!ready).then(|| SharedString::from("No picture is open"));
        stack()
            .gap(u(12.))
            .child(small(help, cx))
            .child(self.stage(window, cx))
            .child(
                slider("zoom", "Zoom", self.framed.zoom, 1. ..=MOST_ZOOM)
                    .step(0.05)
                    .words(|zoom| format!("{}%", (zoom * 100.).round()).into())
                    .off(off.clone())
                    .on_change(move |zoom, _, cx| {
                        view.update(cx, |editor, cx| editor.turn(editor.framed.zoomed(zoom), cx));
                    }),
            )
            .beneath(under(
                "problem-slot",
                12.,
                self.problem.clone().map(|words| told("picture-problem", Tone::Bad, words, cx)),
            ))
            .child(
                line()
                    .pt(u(12.))
                    .justify_end()
                    .child(button("cancel", "Cancel").plain().on_click(|_, window, cx| {
                        layers::close(window, cx);
                    }))
                    .child(
                        button("save", "Save")
                            .main()
                            .off(off)
                            .on_click(cx.listener(|editor, _, window, cx| editor.save(window, cx))),
                    ),
            )
    }
}

pub fn took(profile: &Profile, cx: &mut App) {
    let profile = profile.clone();
    store::amend::<MyProfile>(move |_, now| *now = profile.clone(), cx);
}

fn upload(data: String, cx: &mut App) {
    act::ask_yoru(PICTURE, move |yoru| yoru.set_profile_picture(&data), took, cx);
}

pub struct Face {
    ground: Entity<Ground>,
    _ear: Subscription,
}

impl Face {
    pub fn new(ground: &Entity<Ground>, cx: &mut Context<Self>) -> Self {
        Self { ground: ground.clone(), _ear: ear(ground, cx) }
    }
}

impl Below for Face {
    fn empty(&self, cx: &App) -> bool {
        silent(PICTURE, cx)
    }
}

impl Render for Face {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        stack().children(answer(PICTURE, cx))
    }
}

impl Face {
    pub fn beside(face: &Entity<Self>, cx: &App) -> AnyElement {
        let look = look::of(cx);
        let ground = face.read(cx).ground.read(cx);
        let profile = ground.profile.as_ref().and_then(|profile| profile.data(cx));
        let host = ground.host(cx);
        let own = profile.as_ref().is_some_and(|profile| profile.avatar == "own");
        let url = profile.as_ref().filter(|profile| !profile.avatar.is_empty());
        let url = url.map(|profile| SharedString::from(format!("/api/profile/avatar?v={}", profile.version)));
        let letter = profile.as_ref().and_then(|profile| profile.shown.chars().next());
        let letter = letter.map(|letter| SharedString::from(letter.to_uppercase().to_string()));
        let busy = own::busy(PICTURE, cx);
        let off = gone(cx).or_else(|| (!host).then(|| "Changed on the computer Yoru runs on.".into()));
        let name = match (busy, own) {
            (true, _) => "Saving…",
            (_, true) => "Change",
            _ => "Upload",
        };
        let ink = look.muted;
        let missing = move |_: &mut Window, _: &mut App| {
            div().size_full().flex().items_center().justify_center().section_words().text_color(ink).map(|all| {
                match letter {
                    Some(letter) => all.child(letter),
                    None => all.child(icon("user").size(u(24.)).text_color(ink)),
                }
            })
        };
        line()
            .w_auto()
            .child(
                div()
                    .flex_none()
                    .size(u(44.))
                    .rounded_full()
                    .overflow_hidden()
                    .bg(look.control)
                    .child(picture(url).size_full().rounded_full().missing(missing)),
            )
            .when(own, |all| {
                all.child(button("picture-remove", "Remove").plain().off(off.clone()).on_click(|_, window, cx| {
                    let words = "Yoru goes back to your account's picture, or your first letter.";
                    let remove = |_: &mut Window, cx: &mut App| {
                        act::ask_yoru(PICTURE, |yoru| yoru.clear_profile_picture(), took, cx);
                    };
                    act::sure("Remove your picture?", words, "Remove picture", remove, window, cx);
                }))
            })
            .child(button("picture-pick", name).busy(busy).off(off).on_click(|_, window, cx| {
                pick(false, "Choose a picture", |file, window, cx| Editor::show(file, window, cx), window, cx);
            }))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_circle_never_leaves_the_picture() {
        let framed = Framed::new(800, 400);
        assert_eq!(framed.crop(), Crop { x: 200, y: 0, side: 400 });
        assert_eq!(framed.moved(9999., 9999.).crop(), Crop { x: 0, y: 0, side: 400 });
        assert_eq!(framed.moved(-9999., 0.).crop(), Crop { x: 400, y: 0, side: 400 });
        let close = framed.zoomed(2.);
        assert_eq!(close.crop(), Crop { x: 300, y: 100, side: 200 });
        assert_eq!(close.zoomed(99.).zoom, MOST_ZOOM);
        assert_eq!(close.moved(9999., 9999.).zoomed(0.).crop().side, 400);
    }

    #[test]
    fn a_saved_picture_is_small_and_ready_to_send() {
        let dot = |x: u32, y: u32| image::Rgba([(x * 7) as u8, (y * 13) as u8, (x * y) as u8, 255]);
        let busy = RgbaImage::from_fn(300, 200, dot);
        let data = packed(&busy, Framed::new(300, 200).crop()).unwrap();
        assert!(data.starts_with("data:image/jpeg;base64,/9j/"));
        assert!(data.len() < FACE_BYTES * 4 / 3 + 40);
    }

    #[test]
    fn bytes_are_written_like_the_web_does() {
        for (bytes, words) in [(&b""[..], ""), (b"a", "YQ=="), (b"ab", "YWI="), (b"abc", "YWJj")] {
            assert_eq!(base64(bytes), words);
        }
    }

    #[test]
    fn a_broken_file_is_not_opened() {
        assert!(open(Path::new("no-such-file.png")).is_none());
        assert!(open(Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml").as_path()).is_none());
    }
}
