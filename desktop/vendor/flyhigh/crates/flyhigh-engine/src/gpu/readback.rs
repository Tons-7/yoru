//! Reading GPU buffers back: map futures, queue completion, blocking helpers.

use crate::{Gpu, Tensor};
use anyhow::Result;

/// Waits for everything submitted so far without `PollType::Wait`, which holds a lock of the device for as long as it
/// waits: a host that presents on the same device from another thread would miss its frames. False when the device is
/// lost.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn quiet_wait(device: &wgpu::Device, queue: &wgpu::Queue) -> bool {
    let done = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let tell = done.clone();
    queue.on_submitted_work_done(move || tell.store(true, std::sync::atomic::Ordering::Release));
    loop {
        if device.poll(wgpu::PollType::Poll).is_err() {
            return false;
        }
        if done.load(std::sync::atomic::Ordering::Acquire) {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_micros(200));
    }
}

impl Gpu {
    /// A tensor (or view) back as f32 `[c][h][w]`.
    pub fn readback_t(&self, t: &Tensor) -> Vec<f32> {
        let plane = (t.h * t.w) as usize;
        let all = self.readback(&t.buf, (t.c0 as usize + t.c as usize) * plane);
        all[t.c0 as usize * plane..].iter().map(|v| v * t.scale).collect()
    }
}

impl Gpu {
    pub fn wait(&self) {
        if self.lost_reason().is_none() {
            quiet_wait(&self.device, &self.queue);
        }
    }
    /// A lost device is reported here, not as a later map error (and not as wgpu's fatal error on the wait).
    pub fn wait_idle(&self) -> Result<()> {
        if let Some(why) = self.lost_reason() {
            anyhow::bail!("the GPU device is lost: {why}");
        }
        anyhow::ensure!(quiet_wait(&self.device, &self.queue), "device poll");
        Ok(())
    }
    pub fn readback(&self, buf: &super::memory::Buffer, n: usize) -> Vec<f32> {
        let stage = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: (n * self.esize()) as u64,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mut enc = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: None });
        enc.copy_buffer_to_buffer(buf.raw(), buf.offset(), &stage, 0, (n * self.esize()) as u64);
        self.queue.submit(Some(enc.finish()));
        let slice = stage.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |r| tx.send(r).unwrap());
        self.wait();
        rx.recv().unwrap().unwrap();
        let data = slice.get_mapped_range().unwrap();
        let v: Vec<f32> = if self.f32_mode {
            bytemuck::cast_slice::<u8, f32>(&data).to_vec()
        } else {
            bytemuck::cast_slice::<u8, u16>(&data).iter().map(|&b| half::f16::from_bits(b).to_f32()).collect()
        };
        drop(data);
        stage.unmap();
        v
    }
}

type MapState =
    std::sync::Arc<std::sync::Mutex<(Option<Result<(), wgpu::BufferAsyncError>>, Option<std::task::Waker>)>>;
pub struct MapWait {
    st: MapState,
}
// native: poll the device before awaiting
pub fn map_read(buf: &wgpu::Buffer) -> MapWait {
    let st: MapState = std::sync::Arc::new(std::sync::Mutex::new((None, None)));
    map_into(buf, st.clone());
    MapWait { st }
}

fn map_into(buf: &wgpu::Buffer, st: MapState) {
    buf.slice(..).map_async(wgpu::MapMode::Read, move |r| settle(&st, r));
}

fn settle(st: &MapState, r: Result<(), wgpu::BufferAsyncError>) {
    let mut g = st.lock().unwrap();
    g.0 = Some(r);
    if let Some(w) = g.1.take() {
        w.wake();
    }
}

/// The mapping behind a `MapWait` made before the copy it reads is submitted: `start` it after that submit. Dropped
/// unstarted, the wait fails.
pub(crate) struct MapLater {
    buf: wgpu::Buffer,
    st: MapState,
    started: bool,
}

impl MapLater {
    pub(crate) fn new(buf: wgpu::Buffer) -> (MapLater, MapWait) {
        let st: MapState = std::sync::Arc::new(std::sync::Mutex::new((None, None)));
        (MapLater { buf, st: st.clone(), started: false }, MapWait { st })
    }

    pub(crate) fn start(mut self) {
        self.started = true;
        map_into(&self.buf, self.st.clone());
    }
}

