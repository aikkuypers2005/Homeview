use bytemuck::{Pod, Zeroable};
use homeview_core::weather::WeatherCondition;
use iced::advanced::Shell;
use iced::widget::shader::{self, wgpu, Viewport};
use iced::Rectangle;
use iced::{event, mouse, window};

use crate::compositor::{self, Slot};
use crate::motion::ambient::{self, RunningClock};

#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
pub struct WeatherSkyUniforms {
    pub resolution: [f32; 2],
    pub time: f32,
    pub is_day: f32,
    pub cloud_cover: f32,
    pub precip_intensity: f32,
    pub is_snow: f32,
    pub is_storm: f32,
    pub reduce_motion: f32,
    pub _pad: [f32; 3],
}

/// The moving sky behind the Weather screen. It redraws itself a few times a second while
/// it is on screen.
#[derive(Debug, Clone, Copy)]
pub struct AppleWeatherSky {
    pub condition: WeatherCondition,
    pub is_day: bool,
    pub reduce_motion: bool,
}

#[derive(Debug, Clone, Copy)]
pub struct WeatherSkyPrimitive {
    uniforms: WeatherSkyUniforms,
}

struct WeatherSkyPipeline {
    pipeline: wgpu::RenderPipeline,
    uniform_buf: wgpu::Buffer,
    bind_group: wgpu::BindGroup,
    /// This frame is drawn into a small picture and stretched, not straight onto the frame.
    drawn_small: bool,
}

/// Names the small picture the sky is drawn into.
const SKY_PICTURE: Slot = Slot(0xA0A0_0002);

impl<Message> shader::Program<Message> for AppleWeatherSky {
    type State = RunningClock;
    type Primitive = WeatherSkyPrimitive;

    fn update(
        &self,
        state: &mut Self::State,
        event: shader::Event,
        _bounds: Rectangle,
        _cursor: mouse::Cursor,
        shell: &mut Shell<'_, Message>,
    ) -> (event::Status, Option<Message>) {
        if let shader::Event::RedrawRequested(at) = event {
            state.step(!self.reduce_motion);
            if !self.reduce_motion {
                shell.request_redraw(window::RedrawRequest::At(at + ambient::tick()));
            }
        }
        (event::Status::Ignored, None)
    }

    fn draw(
        &self,
        state: &Self::State,
        _cursor: mouse::Cursor,
        bounds: Rectangle,
    ) -> Self::Primitive {
        WeatherSkyPrimitive {
            uniforms: WeatherSkyUniforms {
                resolution: [bounds.width.max(1.0), bounds.height.max(1.0)],
                time: state.seconds(),
                is_day: if self.is_day { 1.0 } else { 0.0 },
                cloud_cover: self.condition.cloud_cover(),
                precip_intensity: self.condition.precip_intensity(),
                is_snow: if self.condition == WeatherCondition::Snow {
                    1.0
                } else {
                    0.0
                },
                is_storm: if self.condition.is_stormy() { 1.0 } else { 0.0 },
                reduce_motion: if self.reduce_motion { 1.0 } else { 0.0 },
                _pad: [0.0; 3],
            },
        }
    }
}

impl shader::Primitive for WeatherSkyPrimitive {
    fn prepare(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        format: wgpu::TextureFormat,
        storage: &mut shader::Storage,
        bounds: &Rectangle,
        viewport: &Viewport,
    ) {
        if !storage.has::<WeatherSkyPipeline>() {
            let shader_module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("homeview_apple_weather_sky_shader"),
                source: wgpu::ShaderSource::Wgsl(
                    include_str!("../shaders/apple_weather_sky.wgsl").into(),
                ),
            });

