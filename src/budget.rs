//! Estimate scene and frame storage across clients sharing one device.
//! Driver allocations, network buffers and short-lived copies are outside this budget.

use crate::message::{Message, World, LINE_BYTES, MARKER_BYTES};
use std::sync::Mutex;

const LIMIT: u64 = 1024 * 1024 * 1024;

/// Shadow maps and the depth buffer they share.
fn shadow_bytes(world: &World) -> u64 {
    world
        .lighting
        .as_ref()
        .filter(|l| l.views > 0)
        .map_or(0, |l| {
            4 * u64::from(l.map_size) * u64::from(l.map_size) * (u64::from(l.views) + 1)
        })
}

pub struct Reservation<'a> {
    used: &'a Mutex<u64>,
    world: u64,
    tail: u64,
    texture: u64,
    frame: u64,
}

impl<'a> Reservation<'a> {
    pub fn new(used: &'a Mutex<u64>) -> Self {
        Self {
            used,
            world: 0,
            tail: 0,
            texture: 0,
            frame: 0,
        }
    }

    pub fn reserve(&mut self, msg: &Message) -> Result<(), String> {
        let (slot, bytes) = match msg {
            Message::World(w) => {
                let vertices = w.triangles.len() + w.lines.len() + w.markers.len();
                // Centers, reach, depth order and translucent triangle indices; reach of the rest.
                let triangles = 32 * w.triangle_count() as u64;
                let rest = w.lines.len() / LINE_BYTES + w.markers.len() / MARKER_BYTES;
                (
                    &mut self.world,
                    vertices as u64 + triangles + 4 * rest as u64 + shadow_bytes(w),
                )
            }
            Message::Patch(p) => (&mut self.tail, p.tail.len() as u64),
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
        let mut total = self.used.lock().unwrap_or_else(|e| e.into_inner());
        let next = *total - *slot + bytes;
        if next > LIMIT {
            return Err("renderer memory budget exceeded".into());
        }
        *total = next;
        *slot = bytes;
        if matches!(msg, Message::World(_)) {
            *total -= std::mem::take(&mut self.tail); // the new world has all of its lines
        }
        Ok(())
    }
}

impl Drop for Reservation<'_> {
    fn drop(&mut self) {
        let mut total = self.used.lock().unwrap_or_else(|e| e.into_inner());
        *total -= self.world + self.tail + self.texture + self.frame;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::message::Frame;

    #[test]
    fn clients_share_space_and_failed_resize_preserves_the_old_reservation() {
        let used = Mutex::new(0);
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
        let before = *used.lock().unwrap();
        assert!(clients[3].reserve(&frame(4096)).is_err());
        assert_eq!(*used.lock().unwrap(), before);
        clients[0].reserve(&frame(1)).unwrap();
        clients[3].reserve(&frame(4096)).unwrap();
        drop(clients);
        assert_eq!(*used.lock().unwrap(), 0);
    }
}
