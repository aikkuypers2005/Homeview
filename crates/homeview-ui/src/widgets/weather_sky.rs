use std::num::NonZeroU64;
use std::sync::atomic::{AtomicI64, Ordering};

use bytemuck::{Pod, Zeroable};
use homeview_core::weather::WeatherCondition;
use iced::advanced::Shell;
use iced::widget::shader::{self, wgpu, Viewport};
use iced::Rectangle;
use iced::{event, mouse, window};

use crate::compositor::{self, Slot};
use crate::motion::ambient::{self, RunningClock};

/// Format for the cached scrolling cloud-noise ring buffers. `R16Float` is mandatory renderable +
/// linear-filterable in WebGPU and Vulkan 1.0 (including Pi 4 V3DV), uses 1.85 MB total for both
/// `962×480` layers at Balanced, and keeps quantization error under 0.15/255.
const CLOUD_CACHE_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::R16Float;
/// Maximum newly scrolled columns baked incrementally via the strip texture before falling back
/// to a full ring fill.
const STRIP_MAX_COLS: u32 = 16;
/// Up to 2 spans per layer × 2 layers in a single frame's bake uniform buffer.
const MAX_BAKE_SLOTS: usize = 4;
const UNSET_BASE_COL: i64 = i64::MIN;

#[derive(Debug, Clone, Copy)]
struct CloudLayerSpec {
    x_scale: f32,
    y_scale: f32,
    x_offset: f32,
    y_offset: f32,
    scroll_rate: f32,
}