            let uniform_buf = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("homeview_weather_sky_uniform_buf"),
                size: std::mem::size_of::<WeatherSkyUniforms>() as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });

            let bind_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("homeview_weather_sky_bind_layout"),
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
                label: Some("homeview_weather_sky_bind_group"),
                layout: &bind_layout,
                entries: &[wgpu::BindGroupEntry {
                    binding: 0,
                    resource: uniform_buf.as_entire_binding(),
                }],
            });

            let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("homeview_weather_sky_pipeline_layout"),
                bind_group_layouts: &[&bind_layout],
                push_constant_ranges: &[],
            });

            let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("homeview_weather_sky_render_pipeline"),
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

            storage.store(WeatherSkyPipeline {
                pipeline,
                uniform_buf,
                bind_group,
                drawn_small: false,
            });
        }

        // At the lower graphics levels the sky is drawn small and stretched: clouds and
        // haze lose little, and the graphics chip has a fraction of the work.
        let small = compositor::prepare_stretched(
            device,
            queue,
            format,
            storage,
            bounds,
            viewport,
            SKY_PICTURE,
            ambient::sky_divisor(),
        );
        let phys = viewport.physical_size();
        let mut updated = self.uniforms;
        updated.resolution = match small {
            Some((width, height)) => [width as f32, height as f32],
            None => [phys.width.max(1) as f32, phys.height.max(1) as f32],
        };

        if let Some(pipe) = storage.get_mut::<WeatherSkyPipeline>() {
            pipe.drawn_small = small.is_some();
            iced_wgpu::bench::upload(); // Counted for `--bench`; does nothing otherwise.
            queue.write_buffer(&pipe.uniform_buf, 0, bytemuck::bytes_of(&updated));
        }
    }

    fn render(
        &self,
        _encoder: &mut wgpu::CommandEncoder,
        _storage: &shader::Storage,
        _target: &wgpu::TextureView,
        _clip_bounds: &Rectangle<u32>,
    ) {
        // Drawn by `encode_before` (the small picture) and `draw` (onto the frame).
    }

    fn draws_in_pass(&self) -> bool {
        // The sky never reads the frame, so it goes into the frame's open pass instead of
        // costing a pass of its own (and the toolkit's re-opened one after it).
        true
    }

    fn encode_before(&self, encoder: &mut wgpu::CommandEncoder, storage: &shader::Storage) {
        let Some(pipe) = storage.get::<WeatherSkyPipeline>() else {
            return;
        };
        if !pipe.drawn_small {
            return;
        }
        let _ = compositor::with_picture(storage, SKY_PICTURE, |picture| {
            // Counted for `--bench`; does nothing otherwise. One pass, one draw.
            iced_wgpu::bench::pass_named("sky small");
            iced_wgpu::bench::draw();
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("homeview_weather_sky_small_pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: picture,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
            });
            pass.set_pipeline(&pipe.pipeline);
            pass.set_bind_group(0, &pipe.bind_group, &[]);
            pass.draw(0..3, 0..1);
        });
    }

    fn draw<'a>(
        &self,
        storage: &'a shader::Storage,
        render_pass: &mut wgpu::RenderPass<'a>,
        clip_bounds: &Rectangle<u32>,
    ) {
        let Some(pipe) = storage.get::<WeatherSkyPipeline>() else {
            return;
        };

        // The small picture was drawn in `encode_before` when it exists; stretch it.
        if pipe.drawn_small && compositor::with_picture(storage, SKY_PICTURE, |_| ()).is_some() {
            compositor::stretch(storage, render_pass, clip_bounds, SKY_PICTURE);
            return;
        }

        if clip_bounds.width > 0 && clip_bounds.height > 0 {
            // Counted for `--bench`; does nothing otherwise.
            iced_wgpu::bench::draw();
            render_pass.set_scissor_rect(
                clip_bounds.x,
                clip_bounds.y,
                clip_bounds.width,
                clip_bounds.height,
            );
            render_pass.set_pipeline(&pipe.pipeline);
            render_pass.set_bind_group(0, &pipe.bind_group, &[]);
            render_pass.draw(0..3, 0..1);
        }
    }
}
