use std::ffi::c_void;
use std::mem::ManuallyDrop;
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result, anyhow, bail};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE, D3D11_CPU_ACCESS_READ, D3D11_MAP_FLAG_DO_NOT_WAIT,
    D3D11_MAP_READ, D3D11_MAPPED_SUBRESOURCE, D3D11_TEXTURE2D_DESC, D3D11_USAGE_STAGING,
    D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE, D3D11_VIDEO_PROCESSOR_CONTENT_DESC, D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC,
    D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC, D3D11_VIDEO_PROCESSOR_STREAM, D3D11_VIDEO_USAGE_PLAYBACK_NORMAL,
    D3D11_VPIV_DIMENSION_TEXTURE2D, D3D11_VPOV_DIMENSION_TEXTURE2D, ID3D11PixelShader, ID3D11Texture2D,
    ID3D11VideoContext1, ID3D11VideoDevice, ID3D11VideoProcessor, ID3D11VideoProcessorInputView,
    ID3D11VideoProcessorOutputView,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709, DXGI_FORMAT, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_R8_UNORM,
    DXGI_FORMAT_R10G10B10A2_UNORM, DXGI_RATIONAL,
};
use windows::Win32::Graphics::Dxgi::IDXGIDevice;
use windows::Win32::System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_DWORD, RRF_RT_REG_SZ, RegGetValueW};
use windows::core::{GUID, HSTRING, Interface};

pub use super::brighter_facts::Status;
use super::film::{Bright, Film, Light, Page, texture, view};
use super::gpu::{Gpu, Target, View};
use super::light_math::PLAIN_FILM;
use super::monitor_facts::{Hdr, Monitor};
use super::shade::made;

const NVIDIA: u32 = 0x10de;
const TRUE_HDR: GUID = GUID::from_u128(0xfdd62bb4_620b_4fd7_9ab3_1e59d0d544b3);
const VERSION: u32 = 4;
const METHOD: u32 = 3;
const PACE: DXGI_RATIONAL = DXGI_RATIONAL { Numerator: 24, Denominator: 1 };
const DISPLAY_CARDS: &str = r"SYSTEM\CurrentControlSet\Control\Class\{4d36e968-e325-11ce-bfc1-08002be10318}";
const MOST_CARDS: u32 = 32;

const ENOUGH: u32 = 8;
const LOOK_AGAIN: Duration = Duration::from_secs(1);
const TRY_AGAIN: Duration = Duration::from_secs(10);

const NO_CARD: &str = "Needs an NVIDIA RTX graphics card.";
const NO_DRIVER: &str = "This graphics card or its driver doesn't have RTX Video HDR.";
const ALREADY: &str = "This video is already HDR.";
const APP_OFF: &str = "RTX Video HDR is off in the NVIDIA App: turn it on under System, Video.";
const NO_CHANGE: &str = "The graphics card left the picture as it was.";

type Size = (u32, u32);

