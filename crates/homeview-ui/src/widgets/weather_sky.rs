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
    /// `(width, height, aspect, animated time t)`
    pub frame: [f32; 4],
    /// `(is_day, cloud_cover, precip_intensity, is_snow)`
    pub state: [f32; 4],
    /// `(storm_mix, sun_clear, moon_clear, cloud threshold)`
    pub sky: [f32; 4],
    /// `(cloud_scroll_1, cloud_scroll_2, star_cover_mask, precomputed storm_flash)`
    pub anim: [f32; 4],
    /// Pre-blended cloud lit colour in `.rgb`.
    pub cloud_lit: [f32; 4],
    /// Pre-blended cloud base colour in `.rgb`.
    pub cloud_base: [f32; 4],
}

fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn mix3(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
    ]
}

/// Which specialised fragment shader entry point a weather sky needs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SkyMode {
    DayClear,
    DayClouds,
    NightClear,
    NightClouds,
    Full,
}

fn choose_sky_mode(
    is_day: bool,
    cloud_cover: f32,
    precip_intensity: f32,
    is_storm: bool,
) -> SkyMode {
    if precip_intensity > 0.05 || is_storm {
        SkyMode::Full
    } else if is_day {
        if cloud_cover > 0.04 {
            SkyMode::DayClouds
        } else {
            SkyMode::DayClear
        }
    } else if cloud_cover > 0.04 {
        SkyMode::NightClouds
    } else {
        SkyMode::NightClear
    }
}

/// Splits `clip` at the `uv.y = 0.80` cloud cutoff of a target `target_height` pixels tall:
/// every pixel in the bottom band has `uv.y >= 0.80` (where cloud `vertical_mask == 0`), so it
/// can run the lightweight clear shader with zero `fbm` register pressure.
fn split_cloud_band(
    clip: Rectangle<u32>,
    target_height: u32,
) -> (Option<Rectangle<u32>>, Option<Rectangle<u32>>) {
    if clip.width == 0 || clip.height == 0 {
        return (None, None);
    }
    let split_y = ((target_height as f32) * 0.80).ceil() as u32;
    let y0 = clip.y;
    let y1 = clip.y + clip.height;
    let top_y1 = y1.min(split_y);
    let bot_y0 = y0.max(split_y);
    let top = (top_y1 > y0).then(|| Rectangle {
        x: clip.x,
        y: y0,
        width: clip.width,
        height: top_y1 - y0,
    });
    let bottom = (y1 > bot_y0).then(|| Rectangle {
        x: clip.x,
        y: bot_y0,
        width: clip.width,
        height: y1 - bot_y0,
    });
    (top, bottom)
}

#[allow(clippy::too_many_arguments)]
fn build_uniforms(
    width: f32,
    height: f32,
    time: f32,
    is_day: bool,
    cloud_cover: f32,
    precip_intensity: f32,
    is_snow: bool,
    is_storm: bool,
    reduce_motion: bool,
) -> WeatherSkyUniforms {
    let w = width.max(1.0);
    let h = height.max(1.0);
    let aspect = (w / h).max(1.0);
    let anim = if reduce_motion { 0.0 } else { 1.0 };
    let t = time * anim;
    let is_day_f = if is_day { 1.0 } else { 0.0 };
    let storm_mix = (cloud_cover * 0.55 + precip_intensity * 0.65).clamp(0.0, 1.0);
    let sun_clear = 1.0 - (cloud_cover * 0.72 + precip_intensity * 0.5).clamp(0.0, 0.92);
    let moon_clear = 1.0 - (cloud_cover * 0.75).clamp(0.0, 0.88);
    let threshold = 0.66 + (0.30 - 0.66) * cloud_cover.clamp(0.0, 1.0);
    let star_cover_mask = 1.0 - smoothstep(0.35, 0.85, cloud_cover);
    let storm_flash = if is_storm && !reduce_motion {
        let base = ((t * 2.3).sin() * (t * 7.1).sin()).max(0.0);
        let b2 = base * base;
        let b4 = b2 * b2;
        let b8 = b4 * b4;
        (b8 * b8) * 0.35
    } else {
        0.0
    };

    let day_cloud_lit = mix3([0.93, 0.97, 1.0], [0.60, 0.68, 0.77], storm_mix);
    let day_cloud_base = mix3([0.46, 0.65, 0.86], [0.25, 0.33, 0.44], storm_mix);
    let night_cloud_lit = [0.24, 0.33, 0.49];
    let night_cloud_base = [0.10, 0.15, 0.26];
    let cloud_lit = mix3(night_cloud_lit, day_cloud_lit, is_day_f);
    let cloud_base = mix3(night_cloud_base, day_cloud_base, is_day_f);

    WeatherSkyUniforms {
        frame: [w, h, aspect, t],
        state: [
            is_day_f,
            cloud_cover,
            precip_intensity,
            if is_snow { 1.0 } else { 0.0 },
        ],
        sky: [storm_mix, sun_clear, moon_clear, threshold],
        anim: [t * 0.015, t * 0.024, star_cover_mask, storm_flash],
        cloud_lit: [cloud_lit[0], cloud_lit[1], cloud_lit[2], 0.0],
        cloud_base: [cloud_base[0], cloud_base[1], cloud_base[2], 0.0],
    }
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
    time: f32,
    is_day: bool,
    cloud_cover: f32,
    precip_intensity: f32,
    is_snow: bool,
    is_storm: bool,
    reduce_motion: bool,
}

