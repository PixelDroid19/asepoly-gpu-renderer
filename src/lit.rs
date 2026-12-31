//! Drawing of worlds with light and material for every pixel: their shadow maps, then their faces.

use crate::gpu::{
    buffer_layout, create_pipeline, layout_entry, Kind, COLOR_FORMAT, DEPTH_FORMAT,
    FACE_DEPTH_FORMAT, FLAG_BLEND,
};
use crate::message::LIT_TRIANGLE_BYTES;
use crate::scene::{Run, Scene};

/// Draw from far to near without comparing depths, as the PlayStation did.
const FLAG_PAINTER: u32 = 256;
/// Farther than anything a light can reach.
const NOTHING: wgpu::Color = wgpu::Color {
    r: 1e30,
    g: 0.0,
    b: 0.0,
    a: 1.0,
};

pub struct LitPipelines {
    layout: wgpu::BindGroupLayout,
    shadow_layout: wgpu::BindGroupLayout,
    solid: wgpu::RenderPipeline,
    /// By the way a material blends: alpha, add, multiply, subtract.
    glass: [wgpu::RenderPipeline; 4],
    ordered: [wgpu::RenderPipeline; 4],
    shadow: wgpu::RenderPipeline,
}

fn blend_states() -> [wgpu::BlendState; 4] {
    let color = |src_factor, dst_factor, operation| wgpu::BlendState {
        color: wgpu::BlendComponent {
            src_factor,
            dst_factor,
            operation,
        },
        alpha: wgpu::BlendComponent::OVER,
    };
    use wgpu::{BlendFactor as F, BlendOperation as Op};
    [
        wgpu::BlendState::ALPHA_BLENDING,
        color(F::SrcAlpha, F::One, Op::Add),
        color(F::Dst, F::Zero, Op::Add),
        color(F::SrcAlpha, F::One, Op::ReverseSubtract),
    ]
}

