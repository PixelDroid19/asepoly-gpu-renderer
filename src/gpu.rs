//! The GPU device, its pipelines and how a frame is drawn.

use crate::lit::LitPipelines;
use crate::message::{float_at, Frame, LINE_BYTES, MARKER_BYTES, TRIANGLE_BYTES};
use crate::scene::Scene;

const FLAG_FLOOR: u32 = 1;
pub const FLAG_CUTOUT: u32 = 4;
pub const FLAG_BLEND: u32 = 8;
const FLAG_BOTH_SIDES: u32 = 16;

pub struct Gpu {
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    pub adapter_name: String,
    scene_layout: wgpu::BindGroupLayout,
    line_layout: wgpu::BindGroupLayout,
    floor: wgpu::RenderPipeline,
    faces: Sides,
    glass: Sides,
    lines: wgpu::RenderPipeline,
    markers: wgpu::RenderPipeline,
    lit: LitPipelines,
}

/// The same pipeline drawing only the outside of the faces, or both sides.
struct Sides {
    front: wgpu::RenderPipeline,
    both: wgpu::RenderPipeline,
}

impl Sides {
    fn pick(&self, flags: u32) -> &wgpu::RenderPipeline {
        if flags & FLAG_BOTH_SIDES != 0 {
            &self.both
        } else {
            &self.front
        }
    }
}

/// Size-dependent render targets, kept while the view size stays the same.
pub struct Targets {
    pub w: u32,
    pub h: u32,
    color: wgpu::Texture,
    color_view: wgpu::TextureView,
    depth_view: wgpu::TextureView,
    face_depth_view: wgpu::TextureView,
    lines: Option<wgpu::BindGroup>,
    readback: wgpu::Buffer,
    padded_row: u32,
}

pub const COLOR_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
pub const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
/// The faces' depth again as a colour target: OpenGL cannot load texels of a depth texture.
pub const FACE_DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::R32Float;
const NO_FACE: wgpu::Color = wgpu::Color::TRANSPARENT; // depth 0

impl Targets {
    pub fn new(device: &wgpu::Device, w: u32, h: u32) -> Self {
        let size = wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        };
        let texture = |format, usage| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: None,
                size,
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage,
                view_formats: &[],
                texture_binding_view_dimension: None,
            })
        };
        let color = texture(
            COLOR_FORMAT,
            wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        );
        let depth = texture(DEPTH_FORMAT, wgpu::TextureUsages::RENDER_ATTACHMENT);
        let face_depth = texture(
            FACE_DEPTH_FORMAT,
            wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
        );
        let padded_row = (w * 4).div_ceil(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT)
            * wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let readback = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: padded_row as u64 * h as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        Targets {
            w,
            h,
            color_view: color.create_view(&Default::default()),
            depth_view: depth.create_view(&Default::default()),
            face_depth_view: face_depth.create_view(&Default::default()),
            color,
            lines: None,
            readback,
            padded_row,
        }
    }
}

pub fn layout_entry(binding: u32, ty: wgpu::BindingType) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::VERTEX | wgpu::ShaderStages::FRAGMENT,
        ty,
        count: None,
    }
}

fn texture_type(sample_type: wgpu::TextureSampleType) -> wgpu::BindingType {
    wgpu::BindingType::Texture {
        sample_type,
        view_dimension: wgpu::TextureViewDimension::D2,
        multisampled: false,
    }
}

pub fn buffer_layout(
    stride: usize,
    step_mode: wgpu::VertexStepMode,
    attributes: &[wgpu::VertexAttribute],
) -> Option<wgpu::VertexBufferLayout<'_>> {
    Some(wgpu::VertexBufferLayout {
        array_stride: stride as u64,
        step_mode,
        attributes,
    })
}

/// What tells one pipeline from another.
pub struct Kind<'a> {
    pub layout: &'a wgpu::PipelineLayout,
    pub vs: &'a str,
    pub fs: &'a str,
    pub buffer: Option<wgpu::VertexBufferLayout<'a>>,
    pub topology: wgpu::PrimitiveTopology,
    pub cull: Option<wgpu::Face>,
    /// Comparison with the depth of the faces and whether to replace it.
    pub depth: Option<(wgpu::CompareFunction, bool)>,
    pub targets: &'a [Option<wgpu::ColorTargetState>],
}