#[derive(Clone, Debug, PartialEq)]
enum Stage {
    Off,
    Blocked(&'static str),
    Starting,
    On,
    Refused(String),
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Verdict {
    Same,
    Unsure,
    Changed,
}

struct Card {
    name: String,
    nvidia: bool,
}

struct Kit {
    plain: ID3D11PixelShader,
    compare: ID3D11PixelShader,
    lift: ID3D11PixelShader,
    light: Light,
}

struct Sheet {
    texture: ID3D11Texture2D,
    target: Target,
    view: View,
}

struct Desk {
    size: Size,
    video: ID3D11VideoContext1,
    processor: ID3D11VideoProcessor,
    from: ID3D11VideoProcessorInputView,
    into: ID3D11VideoProcessorOutputView,
    given: Sheet,
    made: Sheet,
    told: Sheet,
    answer: ID3D11Texture2D,
    asked: bool,
    page: Page,
    #[cfg(test)]
    stand_in: Option<tests::StandIn>,
}

pub struct Brighter {
    card: Option<Card>,
    stage: Stage,
    screen: Option<Bright>,
    kit: Option<Kit>,
    building: Option<Receiver<Result<Kit>>>,
    desk: Option<Desk>,
    held: bool,
    same: u32,
    switch: Option<bool>,
    looked: Instant,
    refused: Instant,
    #[cfg(test)]
    stand_in: Option<tests::StandIn>,
}

fn card(gpu: &Gpu) -> Result<Card> {
    let about = unsafe { gpu.device.cast::<IDXGIDevice>()?.GetAdapter()?.GetDesc()? };
    let name = String::from_utf16_lossy(&about.Description).trim_end_matches('\0').to_string();
    Ok(Card { name, nvidia: about.VendorId == NVIDIA })
}

fn driver_word(at: u32, name: &str) -> Option<String> {
    let mut room = [0u16; 256];
    let mut bytes = size_of_val(&room) as u32;
    let (path, name) = (HSTRING::from(format!(r"{DISPLAY_CARDS}\{at:04}")), HSTRING::from(name));
    let into = Some(room.as_mut_ptr().cast::<c_void>());
    unsafe { RegGetValueW(HKEY_LOCAL_MACHINE, &path, &name, RRF_RT_REG_SZ, None, into, Some(&mut bytes)) }.ok().ok()?;
    Some(String::from_utf16_lossy(&room).split('\0').next().unwrap_or_default().to_string())
}

fn driver_number(at: u32, name: &str) -> Option<u32> {
    let mut number = 0u32;
    let mut bytes = size_of_val(&number) as u32;
    let (path, name) = (HSTRING::from(format!(r"{DISPLAY_CARDS}\{at:04}")), HSTRING::from(name));
    let into = Some((&raw mut number).cast::<c_void>());
    unsafe { RegGetValueW(HKEY_LOCAL_MACHINE, &path, &name, RRF_RT_REG_DWORD, None, into, Some(&mut bytes)) }
        .ok()
        .ok()?;
    Some(number)
}

fn app_switch(card: &str) -> Option<bool> {
    let at = (0..MOST_CARDS).find(|at| {
        driver_word(*at, "DriverDesc").is_some_and(|name| name == card)
            && driver_word(*at, "ProviderName").is_some_and(|name| name == "NVIDIA")
    })?;
    driver_number(at, "_User_Global_VAL_TrueHDR").map(|value| value != 0)
}

impl Kit {
    fn new(gpu: &Gpu) -> Result<Self> {
        let picture = |name| -> Result<ID3D11PixelShader> {
            let mut shader = None;
            unsafe { gpu.device.CreatePixelShader(made(name)?, None, Some(&mut shader))? };
            shader.context("no shader")
        };
        Ok(Self {
            plain: picture("brighter/plain")?,
            compare: picture("brighter/compare")?,
            lift: picture("brighter/lift")?,
            light: Light::new(gpu)?,
        })
    }
}

impl Sheet {
    fn new(gpu: &Gpu, size: Size, format: DXGI_FORMAT) -> Result<Self> {
        let texture = texture(gpu, size, format, D3D11_BIND_SHADER_RESOURCE.0 | D3D11_BIND_RENDER_TARGET.0)?;
        let mut target = None;
        unsafe { gpu.device.CreateRenderTargetView(&texture, None, Some(&mut target))? };
        Ok(Self { target: target.context("no page")?, view: view(gpu, &texture, format)?, texture })
    }
}

fn readable(gpu: &Gpu, from: &ID3D11Texture2D) -> Result<ID3D11Texture2D> {
    let mut about = D3D11_TEXTURE2D_DESC::default();
    let mut made = None;
    unsafe {
        from.GetDesc(&mut about);
        about.Usage = D3D11_USAGE_STAGING;
        about.BindFlags = 0;
        about.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
        gpu.device.CreateTexture2D(&about, None, Some(&mut made))?;
    }
    made.context("no picture to read")
}

fn has_true_hdr(video: &ID3D11VideoContext1, processor: &ID3D11VideoProcessor) -> bool {
    let mut has = 0u32;
    let asked = unsafe {
        let size = size_of_val(&has) as u32;
        video.VideoProcessorGetStreamExtension(processor, 0, &TRUE_HDR, size, (&raw mut has).cast())
    };
    asked >= 0 && has == 1
}

impl Desk {
    fn new(gpu: &Gpu, size: Size) -> Result<Self> {
        let given = Sheet::new(gpu, size, DXGI_FORMAT_B8G8R8A8_UNORM)?;
        let made = Sheet::new(gpu, size, DXGI_FORMAT_R10G10B10A2_UNORM)?;
        let told = Sheet::new(gpu, (1, 1), DXGI_FORMAT_R8_UNORM)?;
        let about = D3D11_VIDEO_PROCESSOR_CONTENT_DESC {
            InputFrameFormat: D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
            InputFrameRate: PACE,
            InputWidth: size.0,
            InputHeight: size.1,
            OutputFrameRate: PACE,
            OutputWidth: size.0,
            OutputHeight: size.1,
            Usage: D3D11_VIDEO_USAGE_PLAYBACK_NORMAL,
        };
        let input = D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC {
            ViewDimension: D3D11_VPIV_DIMENSION_TEXTURE2D,
            ..Default::default()
        };
        let output = D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC {
            ViewDimension: D3D11_VPOV_DIMENSION_TEXTURE2D,
            ..Default::default()
        };
        let device: ID3D11VideoDevice = gpu.device.cast()?;
        let video: ID3D11VideoContext1 = gpu.context.cast()?;
        let (mut from, mut into) = (None, None);
        let processor = unsafe {
            let maker = device.CreateVideoProcessorEnumerator(&about)?;
            device.CreateVideoProcessorInputView(&given.texture, &maker, &input, Some(&mut from))?;
            device.CreateVideoProcessorOutputView(&made.texture, &maker, &output, Some(&mut into))?;
            device.CreateVideoProcessor(&maker, 0)?
        };
        if !has_true_hdr(&video, &processor) {
            bail!(NO_DRIVER);
        }
        let wish = [VERSION, METHOD, 1u32];
        unsafe {
            video.VideoProcessorSetStreamAutoProcessingMode(&processor, 0, false);
            video.VideoProcessorSetStreamColorSpace1(&processor, 0, DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709);
            video.VideoProcessorSetOutputColorSpace1(&processor, DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709);
            let size = size_of_val(&wish) as u32;
            let asked = video.VideoProcessorSetStreamExtension(&processor, 0, &TRUE_HDR, size, wish.as_ptr().cast());
            windows::core::HRESULT(asked).ok()?;
        }
        Ok(Self {
            size,
            video,
            processor,
            from: from.context("no picture for the driver")?,
            into: into.context("no picture from the driver")?,
            answer: readable(gpu, &told.texture)?,
            given,
            made,
            told,
            asked: false,
            page: Page::new(gpu, size)?,
            #[cfg(test)]
            stand_in: None,
        })
    }

    fn convert(&self) -> Result<()> {
        let mut stream = D3D11_VIDEO_PROCESSOR_STREAM {
            Enable: true.into(),
            pInputSurface: ManuallyDrop::new(Some(self.from.clone())),
            ..Default::default()
        };
        let done =
            unsafe { self.video.VideoProcessorBlt(&self.processor, &self.into, 0, std::slice::from_ref(&stream)) };
        unsafe { ManuallyDrop::drop(&mut stream.pInputSurface) };
        Ok(done?)
    }

    fn run(&mut self, gpu: &Gpu, film: &Film, kit: &Kit, picture: &View) -> Result<()> {
        let area = (0., 0., self.size.0 as f32, self.size.1 as f32);
        film.pass(gpu, &kit.plain, &[Some(picture.clone())], &self.given.target, area);
        self.convert()?;
        #[cfg(test)]
        if let Some(stand_in) = self.stand_in {
            stand_in(gpu, film, &self.given.view, &self.made.target, area)?;
        }
        let both = [Some(self.made.view.clone()), Some(self.given.view.clone())];
        film.pass(gpu, &kit.compare, &both, &self.told.target, (0., 0., 1., 1.));
        if !self.asked {
            unsafe { gpu.context.CopyResource(&self.answer, &self.told.texture) };
            self.asked = true;
        }
        Ok(())
    }

    fn lift(&self, gpu: &Gpu, film: &Film, kit: &Kit, picture: &View) {
        let area = (0., 0., self.size.0 as f32, self.size.1 as f32);
        let all = [Some(self.made.view.clone()), Some(picture.clone()), Some(self.told.view.clone())];
        kit.light.lay(gpu);
        film.pass(gpu, &kit.lift, &all, &self.page.target, area);
        kit.light.lift(gpu);
    }

    fn verdict(&mut self, gpu: &Gpu) -> Option<Verdict> {
        if !self.asked {
            return None;
        }
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        let flags = D3D11_MAP_FLAG_DO_NOT_WAIT.0 as u32;
        unsafe { gpu.context.Map(&self.answer, 0, D3D11_MAP_READ, flags, Some(&mut mapped)) }.ok()?;
        let told = unsafe { *mapped.pData.cast::<u8>() };
        unsafe { gpu.context.Unmap(&self.answer, 0) };
        self.asked = false;
        Some(match told {
            0..64 => Verdict::Same,
            64..192 => Verdict::Unsure,
            _ => Verdict::Changed,
        })
    }
}

impl Brighter {
    pub fn new() -> Self {
        Self {
            card: None,
            stage: Stage::Off,
            screen: None,
            kit: None,
            building: None,
            desk: None,
            held: false,
            same: 0,
            switch: None,
            looked: Instant::now(),
            refused: Instant::now(),
            #[cfg(test)]
            stand_in: None,
        }
    }

    pub fn status(&self) -> Status {
        match &self.stage {
            Stage::Off => Status::Off,
            Stage::Starting => Status::Starting,
            Stage::On => Status::On,
            Stage::Blocked(why) => Status::Not((*why).into()),
            Stage::Refused(why) => Status::Not(why.clone()),
        }
    }

    pub fn is_on(&self) -> bool {
        self.held
    }

    fn rest(&mut self, stage: Stage) -> bool {
        (self.stage, self.same) = (stage, 0);
        (self.kit, self.building, self.desk) = (None, None, None);
        std::mem::take(&mut self.held)
    }

    fn refuse(&mut self, why: String) -> bool {
        self.refused = Instant::now();
        self.rest(Stage::Refused(why))
    }

    fn card_name(&mut self, gpu: &Gpu) -> Option<String> {
        if self.card.is_none() {
            self.card = Some(card(gpu).unwrap_or(Card { name: String::new(), nvidia: false }));
        }
        self.card.as_ref().filter(|card| card.nvidia).map(|card| card.name.clone())
    }

    fn worth_trying(&mut self, card: &str) -> bool {
        if self.looked.elapsed() < LOOK_AGAIN {
            return false;
        }
        self.looked = Instant::now();
        let before = std::mem::replace(&mut self.switch, app_switch(card));
        let unchanged = matches!(&self.stage, Stage::Refused(why) if why == NO_CHANGE);
        self.switch != before || unchanged && self.refused.elapsed() >= TRY_AGAIN
    }

    pub fn set(&mut self, gpu: &Gpu, on: bool, monitor: Option<Monitor>, film: &Film) -> bool {
        let words = monitor.map_or(Hdr::Unsure, |monitor| monitor.hdr).words();
        self.follow(gpu, on, monitor.and_then(|monitor| monitor.bright()).ok_or(words), film.is_hdr())
    }

    fn follow(&mut self, gpu: &Gpu, on: bool, screen: Result<Bright, &'static str>, hdr_film: bool) -> bool {
        if !on {
            return self.stage != Stage::Off && self.rest(Stage::Off);
        }
        let blocked =
            |brighter: &mut Self, why| brighter.stage != Stage::Blocked(why) && brighter.rest(Stage::Blocked(why));
        let Some(card) = self.card_name(gpu) else { return blocked(self, NO_CARD) };
        if hdr_film {
            return blocked(self, ALREADY);
        }
        let light = match screen {
            Ok(light) => light,
            Err(why) => return blocked(self, why),
        };
        let moved = self.screen.replace(light) != Some(light);
        if matches!(self.stage, Stage::Refused(_)) {
            if !moved && !self.worth_trying(&card) {
                return false;
            }
            self.rest(Stage::Starting);
        } else if !matches!(self.stage, Stage::Starting | Stage::On) {
            (self.switch, self.looked) = (app_switch(&card), Instant::now());
            self.rest(Stage::Starting);
        }
        if moved && let Some(kit) = &self.kit {
            kit.light.aim(gpu, &PLAIN_FILM, self.screen);
        }
        self.collect(gpu) | self.hear(gpu, &card) | (moved && self.held)
    }

    fn collect(&mut self, gpu: &Gpu) -> bool {
        if self.kit.is_some() {
            return false;
        }
        let Some(building) = &self.building else {
            self.build(gpu);
            return false;
        };
        let done = match building.try_recv() {
            Ok(done) => done,
            Err(TryRecvError::Empty) => return false,
            Err(TryRecvError::Disconnected) => Err(anyhow!("it stopped while starting")),
        };
        self.building = None;
        match done {
            Ok(kit) => {
                kit.light.aim(gpu, &PLAIN_FILM, self.screen);
                self.kit = Some(kit);
            }
            Err(error) => {
                self.refuse(format!("{error:#}"));
            }
        }
        true
    }

    fn build(&mut self, gpu: &Gpu) {
        let (gpu, (tell, done)) = (gpu.clone(), channel());
        let started = std::thread::Builder::new().name("brighter picture".into()).spawn(move || {
            let _ = tell.send(Kit::new(&gpu));
        });
        match started {
            Ok(_) => self.building = Some(done),
            Err(error) => {
                self.refuse(error.to_string());
            }
        }
    }

    fn hear(&mut self, gpu: &Gpu, card: &str) -> bool {
        let Some(verdict) = self.desk.as_mut().and_then(|desk| desk.verdict(gpu)) else { return false };
        self.weigh(verdict, || app_switch(card))
    }

    fn weigh(&mut self, verdict: Verdict, switch: impl FnOnce() -> Option<bool>) -> bool {
        match verdict {
            Verdict::Unsure => false,
            Verdict::Changed => {
                self.same = 0;
                std::mem::replace(&mut self.stage, Stage::On) != Stage::On
            }
            Verdict::Same => {
                self.same += 1;
                if self.same >= ENOUGH {
                    (self.switch, self.looked) = (switch(), Instant::now());
                    self.refuse(if self.switch == Some(false) { APP_OFF } else { NO_CHANGE }.into());
                }
                true
            }
        }
    }

    pub fn run(&mut self, gpu: &Gpu, film: &Film, picture: (&View, Size), room: Size) {
        self.held = false;
        if !matches!(self.stage, Stage::Starting | Stage::On) || self.kit.is_none() {
            return;
        }
        match self.make(gpu, film, picture, room) {
            Ok(held) => self.held = held,
            Err(error) => {
                eprintln!("the picture stays without RTX Video HDR: {error:#}");
                self.refuse(format!("{error:#}"));
            }
        }
    }

    fn make(&mut self, gpu: &Gpu, film: &Film, (picture, size): (&View, Size), room: Size) -> Result<bool> {
        let kit = self.kit.as_mut().context("no shaders")?;
        if self.desk.as_ref().is_none_or(|desk| desk.size != size) {
            self.desk = None;
            self.desk = Some(Desk::new(gpu, size)?);
        }
        let desk = self.desk.as_mut().context("no desk")?;
        #[cfg(test)]
        (desk.stand_in = self.stand_in);
        desk.run(gpu, film, kit, picture)?;
        if self.stage != Stage::On {
            return Ok(false);
        }
        kit.light.board(gpu, room)?;
        desk.lift(gpu, film, kit, picture);
        Ok(true)
    }

    fn all(&self) -> Option<(&Kit, &Desk, &Page)> {
        let kit = self.kit.as_ref().filter(|_| self.held)?;
        Some((kit, self.desk.as_ref()?, kit.light.drawn()?))
    }

    pub fn draw(&self, gpu: &Gpu, film: &Film, room: Size) -> Option<Target> {
        let (kit, desk, board) = self.all()?;
        film.draw_through(gpu, &kit.light.wide, &board.target, room, (&desk.page.view, desk.size));
        Some(board.target.clone())
    }

    pub fn finish(&self, gpu: &Gpu, film: &Film, target: &Target) {
        let Some((kit, _, board)) = self.all() else { return };
        let area = (0., 0., board.size.0 as f32, board.size.1 as f32);
        kit.light.lay(gpu);
        film.pass(gpu, &kit.light.finish, &[Some(board.view.clone())], target, area);
        kit.light.lift(gpu);
    }
}

#[cfg(test)]
mod tests {
    use windows::Win32::Graphics::Dxgi::{
        DXGI_MEMORY_SEGMENT_GROUP_LOCAL, DXGI_QUERY_VIDEO_MEMORY_INFO, IDXGIAdapter3,
    };
    use windows::core::s;

    use super::super::film_cases::{Case, cases};
    use super::super::flow::{Kept, Shot};
    use super::super::pairs;
    use super::super::shade::compile;
    use super::*;

    pub type StandIn = fn(&Gpu, &Film, &View, &Target, (f32, f32, f32, f32)) -> Result<()>;

    const SCREEN: Bright = Bright { white: 200., peak: 800. };
    const DARK: &str = "HDR is off";
    const SIZE: Size = (640, 360);
    const TURNS: usize = 400;

    const RAISED: &str = "
        float4 raised(Corner corner) : SV_Target {
            float3 code = first.Load(int3(corner.at.xy, 0)).rgb;
            float3 light = pow(code, 2.2);
            return float4(to_pq(light * (0.02 + 0.045 * light)), 1);
        }";

    fn raised(gpu: &Gpu, film: &Film, from: &View, into: &Target, area: (f32, f32, f32, f32)) -> Result<()> {
        let code = [include_str!("film.hlsl"), include_str!("light.hlsl"), RAISED].concat();
        let code = compile(&code, s!("raised"), s!("ps_5_0"))?;
        let mut shader = None;
        unsafe { gpu.device.CreatePixelShader(&code, None, Some(&mut shader))? };
        film.pass(gpu, &shader.context("no shader")?, &[Some(from.clone())], into, area);
        Ok(())
    }

    fn broken(_: &Gpu, _: &Film, _: &View, _: &Target, _: (f32, f32, f32, f32)) -> Result<()> {
        bail!("the driver said no")
    }

    fn read(gpu: &Gpu, from: &ID3D11Texture2D) -> Vec<[u32; 3]> {
        let copy = readable(gpu, from).unwrap();
        let mut about = D3D11_TEXTURE2D_DESC::default();
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        unsafe {
            from.GetDesc(&mut about);
            gpu.context.CopyResource(&copy, from);
            gpu.context.Map(&copy, 0, D3D11_MAP_READ, 0, Some(&mut mapped)).unwrap();
            let row = |at: u32| mapped.pData.cast::<u8>().add((at * mapped.RowPitch) as usize).cast::<u32>();
            let row = |at| std::slice::from_raw_parts(row(at), about.Width as usize);
            let all = (0..about.Height).flat_map(row).map(|word| [0, 10, 20].map(|by| word >> by & 1023)).collect();
            gpu.context.Unmap(&copy, 0);
            all
        }
    }

    fn picture(gpu: &Gpu, size: Size, light: impl Fn(u32, u32) -> [u8; 3]) -> Sheet {
        let sheet = Sheet::new(gpu, size, DXGI_FORMAT_B8G8R8A8_UNORM).unwrap();
        let bytes: Vec<u8> = (0..size.1)
            .flat_map(|y| (0..size.0).map(move |x| (x, y)))
            .flat_map(|(x, y)| {
                let [red, green, blue] = light(x, y);
                [blue, green, red, 255]
            })
            .collect();
        unsafe { gpu.context.UpdateSubresource(&sheet.texture, 0, None, bytes.as_ptr().cast(), size.0 * 4, 0) };
        sheet
    }

    fn ramp(x: u32, y: u32) -> [u8; 3] {
        let grey = (x * 255 / (SIZE.0 - 1)) as u8;
        if y < SIZE.1 / 2 { [grey; 3] } else { [grey, 0, 0] }
    }

    fn film(gpu: &Gpu, size: Size) -> Film {
        let mut film = Film::new(gpu).unwrap();
        film.become_made(size, size.0 as f64 / size.1 as f64);
        film
    }

    fn turn(brighter: &mut Brighter, gpu: &Gpu, film: &Film, from: (&View, Size)) {
        brighter.follow(gpu, true, Ok(SCREEN), false);
        brighter.run(gpu, film, from, from.1);
        unsafe { gpu.context.Flush() };
        std::thread::sleep(Duration::from_millis(2));
    }

    fn settle(brighter: &mut Brighter, gpu: &Gpu, film: &Film, from: (&View, Size)) {
        for _ in 0..TURNS {
            turn(brighter, gpu, film, from);
            if brighter.held || matches!(brighter.stage, Stage::Refused(_)) {
                return;
            }
        }
        panic!("it never settled: {:?}", brighter.stage);
    }

    fn rtx() -> Option<(Gpu, Brighter)> {
        let gpu = Gpu::open().ok()?;
        let mut brighter = Brighter::new();
        brighter.card_name(&gpu)?;
        Some((gpu, brighter))
    }

    #[test]
    fn it_says_why_it_is_not_on() {
        let Some((gpu, mut brighter)) = rtx() else { return };
        let mut said = |on, screen, hdr| {
            assert!(!brighter.follow(&gpu, on, screen, hdr) && !brighter.is_on());
            brighter.status()
        };
        assert_eq!(said(false, Ok(SCREEN), false), Status::Off);
        assert_eq!(said(true, Err(DARK), false), Status::Not(DARK.into()));
        assert_eq!(said(true, Ok(SCREEN), true), Status::Not(ALREADY.into()));
        assert_eq!(said(true, Ok(SCREEN), false), Status::Starting);
        assert_eq!(said(true, Err(DARK), false), Status::Not(DARK.into()));
        assert_eq!(said(false, Err(DARK), false), Status::Off);
        assert!(brighter.kit.is_none() && brighter.desk.is_none() && brighter.building.is_none());
    }

    #[test]
    fn a_picture_the_driver_left_alone_is_never_shown_as_hdr() {
        let Some((gpu, mut brighter)) = rtx() else { return };
        let (film, sheet) = (film(&gpu, SIZE), picture(&gpu, SIZE, ramp));
        settle(&mut brighter, &gpu, &film, (&sheet.view, SIZE));
        let said = brighter.status();
        pairs::note("brighter-driver", &format!("{said:?}, switch {:?}", brighter.switch));
        if said == Status::On {
            return;
        }
        assert!(!brighter.is_on() && brighter.desk.is_none());
        let why = if brighter.switch == Some(false) { APP_OFF } else { NO_CHANGE };
        assert_eq!(said, Status::Not(why.into()));
        assert!(!brighter.follow(&gpu, true, Ok(SCREEN), false));
        assert_eq!(brighter.status(), Status::Not(why.into()));
    }

    #[test]
    fn a_brighter_picture_reaches_the_screen_and_white_words_stay_white() {
        let Some((gpu, mut brighter)) = rtx() else { return };
        brighter.stand_in = Some(raised);
        let room = (SIZE.0, SIZE.1 + 40);
        let (film, sheet) = (film(&gpu, SIZE), picture(&gpu, SIZE, ramp));
        settle(&mut brighter, &gpu, &film, (&sheet.view, SIZE));
        assert_eq!(brighter.status(), Status::On);
        brighter.run(&gpu, &film, (&sheet.view, SIZE), room);
        let paper = brighter.draw(&gpu, &film, room).unwrap();
        let white = picture(&gpu, (8, 8), |_, _| [255; 3]);
        let kit = brighter.kit.as_ref().unwrap();
        film.pass(&gpu, &kit.plain, &[Some(white.view.clone())], &paper, (0., 0., 8., 8.));
        let shown = Sheet::new(&gpu, room, DXGI_FORMAT_R10G10B10A2_UNORM).unwrap();
        brighter.finish(&gpu, &film, &shown.target);
        let shown = read(&gpu, &shown.texture);
        let at = |x: u32, y: u32| shown[(y * room.0 + x) as usize];
        let near = |got: u32, nits: f64| {
            let want = super::super::light_math::to_pq(nits) * 1023.;
            assert!((got as f64 - want).abs() <= 3., "{got} is not {want}");
        };
        near(at(4, 4)[0], 200.);
        near(at(SIZE.0 - 1, 100)[0], 650.);
        assert_eq!(at(300, 2), [0; 3]);
        assert_eq!(at(300, room.1 - 2), [0; 3]);
        assert!(at(SIZE.0 - 1, 300)[0] > at(4, 4)[0] && at(SIZE.0 - 1, 300)[1] < 8);
    }

    #[test]
    fn it_goes_back_to_the_normal_picture_when_the_driver_stops() {
        let Some((gpu, mut brighter)) = rtx() else { return };
        brighter.stand_in = Some(raised);
        let (film, sheet) = (film(&gpu, SIZE), picture(&gpu, SIZE, ramp));
        let from = (&sheet.view, SIZE);
        settle(&mut brighter, &gpu, &film, from);
        assert!(brighter.is_on());
        brighter.stand_in = Some(broken);
        turn(&mut brighter, &gpu, &film, from);
        assert_eq!(brighter.status(), Status::Not("the driver said no".into()));
        assert!(!brighter.is_on() && brighter.draw(&gpu, &film, SIZE).is_none());
    }

    #[test]
    fn a_driver_that_goes_quiet_shows_the_normal_picture_at_once() {
        let Some((gpu, mut brighter)) = rtx() else { return };
        if app_switch(&brighter.card_name(&gpu).unwrap()) != Some(false) {
            return;
        }
        brighter.stand_in = Some(raised);
        let (film, sheet) = (film(&gpu, SIZE), picture(&gpu, SIZE, ramp));
        let from = (&sheet.view, SIZE);
        settle(&mut brighter, &gpu, &film, from);
        brighter.stand_in = None;
        turn(&mut brighter, &gpu, &film, from);
        assert!(brighter.is_on());
        brighter.draw(&gpu, &film, SIZE).unwrap();
        let shown = Sheet::new(&gpu, SIZE, DXGI_FORMAT_R10G10B10A2_UNORM).unwrap();
        brighter.finish(&gpu, &film, &shown.target);
        let white = read(&gpu, &shown.texture)[SIZE.0 as usize - 1][0];
        assert!((white as f64 - super::super::light_math::to_pq(200.) * 1023.).abs() <= 3., "{white}");
        for _ in 0..TURNS {
            turn(&mut brighter, &gpu, &film, from);
        }
        assert_eq!(brighter.status(), Status::Not(APP_OFF.into()));
        assert!(!brighter.is_on());
    }

    #[test]
    fn black_pictures_decide_nothing() {
        let Some((gpu, mut brighter)) = rtx() else { return };
        let (film, sheet) = (film(&gpu, SIZE), picture(&gpu, SIZE, |_, _| [0; 3]));
        for _ in 0..TURNS {
            turn(&mut brighter, &gpu, &film, (&sheet.view, SIZE));
        }
        assert_eq!(brighter.status(), Status::Starting);
        assert_eq!(brighter.same, 0);
        assert!(!brighter.weigh(Verdict::Unsure, || None));
    }

    #[test]
    fn a_moved_window_and_a_switched_off_screen_are_followed() {
        let Some((gpu, mut brighter)) = rtx() else { return };
        brighter.stand_in = Some(raised);
        let (film, sheet) = (film(&gpu, SIZE), picture(&gpu, SIZE, ramp));
        let from = (&sheet.view, SIZE);
        settle(&mut brighter, &gpu, &film, from);
        assert!(!brighter.follow(&gpu, true, Ok(SCREEN), false));
        brighter.run(&gpu, &film, from, SIZE);
        assert!(brighter.follow(&gpu, true, Ok(Bright { peak: 1000., ..SCREEN }), false) && brighter.is_on());
        assert!(brighter.follow(&gpu, true, Err(DARK), false) && !brighter.is_on());
        assert!(brighter.desk.is_none() && brighter.kit.is_none());
        settle(&mut brighter, &gpu, &film, from);
        assert!(brighter.is_on());
        let small = picture(&gpu, (320, 180), |x, _| [(x * 255 / 319) as u8; 3]);
        brighter.run(&gpu, &film, (&small.view, (320, 180)), SIZE);
        assert!(brighter.is_on() && brighter.desk.as_ref().unwrap().size == (320, 180));
        assert!(brighter.follow(&gpu, false, Ok(SCREEN), false) && brighter.status() == Status::Off);
    }

    fn card_memory(gpu: &Gpu) -> u64 {
        let mut about = DXGI_QUERY_VIDEO_MEMORY_INFO::default();
        unsafe {
            let adapter: IDXGIAdapter3 =
                gpu.device.cast::<IDXGIDevice>().unwrap().GetAdapter().unwrap().cast().unwrap();
            adapter.QueryVideoMemoryInfo(0, DXGI_MEMORY_SEGMENT_GROUP_LOCAL, &mut about).unwrap();
        }
        about.CurrentUsage
    }

    #[test]
    fn the_time_and_memory_of_a_thousand_pictures_are_noted() {
        if pairs::folder().is_none() {
            return;
        }
        let Some((gpu, mut brighter)) = rtx() else { return };
        let mut words = String::new();
        for size in [(1920, 1080), (3840, 2160)] {
            let (film, sheet) = (film(&gpu, size), picture(&gpu, size, |x, _| [(x % 256) as u8; 3]));
            let from = (&sheet.view, size);
            let before = card_memory(&gpu);
            brighter.stand_in = Some(raised);
            settle(&mut brighter, &gpu, &film, from);
            brighter.stand_in = None;
            let shown = Sheet::new(&gpu, size, DXGI_FORMAT_R10G10B10A2_UNORM).unwrap();
            let mut round = |count: u32| {
                let start = Instant::now();
                for _ in 0..count {
                    brighter.run(&gpu, &film, from, size);
                    brighter.draw(&gpu, &film, size).unwrap();
                    brighter.finish(&gpu, &film, &shown.target);
                }
                let asked = start.elapsed().as_secs_f64() * 1000. / count as f64;
                read(&gpu, &shown.texture);
                (asked, start.elapsed().as_secs_f64() * 1000. / count as f64)
            };
            round(100);
            let early = card_memory(&gpu);
            let (asked, whole) = round(1000);
            let late = card_memory(&gpu);
            brighter.follow(&gpu, false, Err(DARK), false);
            unsafe {
                gpu.context.ClearState();
                gpu.context.Flush();
            }
            std::thread::sleep(Duration::from_millis(500));
            let sizes = [before, early, late, card_memory(&gpu)].map(|bytes| bytes / 1_048_576);
            words += &format!("{size:?}: {whole:.2} ms each, asking {asked:.2} ms, MB before/100/1100/off {sizes:?}\n");
            let turns = [(); 12].map(|()| {
                brighter.stand_in = Some(raised);
                settle(&mut brighter, &gpu, &film, from);
                let on = card_memory(&gpu) / 1_048_576;
                brighter.follow(&gpu, false, Err(DARK), false);
                unsafe {
                    gpu.context.ClearState();
                    gpu.context.Flush();
                }
                std::thread::sleep(Duration::from_millis(100));
                (on, card_memory(&gpu) / 1_048_576)
            });
            words += &format!("MB on and off, twelve times {turns:?}\n");
        }
        pairs::note("time-brighter", &words);
    }

    #[test]
    fn films_look_the_same_after_it_was_on() {
        let Some((gpu, mut brighter)) = rtx() else { return };
        let normal = |case: &Case, film: &mut Film| {
            film.load(&gpu, &Shot::new(Kept::Planes(Default::default()), case.look(&case.frames[0]))).unwrap();
            let shown = Sheet::new(&gpu, case.room, DXGI_FORMAT_B8G8R8A8_UNORM).unwrap();
            film.draw(&gpu, &shown.target, case.room);
            read(&gpu, &shown.texture)
        };
        let cases: Vec<_> = cases().into_iter().filter(|case| case.name.starts_with("film-8bit")).collect();
        assert!(!cases.is_empty());
        for case in &cases {
            let mut fresh = Film::new(&gpu).unwrap();
            let before = normal(case, &mut fresh);
            brighter.stand_in = Some(raised);
            let (view, size) = fresh.picture().unwrap();
            let view = view.clone();
            settle(&mut brighter, &gpu, &fresh, (&view, size));
            assert!(brighter.is_on(), "{}", case.name);
            brighter.draw(&gpu, &fresh, case.room).unwrap();
            assert!(brighter.follow(&gpu, false, Err(DARK), false));
            assert!(normal(case, &mut fresh) == before, "{}", case.name);
        }
    }
}