const CLOUD_LAYERS: [CloudLayerSpec; 2] = [
    CloudLayerSpec {
        x_scale: 1.85,
        y_scale: 2.8,
        x_offset: 0.0,
        y_offset: 0.0,
        scroll_rate: 0.015,
    },
    CloudLayerSpec {
        x_scale: 3.10,
        y_scale: 4.2,
        x_offset: 5.4,
        y_offset: 2.1,
        scroll_rate: 0.024,
    },
];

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
    /// `(s1_mod_texels, s2_mod_texels, inv_ring_width, v_scale = full_height / cloud_height)`
    pub cloud_cache: [f32; 4],
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
struct CloudBakeUniforms {
    /// `(origin_col, dx, dy, inv_full_height)`
    grid: [f32; 4],
    /// `(x_offset, y_offset, 0.0, 0.0)`
    offset: [f32; 4],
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

fn align_up(size: usize, alignment: usize) -> usize {
    let alignment = alignment.max(1);
    size.div_ceil(alignment) * alignment
}

fn cloud_band_height(target_height: u32) -> u32 {
    ((target_height.max(1) as f32) * 0.80).ceil().max(1.0) as u32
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
/// can run the lightweight clear shader with zero cloud lookups.
fn split_cloud_band(
    clip: Rectangle<u32>,
    target_height: u32,
) -> (Option<Rectangle<u32>>, Option<Rectangle<u32>>) {
    if clip.width == 0 || clip.height == 0 {
        return (None, None);
    }
    let split_y = cloud_band_height(target_height);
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

#[derive(Debug, Clone, Copy, PartialEq)]
struct FullSpan {
    dst_x: u32,
    width: u32,
    origin_col: f32,
    bake_slot: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct StripCopy {
    src_x: u32,
    dst_x: u32,
    width: u32,
}

/// Planned work to bring one cloud-noise ring buffer up to date for the current frame.
#[derive(Debug, Clone, Copy, PartialEq)]
enum RingUpdate {
    Keep,
    Incremental {
        base_col: i64,
        cols: u32,
        bake_slot: usize,
        copies: [Option<StripCopy>; 2],
    },
    Full {
        base_col: i64,
        spans: [Option<FullSpan>; 2],
    },
}

/// Computes the exact horizontal scroll in texels (`base_col` integer part + modulo `ring_width`
/// offset for the shader) for one cloud layer at time `t`.
fn layer_scroll(spec: CloudLayerSpec, width: u32, height: u32, t: f32) -> (i64, f32) {
    let w = f64::from(width.max(1));
    let h = f64::from(height.max(1));
    let aspect = (w / h).max(1.0);
    let ring_w = f64::from(width.max(1) + 2);
    let scroll_texels =
        f64::from(t) * f64::from(spec.scroll_rate) * w / (aspect * f64::from(spec.x_scale));
    let base_col = scroll_texels.floor() as i64;
    let scroll_mod = scroll_texels.rem_euclid(ring_w) as f32;
    (base_col, scroll_mod)
}

fn bake_uniforms_for(
    spec: CloudLayerSpec,
    width: u32,
    height: u32,
    origin_col: f32,
) -> CloudBakeUniforms {
    let w = width.max(1) as f32;
    let h = height.max(1) as f32;
    let aspect = (w / h).max(1.0);
    CloudBakeUniforms {
        grid: [
            origin_col,
            (aspect * spec.x_scale) / w,
            spec.y_scale,
            1.0 / h,
        ],
        offset: [spec.x_offset, spec.y_offset, 0.0, 0.0],
    }
}

/// Plans the minimum ring-buffer work needed to cover world columns `[-base_col - 1 .. -base_col + width - 1]`
/// given the ring buffer's previously committed `prev_base`.
fn plan_ring_update(
    prev_base: Option<i64>,
    base_col: i64,
    width: u32,
    spec: CloudLayerSpec,
    height: u32,
    next_slot: &mut usize,
    bake_slots: &mut [CloudBakeUniforms; MAX_BAKE_SLOTS],
) -> RingUpdate {
    let width = width.max(1);
    let ring_w = width + 2;
    let ring_w_i64 = i64::from(ring_w);

    if let Some(prev) = prev_base {
        if base_col == prev {
            return RingUpdate::Keep;
        }
        let delta = base_col - prev;
        if delta > 0 && delta <= i64::from(STRIP_MAX_COLS) {
            let cols = delta as u32;
            let first_k = -base_col - 1;
            let dst_slot = first_k.rem_euclid(ring_w_i64) as u32;
            let first_len = cols.min(ring_w - dst_slot);
            let second_len = cols - first_len;
            let slot = *next_slot;
            *next_slot += 1;
            bake_slots[slot] = bake_uniforms_for(spec, width, height, first_k as f32);
            return RingUpdate::Incremental {
                base_col,
                cols,
                bake_slot: slot,
                copies: [
                    Some(StripCopy {
                        src_x: 0,
                        dst_x: dst_slot,
                        width: first_len,
                    }),
                    (second_len > 0).then_some(StripCopy {
                        src_x: first_len,
                        dst_x: 0,
                        width: second_len,
                    }),
                ],
            };
        }
    }

    // Initial fill, resize, backward wrap, or large jump: fill all `width + 1` visible columns
    // directly into the ring buffer in one render pass (at most 2 contiguous spans).
    let count = width + 1;
    let first_k = -base_col - 1;
    let dst_slot = first_k.rem_euclid(ring_w_i64) as u32;
    let first_len = count.min(ring_w - dst_slot);
    let second_len = count - first_len;

    let slot_a = *next_slot;
    *next_slot += 1;
    let origin_a = (first_k - i64::from(dst_slot)) as f32;
    bake_slots[slot_a] = bake_uniforms_for(spec, width, height, origin_a);
    let span_a = Some(FullSpan {
        dst_x: dst_slot,
        width: first_len,
        origin_col: origin_a,
        bake_slot: slot_a,
    });

    let span_b = if second_len > 0 {
        let slot_b = *next_slot;
        *next_slot += 1;
        let origin_b = (first_k + i64::from(first_len)) as f32;
        bake_slots[slot_b] = bake_uniforms_for(spec, width, height, origin_b);
        Some(FullSpan {
            dst_x: 0,
            width: second_len,
            origin_col: origin_b,
            bake_slot: slot_b,
        })
    } else {
        None
    };

    RingUpdate::Full {
        base_col,
        spans: [span_a, span_b],
    }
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
    s1_mod: f32,
    s2_mod: f32,
    ring_width: u32,
    cloud_height: u32,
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
        cloud_cache: [
            s1_mod,
            s2_mod,
            1.0 / (ring_width.max(1) as f32),
            h / (cloud_height.max(1) as f32),
        ],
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

struct CloudCacheResources {
    target_size: (u32, u32),
    ring_width: u32,
    cloud_height: u32,
    ring_tex: [wgpu::Texture; 2],
    ring_view: [wgpu::TextureView; 2],
    strip_tex: wgpu::Texture,
    strip_view: wgpu::TextureView,
    sky_bind_group: wgpu::BindGroup,
    /// Last `base_col` actually encoded into each ring texture; `UNSET_BASE_COL` until filled.
    /// Updated only in `encode_before` so a discarded `prepare` can never leave a ring stale.
    committed_base: [AtomicI64; 2],
}

impl CloudCacheResources {
    fn new(
        device: &wgpu::Device,
        target_size: (u32, u32),
        sky_bind_layout: &wgpu::BindGroupLayout,
        uniform_buf: &wgpu::Buffer,
        cloud_sampler: &wgpu::Sampler,
    ) -> Self {
        let width = target_size.0.max(1);
        let height = target_size.1.max(1);
        let ring_width = width + 2;
        let cloud_height = cloud_band_height(height);

        let make_ring = |label: &str| {
            let tex = device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d {
                    width: ring_width,
                    height: cloud_height,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: CLOUD_CACHE_FORMAT,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::TEXTURE_BINDING
                    | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            });
            let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
            (tex, view)
        };

        let (n1_tex, n1_view) = make_ring("homeview_weather_cloud_n1");
        let (n2_tex, n2_view) = make_ring("homeview_weather_cloud_n2");

        let strip_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("homeview_weather_cloud_strip"),
            size: wgpu::Extent3d {
                width: STRIP_MAX_COLS,
                height: cloud_height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: CLOUD_CACHE_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let strip_view = strip_tex.create_view(&wgpu::TextureViewDescriptor::default());

        let sky_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("homeview_weather_sky_bind_group"),
            layout: sky_bind_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: uniform_buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&n1_view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(&n2_view),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::Sampler(cloud_sampler),
                },
            ],
        });

        Self {
            target_size: (width, height),
            ring_width,
            cloud_height,
            ring_tex: [n1_tex, n2_tex],
            ring_view: [n1_view, n2_view],
            strip_tex,
            strip_view,
            sky_bind_group,
            committed_base: [
                AtomicI64::new(UNSET_BASE_COL),
                AtomicI64::new(UNSET_BASE_COL),
            ],
        }
    }

    fn committed(&self, layer: usize) -> Option<i64> {
        let value = self.committed_base[layer].load(Ordering::Relaxed);
        (value != UNSET_BASE_COL).then_some(value)
    }
}

struct WeatherSkyPipeline {
    day_clear: wgpu::RenderPipeline,
    day_clouds: wgpu::RenderPipeline,
    night_clear: wgpu::RenderPipeline,
    night_clouds: wgpu::RenderPipeline,
    full: wgpu::RenderPipeline,
    bake_pipeline: wgpu::RenderPipeline,
    sky_bind_layout: wgpu::BindGroupLayout,
    cloud_sampler: wgpu::Sampler,
    uniform_buf: wgpu::Buffer,
    bake_buf: wgpu::Buffer,
    bake_bind_group: wgpu::BindGroup,
    bake_stride: usize,
    bake_staging: Vec<u8>,
    cache: Option<CloudCacheResources>,
    pending_bakes: [RingUpdate; 2],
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