pub fn create_pipeline(
    device: &wgpu::Device,
    shader: &wgpu::ShaderModule,
    kind: Kind,
) -> wgpu::RenderPipeline {
    let buffers: Vec<_> = kind.buffer.into_iter().map(Some).collect();
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: None,
        layout: Some(kind.layout),
        vertex: wgpu::VertexState {
            module: shader,
            entry_point: Some(kind.vs),
            compilation_options: Default::default(),
            buffers: &buffers,
        },
        primitive: wgpu::PrimitiveState {
            topology: kind.topology,
            cull_mode: kind.cull,
            ..Default::default()
        },
        depth_stencil: kind.depth.map(|(compare, write)| wgpu::DepthStencilState {
            format: DEPTH_FORMAT,
            depth_write_enabled: Some(write),
            depth_compare: Some(compare),
            stencil: wgpu::StencilState::default(),
            bias: wgpu::DepthBiasState::default(),
        }),
        multisample: wgpu::MultisampleState::default(),
        fragment: Some(wgpu::FragmentState {
            module: shader,
            entry_point: Some(kind.fs),
            compilation_options: Default::default(),
            targets: kind.targets,
        }),
        multiview_mask: None,
        cache: None,
    })
}

impl Gpu {
    pub fn new() -> Result<Self, String> {
        let instance =
            wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            force_fallback_adapter: false,
            compatible_surface: None,
            apply_limit_buckets: false,
        }))
        .map_err(|e| format!("no GPU adapter: {e}"))?;
        let info = adapter.get_info();
        let adapter_name = format!("{} ({:?}, {:?})", info.name, info.backend, info.device_type);
        let (device, queue) =
            pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default()))
                .map_err(|e| format!("cannot open GPU device: {e}"))?;

        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: None,
            source: wgpu::ShaderSource::Wgsl(include_str!("shader.wgsl").into()),
        });
        let uniform = wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Uniform,
            has_dynamic_offset: false,
            min_binding_size: None,
        };
        let texels = texture_type(wgpu::TextureSampleType::Uint);
        let depths = texture_type(wgpu::TextureSampleType::Float { filterable: false });
        let bind_layout = |entries: &[wgpu::BindGroupLayoutEntry]| {
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: None,
                entries,
            })
        };
        let scene_layout = bind_layout(&[
            layout_entry(0, uniform),
            layout_entry(1, texels),
            layout_entry(2, texels),
        ]);
        let line_layout = bind_layout(&[layout_entry(0, uniform), layout_entry(3, depths)]);
        let pipeline_layout = |layout: &wgpu::BindGroupLayout| {
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: None,
                bind_group_layouts: &[Some(layout)],
                immediate_size: 0,
            })
        };
        let scene_pl = pipeline_layout(&scene_layout);
        let line_pl = pipeline_layout(&line_layout);

        let face_depth = |write_mask| {
            Some(wgpu::ColorTargetState {
                format: FACE_DEPTH_FORMAT,
                blend: None,
                write_mask,
            })
        };
        let opaque_targets = [
            Some(COLOR_FORMAT.into()),
            face_depth(wgpu::ColorWrites::ALL),
        ];
        let floor_targets = [
            Some(COLOR_FORMAT.into()),
            face_depth(wgpu::ColorWrites::empty()),
        ];
        let glass_targets = [
            Some(wgpu::ColorTargetState {
                format: COLOR_FORMAT,
                blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                write_mask: wgpu::ColorWrites::COLOR,
            }),
            face_depth(wgpu::ColorWrites::empty()),
        ];
        let line_targets = [Some(COLOR_FORMAT.into())];

        let face_attributes =
            wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x2, 2 => Float32];
        let line_attributes = wgpu::vertex_attr_array![
            0 => Float32x3, 1 => Float32x3, 2 => Uint32, 3 => Uint32, 4 => Float32x3, 5 => Float32x3
        ];
        let marker_attributes = wgpu::vertex_attr_array![0 => Float32x3, 1 => Uint32, 2 => Uint32];

        let floor = create_pipeline(
            &device,
            &shader,
            Kind {
                layout: &scene_pl,
                vs: "floor_vs",
                fs: "floor_fs",
                buffer: None,
                topology: wgpu::PrimitiveTopology::TriangleList,
                cull: None,
                depth: Some((wgpu::CompareFunction::Always, false)),
                targets: &floor_targets,
            },
        );
        // the first face drawn keeps a pixel on equal depth, as in the Lua rasteriser
        let face_pipeline =
            |fs: &str, cull, write_depth, targets: &[Option<wgpu::ColorTargetState>]| {
                create_pipeline(
                    &device,
                    &shader,
                    Kind {
                        layout: &scene_pl,
                        vs: "face_vs",
                        fs,
                        buffer: buffer_layout(
                            TRIANGLE_BYTES / 3,
                            wgpu::VertexStepMode::Vertex,
                            &face_attributes,
                        ),
                        topology: wgpu::PrimitiveTopology::TriangleList,
                        cull,
                        depth: Some((wgpu::CompareFunction::Greater, write_depth)),
                        targets,
                    },
                )
            };
        let back = Some(wgpu::Face::Back);
        let faces = Sides {
            front: face_pipeline("face_fs", back, true, &opaque_targets),
            both: face_pipeline("face_fs", None, true, &opaque_targets),
        };
        let glass = Sides {
            front: face_pipeline("glass_fs", back, false, &glass_targets),
            both: face_pipeline("glass_fs", None, false, &glass_targets),
        };
        let overlay = |vs: &str, stride, attributes: &[wgpu::VertexAttribute], topology| {
            create_pipeline(
                &device,
                &shader,
                Kind {
                    layout: &line_pl,
                    vs,
                    fs: "line_fs",
                    buffer: buffer_layout(stride, wgpu::VertexStepMode::Instance, attributes),
                    topology,
                    cull: None,
                    depth: None,
                    targets: &line_targets,
                },
            )
        };
        let lines = overlay(
            "line_vs",
            LINE_BYTES,
            &line_attributes,
            wgpu::PrimitiveTopology::LineList,
        );
        let markers = overlay(
            "marker_vs",
            MARKER_BYTES,
            &marker_attributes,
            wgpu::PrimitiveTopology::TriangleList,
        );
        let lit = LitPipelines::new(&device, &shader);
        Ok(Gpu {
            device,
            queue,
            adapter_name,
            scene_layout,
            line_layout,
            floor,
            faces,
            glass,
            lines,
            markers,
            lit,
        })
    }

    /// The frame's uniforms with the depth range that holds the whole world from its camera.
    fn uniforms(&self, frame: &Frame, scene: &Scene) {
        let look_at = [16, 17, 18].map(|word| float_at(frame.uniforms, word).abs());
        let reach = scene.extent + look_at[0].max(look_at[1]).max(look_at[2]);
        let mut bytes = [0; crate::message::UNIFORM_BYTES];
        bytes.copy_from_slice(frame.uniforms);
        bytes[12..16].copy_from_slice(&(reach * 4.0).to_le_bytes());
        self.queue.write_buffer(&scene.uniforms, 0, &bytes);
    }

    /// Renders one frame and returns its tightly packed RGBA rows.
    pub fn render(
        &self,
        frame: &Frame,
        scene: &mut Scene,
        targets: &mut Targets,
    ) -> Result<Vec<u8>, String> {
        scene.set_highlight(&self.queue, &frame.highlight);
        self.uniforms(frame, scene);
        let color_view = &targets.color_view;
        let depth_view = &targets.depth_view;
        let face_depth_view = &targets.face_depth_view;
        let group = |layout, entries: &[wgpu::BindGroupEntry]| {
            self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: None,
                layout,
                entries,
            })
        };
        fn view(binding: u32, view: &wgpu::TextureView) -> wgpu::BindGroupEntry<'_> {
            wgpu::BindGroupEntry {
                binding,
                resource: wgpu::BindingResource::TextureView(view),
            }
        }
        let camera = wgpu::BindGroupEntry {
            binding: 0,
            resource: scene.uniforms.as_entire_binding(),
        };
        let scene_group = scene
            .bindings
            .get_or_insert_with(|| {
                let texture = scene.texture.create_view(&Default::default());
                let mask = scene.highlight.create_view(&Default::default());
                group(
                    &self.scene_layout,
                    &[camera.clone(), view(1, &texture), view(2, &mask)],
                )
            })
            .clone();
        let line_group = targets
            .lines
            .get_or_insert_with(|| group(&self.line_layout, &[camera, view(3, face_depth_view)]));

        let mut encoder = self.device.create_command_encoder(&Default::default());
        let alpha = frame.uniform(26) & (FLAG_CUTOUT | FLAG_BLEND);
        self.lit.prepare(&self.device, scene);
        self.lit
            .draw_shadows(&self.device, &mut encoder, scene, alpha);
        self.draw_faces(
            &mut encoder,
            frame,
            scene,
            &scene_group,
            color_view,
            face_depth_view,
            depth_view,
        );
        self.draw_lines(&mut encoder, frame, scene, line_group, color_view);
        encoder.copy_texture_to_buffer(
            targets.color.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &targets.readback,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(targets.padded_row),
                    rows_per_image: Some(targets.h),
                },
            },
            wgpu::Extent3d {
                width: targets.w,
                height: targets.h,
                depth_or_array_layers: 1,
            },
        );
        self.queue.submit([encoder.finish()]);
        self.read_pixels(targets)
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_faces(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        frame: &Frame,
        scene: &mut Scene,
        group: &wgpu::BindGroup,
        color: &wgpu::TextureView,
        face_depth: &wgpu::TextureView,
        depth: &wgpu::TextureView,
    ) {
        let background = frame.uniform(20);
        let channel = |shift: u32| ((background >> shift) & 255) as f64 / 255.0;
        let clear = wgpu::Color {
            r: channel(0),
            g: channel(8),
            b: channel(16),
            a: channel(24),
        };
        let flags = frame.uniform(26);
        let attachment = |view, color| {
            Some(wgpu::RenderPassColorAttachment {
                view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(color),
                    store: wgpu::StoreOp::Store,
                },
            })
        };
        let back = [12, 13, 14].map(|word| float_at(frame.uniforms, word));
        let order = (scene.lit.is_none()
            && flags & FLAG_BLEND != 0
            && scene.translucent
            && scene.triangle_count > 0)
            .then(|| {
                let order = scene.far_to_near(back);
                let bytes: Vec<u8> = order.iter().flat_map(|i| i.to_le_bytes()).collect();
                let buffer = scene.blend_indices.get_or_insert_with(|| {
                    self.device.create_buffer(&wgpu::BufferDescriptor {
                        label: Some("translucent triangle order"),
                        size: bytes.len() as u64,
                        usage: wgpu::BufferUsages::INDEX | wgpu::BufferUsages::COPY_DST,
                        mapped_at_creation: false,
                    })
                });
                self.queue.write_buffer(buffer, 0, &bytes);
                buffer.clone()
            });
        let runs = self.lit.sort(&self.device, &self.queue, scene, flags, back);
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: None,
            color_attachments: &[attachment(color, clear), attachment(face_depth, NO_FACE)],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: depth,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(0.0),
                    store: wgpu::StoreOp::Discard,
                }),
                stencil_ops: None,
            }),
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_bind_group(0, group, &[]);
        if flags & FLAG_FLOOR != 0 {
            pass.set_pipeline(&self.floor);
            pass.draw(0..3, 0..1);
        }
        let Some(triangles) = &scene.triangles else {
            return;
        };
        pass.set_vertex_buffer(0, triangles.slice(..));
        if scene.lit.is_some() {
            return self.lit.draw(&mut pass, scene, flags, &runs);
        }
        pass.set_pipeline(self.faces.pick(flags));
        pass.draw(0..scene.triangle_count * 3, 0..1);
        if let Some(order) = &order {
            pass.set_pipeline(self.glass.pick(flags));
            pass.set_index_buffer(order.slice(..), wgpu::IndexFormat::Uint32);
            pass.draw_indexed(0..scene.triangle_count * 3, 0, 0..1);
        }
    }

    /// Lines, markers over them, and the remaining lines over both.
    fn draw_lines(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        frame: &Frame,
        scene: &Scene,
        group: &wgpu::BindGroup,
        color: &wgpu::TextureView,
    ) {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: None,
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: color,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_bind_group(0, group, &[]);
        let mut draw = |pipeline,
                        buffer: &Option<wgpu::Buffer>,
                        vertices: u32,
                        instances: std::ops::Range<u32>| {
            let Some(buffer) = buffer.as_ref().filter(|_| !instances.is_empty()) else {
                return;
            };
            pass.set_pipeline(pipeline);
            pass.set_vertex_buffer(0, buffer.slice(..));
            pass.draw(0..vertices, instances);
        };
        let line_vertices = frame.uniform(27).clamp(1, 16) * 2;
        draw(
            &self.lines,
            &scene.lines,
            line_vertices,
            0..scene.lines_before_markers,
        );
        draw(
            &self.lines,
            &scene.tail,
            line_vertices,
            0..scene.tail_before_markers,
        );
        draw(&self.markers, &scene.markers, 6, 0..scene.marker_count);
        draw(
            &self.lines,
            &scene.lines,
            line_vertices,
            scene.lines_before_markers..scene.line_count,
        );
        draw(
            &self.lines,
            &scene.tail,
            line_vertices,
            scene.tail_before_markers..scene.tail_count,
        );
    }

    fn read_pixels(&self, targets: &mut Targets) -> Result<Vec<u8>, String> {
        // Cancel a pending map on timeout as well as releasing a successful one.
        let result = self.map_pixels(targets);
        targets.readback.unmap();
        result
    }

    fn map_pixels(&self, targets: &Targets) -> Result<Vec<u8>, String> {
        let slice = targets.readback.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |r| {
            let _ = tx.send(r);
        });
        self.device
            .poll(wgpu::PollType::Wait {
                submission_index: None,
                timeout: Some(std::time::Duration::from_secs(8)),
            })
            .map_err(|e| e.to_string())?;
        rx.recv_timeout(std::time::Duration::from_secs(1))
            .map_err(|e| e.to_string())?
            .map_err(|e| e.to_string())?;
        let row = (targets.w * 4) as usize;
        let mut pixels = Vec::with_capacity(row * targets.h as usize);
        {
            let mapped = slice.get_mapped_range().map_err(|e| e.to_string())?;
            if row == targets.padded_row as usize {
                pixels.extend_from_slice(&mapped);
            } else {
                for line in mapped.chunks(targets.padded_row as usize) {
                    pixels.extend_from_slice(&line[..row]);
                }
            }
        }
        Ok(pixels)
    }
}
