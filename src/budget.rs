//! Estimate scene and frame storage across clients sharing one device.
//! Driver allocations, network buffers and short-lived copies are outside this budget.

use crate::message::{Message, TRIANGLE_BYTES};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

const LIMIT: u64 = 1024 * 1024 * 1024;

pub struct Reservation<'a> {
    used: &'a AtomicU64,
    world: u64,
    texture: u64,
    frame: u64,
}

impl<'a> Reservation<'a> {
    pub fn new(used: &'a AtomicU64) -> Self {
        Self {
            used,
            world: 0,
            texture: 0,
            frame: 0,
        }
    }

    pub fn reserve(&mut self, msg: &Message) -> Result<(), String> {
        let (slot, bytes) = match msg {
            Message::World(w) => {
                let vertices = w.triangles.len() + w.lines.len() + w.markers.len();
                // Centers, depth order and translucent triangle indices.
                (
                    &mut self.world,
                    vertices as u64 + 32 * (w.triangles.len() / TRIANGLE_BYTES) as u64,
                )
            }
            Message::Texture(t) => (
                &mut self.texture,
                6 * u64::from(t.size.0) * u64::from(t.size.1),
            ),
            Message::Frame(f) => {
                let row = u64::from(f.w) * 4;
                let alignment = u64::from(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
                // Color, depth, face depth, returned pixels and padded readback.
                let storage = (4 * row + row.next_multiple_of(alignment)) * u64::from(f.h);
                (&mut self.frame, storage + 4 * f.highlight.len() as u64)
            }
        };
        self.used
            .fetch_update(Relaxed, Relaxed, |total| {
                let next = total - *slot + bytes;
                (next <= LIMIT).then_some(next)
            })
            .map_err(|_| "renderer memory budget exceeded")?;
        *slot = bytes;
        Ok(())
    }
}

impl Drop for Reservation<'_> {
    fn drop(&mut self) {
        self.used
            .fetch_sub(self.world + self.texture + self.frame, Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::message::Frame;

    #[test]
    fn clients_share_space_and_failed_resize_preserves_the_old_reservation() {
        let used = AtomicU64::new(0);
        let frame = |w| {
            Message::Frame(Frame {
                w,
                h: 4096,
                uniforms: &[],
                highlight: vec![],
            })
        };
        let mut clients: Vec<_> = (0..4).map(|_| Reservation::new(&used)).collect();
        for c in &mut clients[..3] {
            c.reserve(&frame(4096)).unwrap();
        }
        clients[3].reserve(&frame(1)).unwrap();
        let before = used.load(Relaxed);
        assert!(clients[3].reserve(&frame(4096)).is_err());
        assert_eq!(used.load(Relaxed), before);
        clients[0].reserve(&frame(1)).unwrap();
        clients[3].reserve(&frame(4096)).unwrap();
        drop(clients);
        assert_eq!(used.load(Relaxed), 0);
    }
}
