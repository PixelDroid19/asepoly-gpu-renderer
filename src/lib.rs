//! Render the same scenes in-process or through the local WebSocket executable.
//! Binary requests are described in docs/protocol.md. No socket is opened here.

mod budget;
mod gpu;
mod lit;
mod message;
mod scene;

use budget::Reservation;
use gpu::{Gpu, Targets};
use message::Message;
use scene::Scene;
use std::sync::Mutex;

pub const MAX_MESSAGE: usize = 64 * 1024 * 1024 + 128;

/// Space-separated fields. Clients should ignore keys they do not recognize.
pub fn capabilities() -> String {
    format!(
        "protocol=1 version={} max_side={} max_pixels={} max_message={} patches=1 lights=1 world_patches=2",
        env!("CARGO_PKG_VERSION"),
        message::MAX_SIZE,
        message::MAX_PIXELS,
        MAX_MESSAGE
    )
}

/// One graphics device shared by independent clients.
pub struct Renderer {
    gpu: Gpu,
    reserved: Mutex<u64>,
}

impl Renderer {
    pub fn new() -> Result<Self, String> {
        Ok(Self {
            gpu: Gpu::new()?,
            reserved: Mutex::new(0),
        })
    }

    pub fn adapter_name(&self) -> &str {
        &self.gpu.adapter_name
    }

    pub fn client(&self) -> Client<'_> {
        Client {
            gpu: &self.gpu,
            scene: Scene::new(&self.gpu.device),
            targets: None,
            memory: Reservation::new(&self.reserved),
            pending_upload: false,
        }
    }
}

/// A scene, its texture and its last render target. Drop it to release its reservation.
pub struct Client<'a> {
    gpu: &'a Gpu,
    scene: Scene,
    targets: Option<Targets>,
    memory: Reservation<'a>,
    pending_upload: bool,
}

impl Client<'_> {
    /// World and texture updates return None. Frames return tightly packed RGBA8.
    pub fn submit(&mut self, data: &[u8]) -> Result<Option<Vec<u8>>, String> {
        if data.len() > MAX_MESSAGE {
            return Err("message too long".into());
        }
        let request = message::parse(data)?;
        let mut patched = 0;
        if let Message::Patch(patch) = &request {
            self.scene.accepts(patch)?;
            patched = self.scene.bytes_after(patch);
        }
        self.memory.reserve(&request, patched)?;
        let gpu = self.gpu;
        // Queue writes keep staging memory until submitted, even without a draw.
        if self.pending_upload && !matches!(request, Message::Frame(_)) {
            gpu.queue.submit([]);
        }
        match request {
            Message::World(world) => self.scene.set_world(&gpu.device, &gpu.queue, &world),
            Message::Patch(patch) => self.scene.patch_world(&gpu.device, &gpu.queue, &patch),
            Message::Texture(part) => self.scene.set_texture(&gpu.device, &gpu.queue, &part),
            Message::Frame(frame) => {
                let cached = self
                    .targets
                    .take()
                    .filter(|t| (t.w, t.h) == (frame.w, frame.h));
                let targets = self
                    .targets
                    .insert(cached.unwrap_or_else(|| Targets::new(&gpu.device, frame.w, frame.h)));
                let pixels = gpu.render(&frame, &mut self.scene, targets)?;
                self.pending_upload = false;
                return Ok(Some(pixels));
            }
        }
        self.pending_upload = true;
        Ok(None)
    }
}

impl Drop for Client<'_> {
    fn drop(&mut self) {
        if self.pending_upload {
            self.gpu.queue.submit([]);
        }
    }
}