impl Drop for MapLater {
    fn drop(&mut self) {
        if !self.started {
            settle(&self.st, Err(wgpu::BufferAsyncError));
        }
    }
}
impl std::future::Future for MapWait {
    type Output = Result<(), wgpu::BufferAsyncError>;
    fn poll(self: std::pin::Pin<&mut Self>, cx: &mut std::task::Context<'_>) -> std::task::Poll<Self::Output> {
        let mut g = self.st.lock().unwrap();
        if let Some(r) = g.0.take() {
            std::task::Poll::Ready(r)
        } else {
            g.1 = Some(cx.waker().clone());
            std::task::Poll::Pending
        }
    }
}

/// A small GPU result on its way to the CPU: the staging buffer's mapping is awaited, the bytes decoded into `T` and
/// the buffer handed back to whoever lent it. Native hosts `block` on it, the browser awaits `finish` (the mapAsync
/// promise resolves it).
pub struct Readback<T> {
    stage: wgpu::Buffer,
    fut: MapWait,
    decode: Decode<T>,
    done: Option<Done>,
    _allocation: Option<std::rc::Rc<super::memory::Charge>>,
}
/// Turns the mapped bytes into the result.
pub type Decode<T> = Box<dyn FnOnce(&[u8]) -> T>;
/// Runs once the staging buffer is unmapped again (hands it back to its pool).
pub type Done = Box<dyn FnOnce()>;
impl<T> Readback<T> {
    /// `stage` must be `MAP_READ` and already the destination of a submitted copy; `done` runs after the decode.
    pub fn new(stage: wgpu::Buffer, decode: Decode<T>, done: Option<Done>) -> Self {
        let fut = map_read(&stage);
        Readback { stage, fut, decode, done, _allocation: None }
    }
    /// `new` for a copy not submitted yet: the mapping starts with the `MapLater`.
    pub(crate) fn later(stage: wgpu::Buffer, decode: Decode<T>) -> (Self, MapLater) {
        let (later, fut) = MapLater::new(stage.clone());
        (Readback { stage, fut, decode, done: None, _allocation: None }, later)
    }
    pub(crate) fn tracked(stage: &super::memory::Buffer, decode: Decode<T>, done: Option<Done>) -> Self {
        let mut readback = Self::new(stage.raw().clone(), decode, done);
        readback._allocation = Some(stage.charge.clone());
        readback
    }
    pub async fn finish(self) -> Result<T> {
        self.fut.await.map_err(|e| anyhow::anyhow!("map_async: {e:?}"))?;
        let v = {
            let d = self.stage.slice(..).get_mapped_range().map_err(|e| anyhow::anyhow!("mapped range: {e:?}"))?;
            (self.decode)(&d)
        };
        self.stage.unmap();
        if let Some(done) = self.done {
            done();
        }
        Ok(v)
    }
    /// The result if the mapping has completed, else the readback itself to try again later: a host that cannot await
    /// (a render loop) checks once per frame. Native needs a device poll first for the mapping to complete.
    pub fn try_finish(self) -> std::result::Result<Result<T>, Self> {
        let r = self.fut.st.lock().unwrap().0.take();
        let Some(r) = r else { return Err(self) };
        let v = match r {
            Err(e) => Err(anyhow::anyhow!("map_async: {e:?}")),
            Ok(()) => {
                let v = match self.stage.slice(..).get_mapped_range() {
                    Ok(d) => Ok((self.decode)(&d)),
                    Err(e) => Err(anyhow::anyhow!("mapped range: {e:?}")),
                };
                self.stage.unmap();
                v
            }
        };
        if let Some(done) = self.done {
            done();
        }
        Ok(v)
    }
    /// Native: poll the device and wait for the result.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn block(self, gpu: &Gpu) -> Result<T> {
        gpu.wait_idle()?;
        pollster::block_on(self.finish())
    }
}

pub struct QueueWait {
    st: std::sync::Arc<std::sync::Mutex<(bool, Option<std::task::Waker>)>>,
}
pub fn queue_done(queue: &wgpu::Queue) -> QueueWait {
    let st: std::sync::Arc<std::sync::Mutex<(bool, Option<std::task::Waker>)>> =
        std::sync::Arc::new(std::sync::Mutex::new((false, None)));
    let st2 = st.clone();
    queue.on_submitted_work_done(move || {
        let mut g = st2.lock().unwrap();
        g.0 = true;
        if let Some(w) = g.1.take() {
            w.wake();
        }
    });
    QueueWait { st }
}
impl std::future::Future for QueueWait {
    type Output = ();
    fn poll(self: std::pin::Pin<&mut Self>, cx: &mut std::task::Context<'_>) -> std::task::Poll<()> {
        let mut g = self.st.lock().unwrap();
        if g.0 {
            std::task::Poll::Ready(())
        } else {
            g.1 = Some(cx.waker().clone());
            std::task::Poll::Pending
        }
    }
}
