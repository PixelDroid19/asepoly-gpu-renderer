//! What one client has sent so far: the world's buffers and the texture.

use wgpu::util::DeviceExt;

use crate::message::{float_at, TexturePart, World, LINE_BYTES, MARKER_BYTES, TRIANGLE_BYTES};

pub struct Scene {
    pub triangles: Option<wgpu::Buffer>,
    pub blend_indices: Option<wgpu::Buffer>,
    pub triangle_count: u32,
    /// Middle of every triangle, to draw the see-through ones from far to near.
    centers: Vec<[f32; 3]>,
    /// Largest coordinate of the world, which bounds its depth.
    pub extent: f32,
    pub lines: Option<wgpu::Buffer>,
    pub line_count: u32,
    pub lines_before_markers: u32,
    pub markers: Option<wgpu::Buffer>,
    pub marker_count: u32,
    pub texture: wgpu::Texture,
    pub translucent: bool,
    pub highlight: wgpu::Texture,
    marked: Vec<u32>,
    alpha: Vec<bool>,
    partial: usize,
    pub bindings: Option<wgpu::BindGroup>,
    pub uniforms: wgpu::Buffer,
}

fn uint_texture(
    device: &wgpu::Device,
    size: (u32, u32),
    format: wgpu::TextureFormat,
) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: None,
        size: wgpu::Extent3d {
            width: size.0,
            height: size.1,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
        texture_binding_view_dimension: None,
    })
}

/// Writes w x h texels at (x, y).
fn write_texels(
    queue: &wgpu::Queue,
    texture: &wgpu::Texture,
    x: u32,
    y: u32,
    w: u32,
    h: u32,
    data: &[u8],
) {
    queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture,
            mip_level: 0,
            origin: wgpu::Origin3d { x, y, z: 0 },
            aspect: wgpu::TextureAspect::All,
        },
        data,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(data.len() as u32 / h),
            rows_per_image: Some(h),
        },
        wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
    );
}

const COLOR: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Uint;
const MASK: wgpu::TextureFormat = wgpu::TextureFormat::R8Uint;

impl Scene {
    pub fn new(device: &wgpu::Device) -> Self {
        Scene {
            triangles: None,
            blend_indices: None,
            triangle_count: 0,
            centers: Vec::new(),
            extent: 1.0,
            lines: None,
            line_count: 0,
            lines_before_markers: 0,
            markers: None,
            marker_count: 0,
            texture: uint_texture(device, (1, 1), COLOR),
            translucent: false,
            highlight: uint_texture(device, (1, 1), MASK),
            marked: Vec::new(),
            partial: 0,
            alpha: vec![false],
            bindings: None,
            uniforms: device.create_buffer(&wgpu::BufferDescriptor {
                label: None,
                size: crate::message::UNIFORM_BYTES as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
        }
    }

    pub fn set_world(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, world: &World) {
        let vertices = |slot: &mut Option<wgpu::Buffer>, data: &[u8]| {
            if data.is_empty() {
                *slot = None;
            } else if let Some(buffer) = slot.as_ref().filter(|b| b.size() == data.len() as u64) {
                queue.write_buffer(buffer, 0, data);
            } else {
                *slot = Some(
                    device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                        label: None,
                        contents: data,
                        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                    }),
                );
            }
        };
        vertices(&mut self.triangles, world.triangles);
        if self.triangle_count as usize != world.triangles.len() / TRIANGLE_BYTES {
            self.blend_indices = None;
        }
        self.triangle_count = (world.triangles.len() / TRIANGLE_BYTES) as u32;
        vertices(&mut self.lines, world.lines);
        self.line_count = (world.lines.len() / LINE_BYTES) as u32;
        self.lines_before_markers = world.lines_before_markers;
        vertices(&mut self.markers, world.markers);
        self.marker_count = (world.markers.len() / MARKER_BYTES) as u32;
        self.extent = 4.0;
        for record in world
            .lines
            .as_chunks::<LINE_BYTES>()
            .0
            .iter()
            .map(|l| &l[..24])
            .chain(
                world
                    .markers
                    .as_chunks::<MARKER_BYTES>()
                    .0
                    .iter()
                    .map(|m| &m[..12]),
            )
        {
            for i in 0..record.len() / 4 {
                self.extent = self.extent.max(float_at(record, i).abs());
            }
        }
        self.centers.clear();
        let count = self.triangle_count as usize;
        if self.centers.capacity() > 2 * count {
            self.centers = Vec::with_capacity(count);
        } else {
            self.centers.reserve_exact(count);
        }
        for triangle in world.triangles.as_chunks::<TRIANGLE_BYTES>().0 {
            let corner = |axis: usize, k: usize| float_at(triangle, k * 6 + axis);
            let center =
                [0, 1, 2].map(|axis| (corner(axis, 0) + corner(axis, 1) + corner(axis, 2)) / 3.0);
            for k in 0..3 {
                for axis in 0..3 {
                    self.extent = self.extent.max(corner(axis, k).abs());
                }
            }
            self.centers.push(center);
        }
    }

    pub fn set_texture(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, part: &TexturePart) {
        if (self.texture.width(), self.texture.height()) != part.size {
            self.texture = uint_texture(device, part.size, COLOR);
            self.highlight = uint_texture(device, part.size, MASK);
            self.marked = Vec::new();
            self.bindings = None;
            self.alpha = vec![false; (part.size.0 * part.size.1) as usize];
            self.partial = 0;
        }
        for (row, data) in part.texels.chunks_exact(part.w as usize * 4).enumerate() {
            let start = (row + part.y as usize) * part.size.0 as usize + part.x as usize;
            for (slot, pixel) in self.alpha[start..]
                .iter_mut()
                .zip(data.as_chunks::<4>().0.iter())
            {
                let partial = matches!(pixel[3], 1..=254);
                self.partial = self.partial - *slot as usize + partial as usize;
                *slot = partial;
            }
        }
        self.translucent = self.partial != 0;
        write_texels(
            queue,
            &self.texture,
            part.x,
            part.y,
            part.w,
            part.h,
            part.texels,
        );
    }

    /// Marks these texels and no others.
    pub fn set_highlight(&mut self, queue: &wgpu::Queue, texels: &[u32]) {
        if self.marked == texels {
            return;
        }
        let (w, h) = (self.highlight.width(), self.highlight.height());
        let rows = self
            .marked
            .iter()
            .chain(texels)
            .map(|t| t / w)
            .filter(|&row| row < h);
        let (first, last) = rows.fold((h, 0), |(lo, hi), row| (lo.min(row), hi.max(row)));
        self.marked = texels.to_vec();
        if first > last {
            return;
        }
        let mut mask = vec![0u8; (w * (last - first + 1)) as usize];
        for &t in texels {
            if let Some(m) = t
                .checked_sub(first * w)
                .and_then(|i| mask.get_mut(i as usize))
            {
                *m = 1;
            }
        }
        write_texels(queue, &self.highlight, 0, first, w, last - first + 1, &mask);
    }

    /// Vertex numbers of all triangles from the farthest to the nearest along `back`, the direction
    /// from the scene to the camera.
    pub fn far_to_near(&self, back: [f32; 3]) -> Vec<u32> {
        let depth = |t: u32| {
            let c = self.centers[t as usize];
            c[0] * back[0] + c[1] * back[1] + c[2] * back[2]
        };
        let mut order: Vec<u32> = (0..self.triangle_count).collect();
        order.sort_by(|&a, &b| depth(a).total_cmp(&depth(b)));
        order
            .into_iter()
            .flat_map(|t| [t * 3, t * 3 + 1, t * 3 + 2])
            .collect()
    }
}
