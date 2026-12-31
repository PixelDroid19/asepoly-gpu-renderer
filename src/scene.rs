//! What one client has sent so far: the world's buffers and the texture.

use wgpu::util::DeviceExt;

use crate::message::{
    float_at, word_at, Lighting, TexturePart, World, LIGHTING_BYTES, LINE_BYTES, MARKER_BYTES,
};

pub struct Scene {
    pub triangles: Option<wgpu::Buffer>,
    pub blend_indices: Option<wgpu::Buffer>,
    pub triangle_count: u32,
    /// Middle of every triangle, to draw the see-through ones from far to near.
    centers: Vec<[f32; 3]>,
    /// How each triangle of a lit world covers what is behind it: 0 as its texels say, see `Glass`.
    blends: Vec<u8>,
    pub lit: Option<Lit>,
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

/// What a world with lights has besides its triangles.
pub struct Lit {
    pub uniforms: wgpu::Buffer,
    pub maps: wgpu::Texture,
    pub map_views: Vec<wgpu::TextureView>,
    pub depth: wgpu::TextureView,
    pub views: u32,
    /// Alpha flags of the frame that the maps were drawn for; None when they are out of date.
    pub drawn: Option<u32>,
    pub bindings: Option<wgpu::BindGroup>,
}

impl Lit {
    fn new(device: &wgpu::Device, lighting: &Lighting) -> Self {
        let size = if lighting.views > 0 {
            lighting.map_size
        } else {
            1
        };
        let texture = |format, layers, usage| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some("shadow maps"),
                size: wgpu::Extent3d {
                    width: size,
                    height: size,
                    depth_or_array_layers: layers,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: usage | wgpu::TextureUsages::RENDER_ATTACHMENT,
                view_formats: &[],
                texture_binding_view_dimension: None,
            })
        };
        let maps = texture(
            wgpu::TextureFormat::R32Float,
            lighting.views.max(1),
            wgpu::TextureUsages::TEXTURE_BINDING,
        );
        let map_views = (0..lighting.views)
            .map(|layer| {
                maps.create_view(&wgpu::TextureViewDescriptor {
                    dimension: Some(wgpu::TextureViewDimension::D2),
                    base_array_layer: layer,
                    array_layer_count: Some(1),
                    ..Default::default()
                })
            })
            .collect();
        Lit {
            uniforms: device.create_buffer(&wgpu::BufferDescriptor {
                label: None,
                size: LIGHTING_BYTES as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            maps,
            map_views,
            depth: texture(
                wgpu::TextureFormat::Depth32Float,
                1,
                wgpu::TextureUsages::empty(),
            )
            .create_view(&Default::default()),
            views: lighting.views,
            drawn: None,
            bindings: None,
        }
    }

    fn fits(&self, lighting: &Lighting) -> bool {
        self.views == lighting.views
            && (lighting.views == 0 || self.maps.width() == lighting.map_size)
    }
}

/// Triangles that are drawn together, in order, with the same way of covering what is behind.
pub struct Run {
    pub blend: u8,
    pub indices: std::ops::Range<u32>,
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
            blends: Vec::new(),
            lit: None,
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
        if self.triangle_count as usize != world.triangle_count() {
            self.blend_indices = None;
        }
        self.triangle_count = world.triangle_count() as u32;
        self.set_lighting(device, queue, world);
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
        let words = world.stride() / 12; // of a vertex
        for triangle in world.triangles.chunks_exact(world.stride()) {
            let corner = |axis: usize, k: usize| float_at(triangle, k * words + axis);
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

    fn set_lighting(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, world: &World) {
        self.blends.clear();
        let Some(lighting) = &world.lighting else {
            self.lit = None;
            return;
        };
        if !self.lit.as_ref().is_some_and(|lit| lit.fits(lighting)) {
            self.lit = Some(Lit::new(device, lighting));
        }
        if let Some(lit) = &mut self.lit {
            queue.write_buffer(&lit.uniforms, 0, &lighting.uniforms);
            lit.drawn = None;
        }
        // a material that is not solid blends as `alpha` when it names no other way
        self.blends
            .extend(world.triangles.chunks_exact(world.stride()).map(|t| {
                let material = word_at(t, 9);
                let kind = (material & 7) as u8;
                if kind == 0 && (material >> 8) & 255 < 255 {
                    1
                } else {
                    kind.min(4)
                }
            }));
    }

    pub fn set_texture(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, part: &TexturePart) {
        if (self.texture.width(), self.texture.height()) != part.size {
            self.texture = uint_texture(device, part.size, COLOR);
            self.highlight = uint_texture(device, part.size, MASK);
            self.marked = Vec::new();
            self.bindings = None;
            if let Some(lit) = &mut self.lit {
                lit.bindings = None;
            }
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
        if let Some(lit) = self.lit.as_mut().filter(|l| l.drawn != Some(0)) {
            lit.drawn = None; // holes of the texture let light through
        }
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
        self.sorted((0..self.triangle_count).collect(), back)
            .into_iter()
            .flat_map(|t| [t * 3, t * 3 + 1, t * 3 + 2])
            .collect()
    }

    /// The same for a lit world, in runs that blend alike. all: also the triangles of solid materials.
    pub fn runs(&self, back: [f32; 3], all: bool) -> (Vec<u32>, Vec<Run>) {
        let chosen = (0..self.triangle_count)
            .filter(|&t| all || self.blends[t as usize] != 0)
            .collect();
        let mut indices = Vec::new();
        let mut runs: Vec<Run> = Vec::new();
        for t in self.sorted(chosen, back) {
            let blend = self.blends[t as usize].max(1);
            let from = indices.len() as u32;
            indices.extend([t * 3, t * 3 + 1, t * 3 + 2]);
            match runs.last_mut().filter(|run| run.blend == blend) {
                Some(run) => run.indices.end = from + 3,
                None => runs.push(Run {
                    blend,
                    indices: from..from + 3,
                }),
            }
        }
        (indices, runs)
    }

    fn sorted(&self, mut order: Vec<u32>, back: [f32; 3]) -> Vec<u32> {
        let depth = |t: u32| {
            let c = self.centers[t as usize];
            c[0] * back[0] + c[1] * back[1] + c[2] * back[2]
        };
        order.sort_by(|&a, &b| depth(a).total_cmp(&depth(b)));
        order
    }
}