    fn ensure_cache(
        &mut self,
        device: &wgpu::Device,
        target_size: (u32, u32),
    ) -> &CloudCacheResources {
        let size = (target_size.0.max(1), target_size.1.max(1));
        let needs_new = self.cache.as_ref().is_none_or(|c| c.target_size != size);
        if needs_new {
            self.cache = Some(CloudCacheResources::new(
                device,
                size,
                &self.sky_bind_layout,
                &self.uniform_buf,
                &self.cloud_sampler,
            ));
        }
        self.cache.as_ref().expect("cloud cache just created")
    }

    fn encode_cloud_bakes(&self, encoder: &mut wgpu::CommandEncoder) {
        let Some(cache) = &self.cache else {
            return;
        };
        let cloud_h = cache.cloud_height;

        for (layer, update) in self.pending_bakes.iter().enumerate() {
            match *update {
                RingUpdate::Keep => {}
                RingUpdate::Incremental {
                    base_col,
                    cols,
                    bake_slot,
                    copies,
                } => {
                    let offset = (bake_slot * self.bake_stride) as u32;
                    iced_wgpu::bench::pass_named("sky clouds");
                    iced_wgpu::bench::draw();
                    {
                        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                            label: Some("homeview_weather_cloud_strip_pass"),
                            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                                view: &cache.strip_view,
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
                        pass.set_scissor_rect(0, 0, cols, cloud_h);
                        pass.set_pipeline(&self.bake_pipeline);
                        pass.set_bind_group(0, &self.bake_bind_group, &[offset]);
                        pass.draw(0..3, 0..1);
                    }
                    for copy in copies.into_iter().flatten() {
                        encoder.copy_texture_to_texture(
                            wgpu::ImageCopyTexture {
                                texture: &cache.strip_tex,
                                mip_level: 0,
                                origin: wgpu::Origin3d {
                                    x: copy.src_x,
                                    y: 0,
                                    z: 0,
                                },
                                aspect: wgpu::TextureAspect::All,
                            },
                            wgpu::ImageCopyTexture {
                                texture: &cache.ring_tex[layer],
                                mip_level: 0,
                                origin: wgpu::Origin3d {
                                    x: copy.dst_x,
                                    y: 0,
                                    z: 0,
                                },
                                aspect: wgpu::TextureAspect::All,
                            },
                            wgpu::Extent3d {
                                width: copy.width,
                                height: cloud_h,
                                depth_or_array_layers: 1,
                            },
                        );
                    }
                    cache.committed_base[layer].store(base_col, Ordering::Relaxed);
                }
                RingUpdate::Full { base_col, spans } => {
                    iced_wgpu::bench::pass_named("sky clouds");
                    {
                        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                            label: Some("homeview_weather_cloud_full_pass"),
                            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                                view: &cache.ring_view[layer],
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
                        pass.set_pipeline(&self.bake_pipeline);
                        for span in spans.into_iter().flatten() {
                            let offset = (span.bake_slot * self.bake_stride) as u32;
                            iced_wgpu::bench::draw();
                            pass.set_scissor_rect(span.dst_x, 0, span.width, cloud_h);
                            pass.set_bind_group(0, &self.bake_bind_group, &[offset]);
                            pass.draw(0..3, 0..1);
                        }
                    }
                    cache.committed_base[layer].store(base_col, Ordering::Relaxed);
                }
            }
        }
    }

