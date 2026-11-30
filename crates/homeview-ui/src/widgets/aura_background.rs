use bytemuck::{Pod, Zeroable};
use iced::advanced::Shell;
use iced::widget::shader::{self, wgpu, Viewport};
use iced::Rectangle;
use iced::{event, mouse, window};

use crate::compositor::{self, Slot};
use crate::motion::ambient::{self, RunningClock};
use crate::widgets::weather_sky;

#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
pub struct AuraUniforms {
    /// `(px, drift_a, drift_b, alert_weight)`
    pub params: [f32; 4],
}

fn build_uniforms(height: f32, time: f32, alert_mix: f32, reduce_motion: bool) -> AuraUniforms {
    let px = 1.5 / height.max(600.0);
    let anim = if reduce_motion { 0.0 } else { 1.0 };
    let motion = anim * 0.014;
    let drift_a = (time * 0.35).sin() * motion;
    let drift_b = (time * 0.28 + 1.2).cos() * motion;
    let alert_weight = if alert_mix > 0.001 {
        let pulse = 0.75 + 0.25 * (time * 4.8 * anim).sin();
        pulse * alert_mix * 0.75
    } else {
        0.0
    };
    AuraUniforms {
        params: [px, drift_a, drift_b, alert_weight],
    }
}

/// The glow behind the Home Screen. It follows the colours of the album art and redraws
/// itself a few times a second while it is on screen.
#[derive(Debug, Clone)]
pub struct HomePodAura {
    /// Kept on the widget struct for callers; the wave shader does not read it.
    #[allow(dead_code)]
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

#[derive(Debug, Clone, Copy)]
pub struct AuraPrimitive {
    time: f32,
    alert_mix: f32,
    reduce_motion: bool,
}

struct AuraPipeline {
    normal: wgpu::RenderPipeline,
    alert: wgpu::RenderPipeline,
    uniform_buf: wgpu::Buffer,
    bind_group: wgpu::BindGroup,
    last_uniforms: Option<Vec<u8>>,
    alert_active: bool,
    /// This frame is drawn into a small picture and stretched, not straight onto the frame.
    drawn_small: bool,
}

impl AuraPipeline {
    fn current_pipeline(&self) -> &wgpu::RenderPipeline {
        if self.alert_active {
            &self.alert
        } else {
            &self.normal
        }
    }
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
        _bounds: Rectangle,
    ) -> Self::Primitive {
        AuraPrimitive {
            time: state.clock.seconds(),
            alert_mix: state.alert_mix,
            reduce_motion: self.reduce_motion,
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

            let build = |label: &str, entry: &str| {
                device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                    label: Some(label),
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
                        entry_point: entry,
                        targets: &[Some(wgpu::ColorTargetState {
                            format,
                            blend: None,
                            write_mask: wgpu::ColorWrites::ALL,
                        })],
                    }),
                    multiview: None,
                })
            };

            storage.store(AuraPipeline {
                normal: build("homeview_aura_render_pipeline", "fs_normal"),
                alert: build("homeview_aura_alert_pipeline", "fs_alert"),
                uniform_buf,
                bind_group,
                last_uniforms: None,
                alert_active: false,
                drawn_small: false,
            });
        }

        // Warm the weather sky pipelines and small sky target once on Home's first frame so
        // the owner's first tap on Weather never stalls compiling sky shaders.
        weather_sky::warm(device, queue, format, storage, bounds, viewport);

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
        let height = match small {
            Some((_, height)) => height as f32,
            None => phys.height.max(1) as f32,
        };
        let updated = build_uniforms(height, self.time, self.alert_mix, self.reduce_motion);

        if let Some(pipe) = storage.get_mut::<AuraPipeline>() {
            pipe.drawn_small = small.is_some();
            pipe.alert_active = self.alert_mix > 0.001;
            let bytes = bytemuck::bytes_of(&updated);
            if pipe.last_uniforms.as_ref().map(Vec::as_slice) != Some(bytes) {
                iced_wgpu::bench::upload(); // Counted for `--bench`; does nothing otherwise.
                queue.write_buffer(&pipe.uniform_buf, 0, bytes);
                pipe.last_uniforms = Some(bytes.to_vec());
            }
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
            pass.set_pipeline(pipe.current_pipeline());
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
            render_pass.set_pipeline(pipe.current_pipeline());
            render_pass.set_bind_group(0, &pipe.bind_group, &[]);
            render_pass.draw(0..3, 0..1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::build_uniforms;

    #[test]
    fn reduce_motion_freezes_aura_drift_and_doorbell_pulse() {
        let u = build_uniforms(1200.0, 7.5, 0.8, true);
        assert!((u.params[0] - 1.5 / 1200.0).abs() < 1e-6);
        assert_eq!(u.params[1], 0.0);
        assert_eq!(u.params[2], 0.0);
        assert!((u.params[3] - 0.75 * 0.8 * 0.75).abs() < 1e-6);
    }

    #[test]
    fn small_heights_clamp_edge_smoothing_and_calm_state_zeroes_alert() {
        let u = build_uniforms(300.0, 2.0, 0.0005, false);
        assert!((u.params[0] - 1.5 / 600.0).abs() < 1e-6);
        assert_ne!(u.params[1], 0.0);
        assert_ne!(u.params[2], 0.0);
        assert_eq!(u.params[3], 0.0);
    }
}
