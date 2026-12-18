//! Thin single-pipeline `wgpu` renderer (`OverlayRenderer`) for `paperpulp-core`.
//!
//! Drop into any existing `wgpu` render pass without giving up your event loop or surface.

use bytemuck::{Pod, Zeroable};
use paperpulp_core::{DrawList, Vertex};

#[repr(C)]
#[derive(Copy, Clone, Pod, Zeroable)]
struct Uniforms {
    viewport: [f32; 2],
    _pad: [f32; 2],
}

const SHADER: &str = r#"
struct Uniforms {
    viewport: vec2<f32>,
    _pad: vec2<f32>,
};
@group(0) @binding(0) var<uniform> u: Uniforms;

struct VsIn {
    @location(0) pos: vec2<f32>,
    @location(1) color: vec4<f32>,
};

struct VsOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) color: vec4<f32>,
};

@vertex
fn vs_main(v: VsIn) -> VsOut {
    let ndc_x = (v.pos.x / max(u.viewport.x, 1.0)) * 2.0 - 1.0;
    let ndc_y = 1.0 - (v.pos.y / max(u.viewport.y, 1.0)) * 2.0;
    var out: VsOut;
    out.clip = vec4<f32>(ndc_x, ndc_y, 0.0, 1.0);
    out.color = v.color;
    return out;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    return in.color;
}
"#;

/// Reusable GPU pipeline & dynamic vertex/index buffers for rendering a `DrawList`.
pub struct OverlayRenderer {
    pipeline: wgpu::RenderPipeline,
    uniform_buf: wgpu::Buffer,
    bind_group: wgpu::BindGroup,
    vbuf: Option<wgpu::Buffer>,
    vbuf_cap: usize,
    ibuf: Option<wgpu::Buffer>,
    ibuf_cap: usize,
}

impl OverlayRenderer {
    pub fn new(device: &wgpu::Device, target_format: wgpu::TextureFormat, sample_count: u32) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("paperpulp_shader"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });

        let uniform_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("paperpulp_uniforms"),
            size: std::mem::size_of::<Uniforms>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("paperpulp_bgl"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });

        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("paperpulp_bg"),
            layout: &bgl,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: uniform_buf.as_entire_binding(),
            }],
        });

        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("paperpulp_pipeline_layout"),
            bind_group_layouts: &[Some(&bgl)],
            immediate_size: 0,
        });

        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("paperpulp_pipeline"),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<Vertex>() as u64,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &[
                        wgpu::VertexAttribute {
                            format: wgpu::VertexFormat::Float32x2,
                            offset: 0,
                            shader_location: 0,
                        },
                        wgpu::VertexAttribute {
                            format: wgpu::VertexFormat::Float32x4,
                            offset: 8,
                            shader_location: 1,
                        },
                    ],
                })],
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: target_format,
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                ..Default::default()
            },
            depth_stencil: None,
            multisample: wgpu::MultisampleState {
                count: sample_count.max(1),
                ..Default::default()
            },
            multiview_mask: None,
            cache: None,
        });

        Self {
            pipeline,
            uniform_buf,
            bind_group,
            vbuf: None,
            vbuf_cap: 0,
            ibuf: None,
            ibuf_cap: 0,
        }
    }

    /// Uploads a frame's triangles (reusing GPU buffers) and records scissor-clipped draw calls.
    pub fn render<'a>(
        &'a mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        pass: &mut wgpu::RenderPass<'a>,
        list: &DrawList,
        phys_w: u32,
        phys_h: u32,
        scale_factor: f32,
    ) {
        if list.vertices.is_empty() || list.indices.is_empty() || phys_w == 0 || phys_h == 0 {
            return;
        }

        let u = Uniforms { viewport: [list.size.x, list.size.y], _pad: [0.0; 2] };
        queue.write_buffer(&self.uniform_buf, 0, bytemuck::bytes_of(&u));

        let vbytes = bytemuck::cast_slice(&list.vertices);
        if self.vbuf_cap < vbytes.len() {
            let cap = vbytes.len().next_power_of_two().max(4096);
            self.vbuf = Some(device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("paperpulp_vbuf"),
                size: cap as u64,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }));
            self.vbuf_cap = cap;
        }
        let ibytes = bytemuck::cast_slice(&list.indices);
        if self.ibuf_cap < ibytes.len() {
            let cap = ibytes.len().next_power_of_two().max(4096);
            self.ibuf = Some(device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("paperpulp_ibuf"),
                size: cap as u64,
                usage: wgpu::BufferUsages::INDEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }));
            self.ibuf_cap = cap;
        }

        let vbuf = self.vbuf.as_ref().unwrap();
        let ibuf = self.ibuf.as_ref().unwrap();
        queue.write_buffer(vbuf, 0, vbytes);
        queue.write_buffer(ibuf, 0, ibytes);

        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.bind_group, &[]);
        pass.set_vertex_buffer(0, vbuf.slice(..vbytes.len() as u64));
        pass.set_index_buffer(ibuf.slice(..ibytes.len() as u64), wgpu::IndexFormat::Uint32);

        for batch in &list.batches {
            if batch.index_count == 0 {
                continue;
            }
            if let Some(clip) = batch.clip {
                let x = (clip.x * scale_factor).floor().clamp(0.0, phys_w as f32) as u32;
                let y = (clip.y * scale_factor).floor().clamp(0.0, phys_h as f32) as u32;
                let r = (clip.right() * scale_factor).ceil().clamp(0.0, phys_w as f32) as u32;
                let b = (clip.bottom() * scale_factor).ceil().clamp(0.0, phys_h as f32) as u32;
                if r <= x || b <= y {
                    continue;
                }
                pass.set_scissor_rect(x, y, r - x, b - y);
            } else {
                pass.set_scissor_rect(0, 0, phys_w, phys_h);
            }
            pass.draw_indexed(batch.index_start..(batch.index_start + batch.index_count), 0, 0..1);
        }
    }
}