    fn draw_sky<'a>(&'a self, pass: &mut wgpu::RenderPass<'a>, clip: Rectangle<u32>) {
        if clip.width == 0 || clip.height == 0 {
            return;
        }
        let Some(cache) = &self.cache else {
            return;
        };
        let clear_partner = match self.mode {
            SkyMode::DayClouds => Some(SkyMode::DayClear),
            SkyMode::NightClouds => Some(SkyMode::NightClear),
            _ => None,
        };
        if let Some(clear_mode) = clear_partner {
            let (top, bottom) = split_cloud_band(clip, self.target_size.1);
            pass.set_bind_group(0, &cache.sky_bind_group, &[]);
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
        pass.set_bind_group(0, &cache.sky_bind_group, &[]);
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
    let bake_module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("homeview_weather_cloud_noise_shader"),
        source: wgpu::ShaderSource::Wgsl(
            include_str!("../shaders/weather_cloud_noise.wgsl").into(),
        ),
    });

    let uniform_buf = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("homeview_weather_sky_uniform_buf"),
        size: std::mem::size_of::<WeatherSkyUniforms>() as u64,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });

    let sky_bind_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("homeview_weather_sky_bind_layout"),
        entries: &[
            wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT | wgpu::ShaderStages::VERTEX,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 1,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: true },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 2,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: true },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 3,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                count: None,
            },
        ],
    });

    let cloud_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
        label: Some("homeview_weather_cloud_sampler"),
        address_mode_u: wgpu::AddressMode::Repeat,
        address_mode_v: wgpu::AddressMode::ClampToEdge,
        address_mode_w: wgpu::AddressMode::ClampToEdge,
        mag_filter: wgpu::FilterMode::Linear,
        min_filter: wgpu::FilterMode::Linear,
        mipmap_filter: wgpu::FilterMode::Nearest,
        ..Default::default()
    });

    let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("homeview_weather_sky_pipeline_layout"),
        bind_group_layouts: &[&sky_bind_layout],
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

    let alignment = device.limits().min_uniform_buffer_offset_alignment as usize;
    let bake_stride = align_up(std::mem::size_of::<CloudBakeUniforms>(), alignment);
    let bake_buf = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("homeview_weather_cloud_bake_buf"),
        size: (bake_stride * MAX_BAKE_SLOTS) as u64,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let bake_bind_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("homeview_weather_cloud_bake_bind_layout"),
        entries: &[wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: true,
                min_binding_size: NonZeroU64::new(std::mem::size_of::<CloudBakeUniforms>() as u64),
            },
            count: None,
        }],
    });
    let bake_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("homeview_weather_cloud_bake_bind_group"),
        layout: &bake_bind_layout,
        entries: &[wgpu::BindGroupEntry {
            binding: 0,
            resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                buffer: &bake_buf,
                offset: 0,
                size: NonZeroU64::new(std::mem::size_of::<CloudBakeUniforms>() as u64),
            }),
        }],
    });
    let bake_pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("homeview_weather_cloud_bake_pipeline_layout"),
        bind_group_layouts: &[&bake_bind_layout],
        push_constant_ranges: &[],
    });
    let bake_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("homeview_weather_cloud_bake_pipeline"),
        layout: Some(&bake_pipeline_layout),
        vertex: wgpu::VertexState {
            module: &bake_module,
            entry_point: "vs_main",
            buffers: &[],
        },
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: None,
        multisample: wgpu::MultisampleState::default(),
        fragment: Some(wgpu::FragmentState {
            module: &bake_module,
            entry_point: "fs_bake",
            targets: &[Some(wgpu::ColorTargetState {
                format: CLOUD_CACHE_FORMAT,
                blend: None,
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        multiview: None,
    });

    storage.store(WeatherSkyPipeline {
        day_clear: build("homeview_weather_sky_day_clear", "fs_day_clear"),
        day_clouds: build("homeview_weather_sky_day_clouds", "fs_day_clouds"),
        night_clear: build("homeview_weather_sky_night_clear", "fs_night_clear"),
        night_clouds: build("homeview_weather_sky_night_clouds", "fs_night_clouds"),
        full: build("homeview_weather_sky_full", "fs_full"),
        bake_pipeline,
        sky_bind_layout,
        cloud_sampler,
        uniform_buf,
        bake_buf,
        bake_bind_group,
        bake_stride,
        bake_staging: vec![0_u8; bake_stride * MAX_BAKE_SLOTS],
        cache: None,
        pending_bakes: [RingUpdate::Keep, RingUpdate::Keep],
        last_uniforms: None,
        mode: SkyMode::Full,
        target_size: (1, 1),
        drawn_small: false,
    });
}

/// Compiles the weather sky and cloud-noise pipelines and reserves the offscreen sky and cloud
/// ring-buffer targets during Home startup so the first tap on Weather never stalls on shader
/// compilation or CMA texture allocation. Emits zero draws.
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
    let target_size = small.unwrap_or((phys.width.max(1), phys.height.max(1)));
    if let Some(pipe) = storage.get_mut::<WeatherSkyPipeline>() {
        pipe.ensure_cache(device, target_size);
    }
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
        let t = if self.reduce_motion { 0.0 } else { self.time };
        let (base1, s1_mod) = layer_scroll(CLOUD_LAYERS[0], target_size.0, target_size.1, t);
        let (base2, s2_mod) = layer_scroll(CLOUD_LAYERS[1], target_size.0, target_size.1, t);
        let mode = choose_sky_mode(
            self.is_day,
            self.cloud_cover,
            self.precip_intensity,
            self.is_storm,
        );
        let needs_clouds = self.cloud_cover > 0.04;

        if let Some(pipe) = storage.get_mut::<WeatherSkyPipeline>() {
            pipe.ensure_cache(device, target_size);
            let (ring_width, cloud_height, prev1, prev2) = {
                let cache = pipe.cache.as_ref().expect("cloud cache just ensured");
                (
                    cache.ring_width,
                    cache.cloud_height,
                    cache.committed(0),
                    cache.committed(1),
                )
            };

            let mut next_slot = 0;
            let mut bake_slots = [CloudBakeUniforms::zeroed(); MAX_BAKE_SLOTS];
            pipe.pending_bakes = if needs_clouds {
                [
                    plan_ring_update(
                        prev1,
                        base1,
                        target_size.0,
                        CLOUD_LAYERS[0],
                        target_size.1,
                        &mut next_slot,
                        &mut bake_slots,
                    ),
                    plan_ring_update(
                        prev2,
                        base2,
                        target_size.0,
                        CLOUD_LAYERS[1],
                        target_size.1,
                        &mut next_slot,
                        &mut bake_slots,
                    ),
                ]
            } else {
                [RingUpdate::Keep, RingUpdate::Keep]
            };

            if next_slot > 0 {
                let uniform_size = std::mem::size_of::<CloudBakeUniforms>();
                for (index, slot) in bake_slots[..next_slot].iter().enumerate() {
                    let start = index * pipe.bake_stride;
                    pipe.bake_staging[start..start + uniform_size]
                        .copy_from_slice(bytemuck::bytes_of(slot));
                }
                let upload_len = next_slot * pipe.bake_stride;
                iced_wgpu::bench::upload(); // Counted for `--bench`; does nothing otherwise.
                queue.write_buffer(&pipe.bake_buf, 0, &pipe.bake_staging[..upload_len]);
            }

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
                s1_mod,
                s2_mod,
                ring_width,
                cloud_height,
            );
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
        // Drawn by `encode_before` (cloud ring updates + small picture) and `draw` (onto the frame).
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
        // Update cached cloud noise columns before either the small sky pass or the main frame
        // pass samples them.
        pipe.encode_cloud_bakes(encoder);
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

    #[test]
    fn cloud_ring_planner_fills_once_keeps_unchanged_and_scrolls_incrementally_across_wrap() {
        let mut slots = [CloudBakeUniforms::zeroed(); MAX_BAKE_SLOTS];
        let width = 960;
        let height = 600;
        let ring_w = width + 2;

        // Initial fill at base_col = 0 covers world columns [-1 ..= 959] in 2 spans:
        // slot 961 (k = -1) and slots 0..960 (k = 0..959).
        let mut next = 0;
        let initial = plan_ring_update(
            None,
            0,
            width,
            CLOUD_LAYERS[0],
            height,
            &mut next,
            &mut slots,
        );
        let RingUpdate::Full { base_col, spans } = initial else {
            panic!("expected full fill on first frame, got {initial:?}");
        };
        assert_eq!(base_col, 0);
        assert_eq!(next, 2);
        let a = spans[0].unwrap();
        let b = spans[1].unwrap();
        assert_eq!((a.dst_x, a.width), (961, 1));
        assert_eq!(a.origin_col + (a.dst_x as f32) + 0.5, -0.5);
        assert_eq!((b.dst_x, b.width), (0, 960));
        assert_eq!(b.origin_col + (b.dst_x as f32) + 0.5, 0.5);

        // Staying in the same integer column emits zero GPU work.
        let mut next = 0;
        assert_eq!(
            plan_ring_update(
                Some(0),
                0,
                width,
                CLOUD_LAYERS[0],
                height,
                &mut next,
                &mut slots
            ),
            RingUpdate::Keep
        );
        assert_eq!(next, 0);

        // Advancing by 1 column bakes only world column k = -2 into slot 960.
        let mut next = 0;
        let step1 = plan_ring_update(
            Some(0),
            1,
            width,
            CLOUD_LAYERS[0],
            height,
            &mut next,
            &mut slots,
        );
        assert_eq!(
            step1,
            RingUpdate::Incremental {
                base_col: 1,
                cols: 1,
                bake_slot: 0,
                copies: [
                    Some(StripCopy {
                        src_x: 0,
                        dst_x: 960,
                        width: 1
                    }),
                    None,
                ],
            }
        );
        assert_eq!(slots[0].grid[0], -2.0);

        // Advancing 3 columns across the ring wrap seam splits cleanly into two copies.
        let mut next = 0;
        let wrap = plan_ring_update(
            Some(960),
            963,
            width,
            CLOUD_LAYERS[0],
            height,
            &mut next,
            &mut slots,
        );
        assert_eq!(
            wrap,
            RingUpdate::Incremental {
                base_col: 963,
                cols: 3,
                bake_slot: 0,
                copies: [
                    Some(StripCopy {
                        src_x: 0,
                        dst_x: 960,
                        width: 2
                    }),
                    Some(StripCopy {
                        src_x: 2,
                        dst_x: 0,
                        width: 1
                    }),
                ],
            }
        );
        assert_eq!(slots[0].grid[0], -964.0);
        assert_eq!((-964_i64).rem_euclid(i64::from(ring_w)), 960);
        assert_eq!((-962_i64).rem_euclid(i64::from(ring_w)), 0);

        // Backward wrap or large jump falls back to a clean full refill.
        let mut next = 0;
        assert!(matches!(
            plan_ring_update(
                Some(100),
                0,
                width,
                CLOUD_LAYERS[0],
                height,
                &mut next,
                &mut slots
            ),
            RingUpdate::Full { base_col: 0, .. }
        ));
        let mut next = 0;
        assert!(matches!(
            plan_ring_update(
                Some(0),
                i64::from(STRIP_MAX_COLS) + 1,
                width,
                CLOUD_LAYERS[0],
                height,
                &mut next,
                &mut slots
            ),
            RingUpdate::Full { .. }
        ));
    }
}
