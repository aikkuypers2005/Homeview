use bytemuck::{Pod, Zeroable};
use iced::mouse;
use iced::widget::shader::{self, wgpu, Viewport};
use iced::Rectangle;

#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
pub struct AuraUniforms {
    pub resolution: [f32; 2],
    pub time: f32,
    pub energy: f32,
    pub color_a: [f32; 4],
    pub color_b: [f32; 4],
    pub color_c: [f32; 4],
    pub alert_mix: f32,
    pub reduce_motion: f32,
    pub _pad: [f32; 2],
}

#[derive(Debug, Clone)]
pub struct HomePodAura {
    pub time: f32,
    pub energy: f32,
    pub palette: [[f32; 3]; 3],
    pub alert_mix: f32,
    pub reduce_motion: bool,
}

#[derive(Debug, Clone)]
pub struct AuraPrimitive {
    uniforms: AuraUniforms,
}

struct AuraPipeline {
    pipeline: wgpu::RenderPipeline,
    uniform_buf: wgpu::Buffer,
    bind_group: wgpu::BindGroup,
}

impl<Message> shader::Program<Message> for HomePodAura {
    type State = ();
    type Primitive = AuraPrimitive;

    fn draw(
        &self,
        _state: &Self::State,
        _cursor: mouse::Cursor,
        bounds: Rectangle,
    ) -> Self::Primitive {
        let [ca, cb, cc] = self.palette;
        AuraPrimitive {
            uniforms: AuraUniforms {
                resolution: [bounds.width.max(1.0), bounds.height.max(1.0)],
                time: self.time,
                energy: self.energy,
                color_a: [ca[0], ca[1], ca[2], 1.0],
                color_b: [cb[0], cb[1], cb[2], 1.0],
                color_c: [cc[0], cc[2].max(0.15), cc[2], 1.0],
                alert_mix: self.alert_mix,
                reduce_motion: if self.reduce_motion { 1.0 } else { 0.0 },
                _pad: [0.0; 2],
            },
        }
    }
}

impl shader::Primitive for AuraPrimitive {
    fn prepare(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        format: wgpu::TextureFormat,
        storage: &mut shader::Storage,
        _bounds: &Rectangle,
        viewport: &Viewport,
    ) {
        if !storage.has::<AuraPipeline>() {
            let shader_module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("homeview_homepod_aura_shader"),
                source: wgpu::ShaderSource::Wgsl(
                    include_str!("../shaders/homepod_aura.wgsl").into(),
                ),
            });

            let uniform_buf = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("homeview_aura_uniform_buffer"),
                size: std::mem::size_of::<AuraUniforms>() as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });

            let bind_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("homeview_aura_bind_layout"),
                entries: &[wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT | wgpu::ShaderStages::VERTEX,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                }],
            });

            let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("homeview_aura_bind_group"),
                layout: &bind_layout,
                entries: &[wgpu::BindGroupEntry {
                    binding: 0,
                    resource: uniform_buf.as_entire_binding(),
                }],
            });

            let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("homeview_aura_pipeline_layout"),
                bind_group_layouts: &[&bind_layout],
                push_constant_ranges: &[],
            });

            let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("homeview_aura_render_pipeline"),
                layout: Some(&pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &shader_module,
                    entry_point: "vs_main",
                    buffers: &[],
                },
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &shader_module,
                    entry_point: "fs_main",
                    targets: &[Some(wgpu::ColorTargetState {
                        format,
                        blend: Some(wgpu::BlendState::REPLACE),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview: None,
            });

            storage.store(AuraPipeline {
                pipeline,
                uniform_buf,
                bind_group,
            });
        }

        let phys = viewport.physical_size();
        let mut updated = self.uniforms;
        updated.resolution = [phys.width.max(1) as f32, phys.height.max(1) as f32];

        if let Some(pipe) = storage.get_mut::<AuraPipeline>() {
            queue.write_buffer(&pipe.uniform_buf, 0, bytemuck::bytes_of(&updated));
        }
    }

    fn render(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        storage: &shader::Storage,
        target: &wgpu::TextureView,
        clip_bounds: &Rectangle<u32>,
    ) {
        let Some(pipe) = storage.get::<AuraPipeline>() else {
            return;
        };

        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("homeview_aura_pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
        });

        if clip_bounds.width > 0 && clip_bounds.height > 0 {
            pass.set_scissor_rect(
                clip_bounds.x,
                clip_bounds.y,
                clip_bounds.width,
                clip_bounds.height,
            );
            pass.set_pipeline(&pipe.pipeline);
            pass.set_bind_group(0, &pipe.bind_group, &[]);
            pass.draw(0..3, 0..1);
        }
    }
}
