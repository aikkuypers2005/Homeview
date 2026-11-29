use bytemuck::{Pod, Zeroable};
use iced::advanced::Shell;
use iced::widget::shader::{self, wgpu, Viewport};
use iced::Rectangle;
use iced::{event, mouse, window};

use crate::compositor::{self, Slot};
use crate::motion::ambient::{self, RunningClock};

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

/// The glow behind the Home Screen. It follows the colours of the album art and redraws
/// itself a few times a second while it is on screen.
#[derive(Debug, Clone)]
pub struct HomePodAura {
    pub energy: f32,
    /// The colours to drift towards.
    pub palette: [[f32; 3]; 3],
    /// The doorbell is ringing: the glow turns towards its alert colours.
    pub alert: bool,
    pub reduce_motion: bool,
    /// Hold still (the screen is dimmed).
    pub paused: bool,
    /// Take on new colours at once instead of drifting to them.
    pub instant: bool,
}

/// Differences smaller than this count as arrived.
const SETTLED: f32 = 0.004;

/// What the glow remembers between frames.
#[derive(Debug, Default)]
pub struct AuraState {
    clock: RunningClock,
    /// The colours as drawn; `None` until the first frame.
    palette: Option<[[f32; 3]; 3]>,
    alert_mix: f32,
}

impl AuraState {
    /// Moves the drawn colours towards the wanted ones. True while they are still moving.
    fn ease(&mut self, wanted: &HomePodAura, elapsed: f32) -> bool {
        let alert_target = if wanted.alert { 1.0 } else { 0.0 };
        let Some(palette) = self.palette.as_mut().filter(|_| !wanted.instant) else {
            self.palette = Some(wanted.palette);
            self.alert_mix = alert_target;
            return false;
        };
        let mut moving = false;
        let share = (elapsed * 3.2).min(1.0);
        for (now, target) in palette
            .iter_mut()
            .flatten()
            .zip(wanted.palette.iter().flatten())
        {
            let delta = target - *now;
            if delta.abs() < SETTLED {
                *now = *target;
            } else {
                *now += delta * share;
                moving = true;
            }
        }
        let delta = alert_target - self.alert_mix;
        if delta.abs() < SETTLED {
            self.alert_mix = alert_target;
        } else {
            self.alert_mix += delta * (elapsed * 6.0).min(1.0);
            moving = true;
        }
        moving
    }
}

#[derive(Debug, Clone)]
pub struct AuraPrimitive {
    uniforms: AuraUniforms,
}

struct AuraPipeline {
    pipeline: wgpu::RenderPipeline,
    uniform_buf: wgpu::Buffer,
    bind_group: wgpu::BindGroup,
    /// This frame is drawn into a small picture and stretched, not straight onto the frame.
    drawn_small: bool,
}

/// Names the small picture the glow is drawn into.
const AURA_PICTURE: Slot = Slot(0xA0A0_0001);

impl<Message> shader::Program<Message> for HomePodAura {
    type State = AuraState;
    type Primitive = AuraPrimitive;

    fn update(
        &self,
        state: &mut Self::State,
        event: shader::Event,
        _bounds: Rectangle,
        _cursor: mouse::Cursor,
        shell: &mut Shell<'_, Message>,
    ) -> (event::Status, Option<Message>) {
        if let shader::Event::RedrawRequested(at) = event {
            let drifting = !self.reduce_motion && !self.paused;
            let elapsed = state.clock.step(drifting);
            let colours_moving = state.ease(self, elapsed);
            if drifting || colours_moving {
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
        let [ca, cb, cc] = state.palette.unwrap_or(self.palette);
        AuraPrimitive {
            uniforms: AuraUniforms {
                resolution: [bounds.width.max(1.0), bounds.height.max(1.0)],
                time: state.clock.seconds(),
                energy: self.energy,
                color_a: [ca[0], ca[1], ca[2], 1.0],
                color_b: [cb[0], cb[1], cb[2], 1.0],
                color_c: [cc[0], cc[2].max(0.15), cc[2], 1.0],
                alert_mix: state.alert_mix,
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
        bounds: &Rectangle,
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
                drawn_small: false,
            });
        }

        // The glow is all soft shapes, so it is drawn small and stretched: a fraction of
        // the work for the same picture.
        let small = compositor::prepare_stretched(
            device,
            queue,
            format,
            storage,
            bounds,
            viewport,
            AURA_PICTURE,
            ambient::aura_divisor(),
        );
        let phys = viewport.physical_size();
        let mut updated = self.uniforms;
        updated.resolution = match small {
            Some((width, height)) => [width as f32, height as f32],
            None => [phys.width.max(1) as f32, phys.height.max(1) as f32],
        };

        if let Some(pipe) = storage.get_mut::<AuraPipeline>() {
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
        // The glow never reads the frame, so it goes into the frame's open pass instead of
        // costing a pass of its own (and the toolkit's re-opened one after it).
        true
    }

    fn encode_before(&self, encoder: &mut wgpu::CommandEncoder, storage: &shader::Storage) {
        let Some(pipe) = storage.get::<AuraPipeline>() else {
            return;
        };
        if !pipe.drawn_small {
            return;
        }
        let _ = compositor::with_picture(storage, AURA_PICTURE, |picture| {
            // Counted for `--bench`; does nothing otherwise. One pass, one draw.
            iced_wgpu::bench::pass_named("glow small");
            iced_wgpu::bench::draw();
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("homeview_aura_small_pass"),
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
        let Some(pipe) = storage.get::<AuraPipeline>() else {
            return;
        };

        // The small picture was drawn in `encode_before` when it exists; stretch it.
        if pipe.drawn_small && compositor::with_picture(storage, AURA_PICTURE, |_| ()).is_some() {
            compositor::stretch(storage, render_pass, clip_bounds, AURA_PICTURE);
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
