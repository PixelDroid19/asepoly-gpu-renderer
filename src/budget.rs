//! Estimate scene and frame storage across clients sharing one device.
//! Driver allocations, network buffers and short-lived copies are outside this budget.

use crate::message::{Message, LINE_BYTES, MARKER_BYTES};
use std::sync::Mutex;

const LIMIT: u64 = 1024 * 1024 * 1024;

/// Shadow maps and the depth buffer they share.
pub fn shadow_bytes(views: u32, map_size: u32) -> u64 {
    if views == 0 {
        return 0;
    }
    4 * u64::from(map_size) * u64::from(map_size) * (u64::from(views) + 1)
}

/// Records of a world, with the bytes of a triangle, and what is kept of each one: center, reach, depth order
/// and translucent indices of a triangle, and the reach of the others.
pub fn world_bytes(triangles: usize, stride: usize, lines: usize, markers: usize) -> u64 {
    (triangles * (stride + 32) + lines * (LINE_BYTES + 4) + markers * (MARKER_BYTES + 4)) as u64
}

/// Changes what a part of a client takes, when there is room for it.
fn resize(used: &Mutex<u64>, slot: &mut u64, bytes: u64) -> Result<(), String> {
    let mut total = used.lock().unwrap_or_else(|e| e.into_inner());
    let next = *total - *slot + bytes;
    if next > LIMIT {
        return Err("renderer memory budget exceeded".into());
    }
    (*total, *slot) = (next, bytes);
    Ok(())
}

pub struct Reservation<'a> {
    used: &'a Mutex<u64>,
    world: u64,
    texture: u64,
    frame: u64,
}

impl<'a> Reservation<'a> {
    pub fn new(used: &'a Mutex<u64>) -> Self {
        Self {
            used,
            world: 0,
            texture: 0,
            frame: 0,
        }
    }

    /// patched: what the world takes after the message, if it is a patch.
    pub fn reserve(&mut self, msg: &Message, patched: u64) -> Result<(), String> {
        let (slot, bytes) = match msg {
            Message::World(w) => {
                let (lines, markers) = (w.lines.len() / LINE_BYTES, w.markers.len() / MARKER_BYTES);
                let shadows = w
                    .lighting
                    .as_ref()
                    .map_or(0, |l| shadow_bytes(l.views, l.map_size));
                (
                    &mut self.world,
                    world_bytes(w.triangle_count(), w.stride(), lines, markers) + shadows,
                )
            }
            Message::Patch(_) => (&mut self.world, patched),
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
        resize(self.used, slot, bytes)
    }
}

impl Drop for Reservation<'_> {
    fn drop(&mut self) {
        let mut total = self.used.lock().unwrap_or_else(|e| e.into_inner());
        *total -= self.world + self.texture + self.frame;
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
            c.reserve(&frame(4096), 0).unwrap();
        }
        clients[3].reserve(&frame(1), 0).unwrap();
        let before = *used.lock().unwrap();
        assert!(clients[3].reserve(&frame(4096), 0).is_err());
        assert_eq!(*used.lock().unwrap(), before);
        clients[0].reserve(&frame(1), 0).unwrap();
        clients[3].reserve(&frame(4096), 0).unwrap();
        drop(clients);
        assert_eq!(*used.lock().unwrap(), 0);
    }
}