struct WeatherSkyPipeline {
    day_clear: wgpu::RenderPipeline,
    day_clouds: wgpu::RenderPipeline,
    night_clear: wgpu::RenderPipeline,
    night_clouds: wgpu::RenderPipeline,
    full: wgpu::RenderPipeline,
    uniform_buf: wgpu::Buffer,
    bind_group: wgpu::BindGroup,
    last_uniforms: Option<Vec<u8>>,
    mode: SkyMode,
    target_size: (u32, u32),
    /// This frame is drawn into a small picture and stretched, not straight onto the frame.
    drawn_small: bool,
}

impl WeatherSkyPipeline {
    fn pipeline_for(&self, mode: SkyMode) -> &wgpu::RenderPipeline {
        match mode {
            SkyMode::DayClear => &self.day_clear,
            SkyMode::DayClouds => &self.day_clouds,
            SkyMode::NightClear => &self.night_clear,
            SkyMode::NightClouds => &self.night_clouds,
            SkyMode::Full => &self.full,
        }
    }

    fn draw_sky<'a>(&'a self, pass: &mut wgpu::RenderPass<'a>, clip: Rectangle<u32>) {
        if clip.width == 0 || clip.height == 0 {
            return;
        }
        let clear_partner = match self.mode {
            SkyMode::DayClouds => Some(SkyMode::DayClear),
            SkyMode::NightClouds => Some(SkyMode::NightClear),
            _ => None,
        };
        if let Some(clear_mode) = clear_partner {
            let (top, bottom) = split_cloud_band(clip, self.target_size.1);
            pass.set_bind_group(0, &self.bind_group, &[]);
            if let Some(rect) = top {
                iced_wgpu::bench::draw();
                pass.set_scissor_rect(rect.x, rect.y, rect.width, rect.height);
                pass.set_pipeline(self.pipeline_for(self.mode));
                pass.draw(0..3, 0..1);
            }
            if let Some(rect) = bottom {
                iced_wgpu::bench::draw();
                pass.set_scissor_rect(rect.x, rect.y, rect.width, rect.height);
                pass.set_pipeline(self.pipeline_for(clear_mode));
                pass.draw(0..3, 0..1);
            }
            return;
        }
        iced_wgpu::bench::draw();
        pass.set_scissor_rect(clip.x, clip.y, clip.width, clip.height);
        pass.set_pipeline(self.pipeline_for(self.mode));
        pass.set_bind_group(0, &self.bind_group, &[]);
        pass.draw(0..3, 0..1);
    }
}

/// Names the small picture the sky is drawn into.
const SKY_PICTURE: Slot = Slot(0xA0A0_0002);

fn ensure_pipeline(
    device: &wgpu::Device,
    format: wgpu::TextureFormat,
    storage: &mut shader::Storage,
) {
    if storage.has::<WeatherSkyPipeline>() {
        return;
    }
    let shader_module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("homeview_apple_weather_sky_shader"),
        source: wgpu::ShaderSource::Wgsl(include_str!("../shaders/apple_weather_sky.wgsl").into()),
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

    storage.store(WeatherSkyPipeline {
        day_clear: build("homeview_weather_sky_day_clear", "fs_day_clear"),
        day_clouds: build("homeview_weather_sky_day_clouds", "fs_day_clouds"),
        night_clear: build("homeview_weather_sky_night_clear", "fs_night_clear"),
        night_clouds: build("homeview_weather_sky_night_clouds", "fs_night_clouds"),
        full: build("homeview_weather_sky_full", "fs_full"),
        uniform_buf,
        bind_group,
        last_uniforms: None,
        mode: SkyMode::Full,
        target_size: (1, 1),
        drawn_small: false,
    });
}