impl LitPipelines {
    pub fn new(device: &wgpu::Device, shader: &wgpu::ShaderModule) -> Self {
        let uniform = wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Uniform,
            has_dynamic_offset: false,
            min_binding_size: None,
        };
        let texture = |sample_type, view_dimension| wgpu::BindingType::Texture {
            sample_type,
            view_dimension,
            multisampled: false,
        };
        let texels = texture(
            wgpu::TextureSampleType::Uint,
            wgpu::TextureViewDimension::D2,
        );
        let maps = texture(
            wgpu::TextureSampleType::Float { filterable: false },
            wgpu::TextureViewDimension::D2Array,
        );
        let bind_layout = |entries: &[wgpu::BindGroupLayoutEntry]| {
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: None,
                entries,
            })
        };
        let layout = bind_layout(&[
            layout_entry(0, uniform),
            layout_entry(1, texels),
            layout_entry(2, texels),
            layout_entry(4, uniform),
            layout_entry(5, maps),
        ]);
        let shadow_layout = bind_layout(&[
            layout_entry(0, uniform),
            layout_entry(1, texels),
            layout_entry(4, uniform),
        ]);
        let pipeline_layout = |layout: &wgpu::BindGroupLayout| {
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: None,
                bind_group_layouts: &[Some(layout)],
                immediate_size: 0,
            })
        };
        let (faces, shadows) = (pipeline_layout(&layout), pipeline_layout(&shadow_layout));
        let attributes = wgpu::vertex_attr_array![
            0 => Float32x3, 1 => Float32x2, 2 => Float32x3, 3 => Unorm8x4, 4 => Uint32
        ];
        let pipeline = |layout: &wgpu::PipelineLayout,
                        vs: &str,
                        fs: &str,
                        depth,
                        targets: &[Option<wgpu::ColorTargetState>]| {
            create_pipeline(
                device,
                shader,
                Kind {
                    layout,
                    vs,
                    fs,
                    buffer: buffer_layout(
                        LIT_TRIANGLE_BYTES / 3,
                        wgpu::VertexStepMode::Vertex,
                        &attributes,
                    ),
                    topology: wgpu::PrimitiveTopology::TriangleList,
                    cull: None, // each material says whether its back shows
                    depth: Some(depth),
                    targets,
                },
            )
        };
        let colors = |blend, write_mask| {
            Some(wgpu::ColorTargetState {
                format: COLOR_FORMAT,
                blend,
                write_mask,
            })
        };
        let face_depth = |write_mask| {
            Some(wgpu::ColorTargetState {
                format: FACE_DEPTH_FORMAT,
                blend: None,
                write_mask,
            })
        };
        let greater = wgpu::CompareFunction::Greater;
        let glass = blend_states().map(|blend| {
            pipeline(
                &faces,
                "lit_vs",
                "lit_glass_fs",
                (greater, false),
                &[
                    colors(Some(blend), wgpu::ColorWrites::COLOR),
                    face_depth(wgpu::ColorWrites::empty()),
                ],
            )
        });
        let ordered = blend_states().map(|blend| {
            pipeline(
                &faces,
                "lit_vs",
                "lit_ordered_fs",
                (wgpu::CompareFunction::Always, false),
                &[
                    colors(Some(blend), wgpu::ColorWrites::ALL),
                    face_depth(wgpu::ColorWrites::ALL),
                ],
            )
        });
        LitPipelines {
            solid: pipeline(
                &faces,
                "lit_vs",
                "lit_fs",
                (greater, true),
                &[
                    colors(None, wgpu::ColorWrites::ALL),
                    face_depth(wgpu::ColorWrites::ALL),
                ],
            ),
            shadow: pipeline(
                &shadows,
                "shadow_vs",
                "shadow_fs",
                (wgpu::CompareFunction::Less, true),
                &[Some(wgpu::TextureFormat::R32Float.into())],
            ),
            glass,
            ordered,
            layout,
            shadow_layout,
        }
    }

    /// The bindings of a lit scene, made again after its texture or its maps change.
    pub fn prepare(&self, device: &wgpu::Device, scene: &mut Scene) {
        let Some(lit) = scene.lit.as_mut().filter(|lit| lit.bindings.is_none()) else {
            return;
        };
        let view = |texture: &wgpu::Texture| texture.create_view(&Default::default());
        let (texture, mask) = (view(&scene.texture), view(&scene.highlight));
        let maps = lit.maps.create_view(&wgpu::TextureViewDescriptor {
            dimension: Some(wgpu::TextureViewDimension::D2Array),
            ..Default::default()
        });
        let entry = |binding, resource| wgpu::BindGroupEntry { binding, resource };
        lit.bindings = Some(device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &self.layout,
            entries: &[
                entry(0, scene.uniforms.as_entire_binding()),
                entry(1, wgpu::BindingResource::TextureView(&texture)),
                entry(2, wgpu::BindingResource::TextureView(&mask)),
                entry(4, lit.uniforms.as_entire_binding()),
                entry(5, wgpu::BindingResource::TextureView(&maps)),
            ],
        }));
    }

    /// Draws the shadow maps again if the world, or the holes of its texture, have changed.
    pub fn draw_shadows(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        scene: &mut Scene,
        alpha: u32,
    ) {
        let Some(lit) = scene.lit.as_mut().filter(|lit| lit.drawn != Some(alpha)) else {
            return;
        };
        lit.drawn = Some(alpha);
        let texture = scene.texture.create_view(&Default::default());
        let entry = |binding, resource| wgpu::BindGroupEntry { binding, resource };
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &self.shadow_layout,
            entries: &[
                entry(0, scene.uniforms.as_entire_binding()),
                entry(1, wgpu::BindingResource::TextureView(&texture)),
                entry(4, lit.uniforms.as_entire_binding()),
            ],
        });
        for (index, map) in (0u32..).zip(&lit.map_views) {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("shadow map"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: map,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(NOTHING),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &lit.depth,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(1.0),
                        store: wgpu::StoreOp::Discard,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            if let Some(triangles) = &scene.triangles {
                pass.set_pipeline(&self.shadow);
                pass.set_bind_group(0, &group, &[]);
                pass.set_vertex_buffer(0, triangles.slice(..));
                pass.draw(0..scene.triangle_count * 3, index..index + 1);
            }
        }
    }

    /// The triangles to blend, from far to near, uploaded and in runs. In painter's order it is all of them.
    pub fn sort(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        scene: &mut Scene,
        flags: u32,
        back: [f32; 3],
    ) -> Vec<Run> {
        if scene.lit.is_none() || scene.triangle_count == 0 {
            return Vec::new();
        }
        let all = flags & FLAG_PAINTER != 0 || flags & FLAG_BLEND != 0 && scene.translucent;
        let (indices, runs) = scene.runs(back, all);
        if runs.is_empty() {
            return runs;
        }
        let bytes: Vec<u8> = indices.iter().flat_map(|i| i.to_le_bytes()).collect();
        let size = u64::from(scene.triangle_count) * 12;
        let buffer = scene.blend_indices.get_or_insert_with(|| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("blended triangle order"),
                size,
                usage: wgpu::BufferUsages::INDEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        });
        queue.write_buffer(buffer, 0, &bytes);
        runs
    }

    /// The faces of a lit scene, whose vertices are already set.
    pub fn draw(&self, pass: &mut wgpu::RenderPass, scene: &Scene, flags: u32, runs: &[Run]) {
        let Some(bindings) = scene.lit.as_ref().and_then(|lit| lit.bindings.as_ref()) else {
            return;
        };
        pass.set_bind_group(0, bindings, &[]);
        let ordered = flags & FLAG_PAINTER != 0;
        if !ordered {
            pass.set_pipeline(&self.solid);
            pass.draw(0..scene.triangle_count * 3, 0..1);
        }
        let Some(order) = scene.blend_indices.as_ref().filter(|_| !runs.is_empty()) else {
            return;
        };
        pass.set_index_buffer(order.slice(..), wgpu::IndexFormat::Uint32);
        let pipelines = if ordered { &self.ordered } else { &self.glass };
        for run in runs {
            pass.set_pipeline(&pipelines[usize::from(run.blend.clamp(1, 4)) - 1]);
            pass.draw_indexed(run.indices.clone(), 0, 0..1);
        }
    }
}