/// Compiles the weather sky pipelines and reserves its offscreen picture during Home startup
/// so the first tap on Weather never stalls on shader compilation or CMA texture allocation.
/// Emits zero draws.
pub(crate) fn warm(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    format: wgpu::TextureFormat,
    storage: &mut shader::Storage,
    bounds: &Rectangle,
    viewport: &Viewport,
) {
    if storage.has::<WeatherSkyPipeline>() {
        return;
    }
    ensure_pipeline(device, format, storage);
    let _ = compositor::prepare_stretched(
        device,
        queue,
        format,
        storage,
        bounds,
        viewport,
        SKY_PICTURE,
        ambient::sky_divisor(),
    );
}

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
        _bounds: Rectangle,
    ) -> Self::Primitive {
        WeatherSkyPrimitive {
            time: state.seconds(),
            is_day: self.is_day,
            cloud_cover: self.condition.cloud_cover(),
            precip_intensity: self.condition.precip_intensity(),
            is_snow: self.condition == WeatherCondition::Snow,
            is_storm: self.condition.is_stormy(),
            reduce_motion: self.reduce_motion,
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
        ensure_pipeline(device, format, storage);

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
        let target_size = match small {
            Some((width, height)) => (width, height),
            None => (phys.width.max(1), phys.height.max(1)),
        };
        let updated = build_uniforms(
            target_size.0 as f32,
            target_size.1 as f32,
            self.time,
            self.is_day,
            self.cloud_cover,
            self.precip_intensity,
            self.is_snow,
            self.is_storm,
            self.reduce_motion,
        );
        let mode = choose_sky_mode(
            self.is_day,
            self.cloud_cover,
            self.precip_intensity,
            self.is_storm,
        );

        if let Some(pipe) = storage.get_mut::<WeatherSkyPipeline>() {
            pipe.drawn_small = small.is_some();
            pipe.mode = mode;
            pipe.target_size = target_size;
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
        let target_clip = Rectangle {
            x: 0,
            y: 0,
            width: pipe.target_size.0,
            height: pipe.target_size.1,
        };
        let _ = compositor::with_picture(storage, SKY_PICTURE, |picture| {
            // Counted for `--bench`; does nothing otherwise.
            iced_wgpu::bench::pass_named("sky small");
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
            pipe.draw_sky(&mut pass, target_clip);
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

        pipe.draw_sky(render_pass, *clip_bounds);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_weather_condition_picks_the_simplest_sky_shader() {
        assert_eq!(choose_sky_mode(true, 0.0, 0.0, false), SkyMode::DayClear);
        assert_eq!(choose_sky_mode(true, 0.45, 0.0, false), SkyMode::DayClouds);
        assert_eq!(choose_sky_mode(false, 0.0, 0.0, false), SkyMode::NightClear);
        assert_eq!(
            choose_sky_mode(false, 0.45, 0.0, false),
            SkyMode::NightClouds
        );
        assert_eq!(choose_sky_mode(true, 0.8, 0.6, false), SkyMode::Full);
        assert_eq!(choose_sky_mode(false, 0.9, 0.0, true), SkyMode::Full);
    }

    #[test]
    fn cloud_band_split_covers_the_clip_exactly_at_eighty_percent() {
        let full = Rectangle {
            x: 0,
            y: 0,
            width: 960,
            height: 600,
        };
        let (top, bottom) = split_cloud_band(full, 600);
        assert_eq!(
            top,
            Some(Rectangle {
                x: 0,
                y: 0,
                width: 960,
                height: 480
            })
        );
        assert_eq!(
            bottom,
            Some(Rectangle {
                x: 0,
                y: 480,
                width: 960,
                height: 120
            })
        );

        // Odd height rounds up so the boundary pixel centre with uv.y < 0.80 stays in clouds.
        let odd = Rectangle {
            x: 0,
            y: 0,
            width: 100,
            height: 601,
        };
        let (top_odd, bot_odd) = split_cloud_band(odd, 601);
        assert_eq!(top_odd.unwrap().height, 481);
        assert_eq!(bot_odd.unwrap().y, 481);
        assert_eq!(bot_odd.unwrap().height, 120);
        assert!((480.5_f32 / 601.0) < 0.80 && (481.5_f32 / 601.0) >= 0.80);

        // A clip wholly below 80% runs only the clear shader.
        let lower = Rectangle {
            x: 10,
            y: 500,
            width: 200,
            height: 100,
        };
        assert_eq!(split_cloud_band(lower, 600), (None, Some(lower)));
    }
}
