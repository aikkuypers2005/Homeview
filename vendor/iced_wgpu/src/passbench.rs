//! Homeview: a hidden measurement of what one render pass costs on this graphics chip.
//!
//! On a tile-based chip (the Raspberry Pi 4's V3D) a render pass pays for loading and storing
//! every tile it covers, whatever it draws. Before the renderer is changed we need the price of
//! each kind of pass on the real chip, so this mode adds passes of one kind to every presented
//! frame and reads the chip's own job counters around them.
//!
//! It only runs when the environment variable `HOMEVIEW_PASS_BENCH` names an output file; the
//! variable is read once, when the compositor is made, so a normal run pays nothing.
//!
//! The kinds take turns in segments, with a segment without extra passes between each two so a
//! drifting baseline shows. At every segment boundary the kernel's `gpu_stats` for the V3D chip
//! is read and one line is written. When the list is done the program exits.

use std::fs::File;
use std::io::Write;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use crate::core::{Background, Color, Rectangle, Transformation};
use crate::graphics::color;
use crate::quad::{self, Quad};
use crate::Engine;

/// Where the kernel keeps the V3D job counters (queue, timestamp, jobs, runtime in ns).
const GPU_STATS: &str = "/sys/devices/platform/v3dbus/fec00000.v3d/gpu_stats";
/// How long each segment lasts. Long enough that the frame or two of work that spills over a
/// boundary is a small share. HOMEVIEW_PASS_BENCH_SECS shortens it for a quick trial run.
const SEGMENT: Duration = Duration::from_secs(8);
/// Extra passes added to each frame during a measured segment.
const PASSES: u32 = 4;
/// Small quads in the many-small-quads kind.
const SMALL_QUADS: usize = 2000;
/// Buffer copies added to each frame in the copy kind, and the size of each.
const COPIES: u32 = 32;
const COPY_BYTES: u64 = 256;

impl Kind {
    /// How many extra passes (or copies) this kind adds to every frame.
    fn per_frame(self) -> u32 {
        match self {
            Kind::Baseline => 0,
            Kind::BufferCopies => COPIES,
            _ => PASSES,
        }
    }
}

/// One kind of extra pass.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// No extra passes: the baseline.
    Baseline,
    /// Clear, store, nothing drawn.
    ClearOnly,
    /// Load, store, nothing drawn: what restarting a pass with nothing in it costs.
    LoadEmpty,
    /// Clear, then one opaque full-screen triangle.
    ClearOpaque,
    /// Clear, then one alpha-blended textured full-screen triangle.
    ClearBlendTextured,
    /// Load, then the same blended textured triangle.
    LoadBlendTextured,
    /// Clear and the blended textured triangle, but the result is discarded instead of stored.
    ClearBlendTexturedDiscard,
    /// Load, store, and a blended textured draw scissored to 200x200 pixels: the shape of a
    /// small composite drawn in a pass of its own.
    LoadTinyScissored,
    /// Load, then iced's own quad pipeline: one rounded panel with a soft shadow covering the
    /// screen.
    LoadIcedShadowQuad,
    /// Load, then iced's quad pipeline with many small rounded quads.
    LoadIcedSmallQuads,
    /// Clear and the blended textured triangle on a quarter-size target (half each way).
    QuarterClearBlendTextured,
    /// Load, store and nothing drawn, on the frame itself instead of an offscreen texture.
    FrameLoadEmpty,
    /// Load and the blended textured triangle on the frame itself.
    FrameLoadBlendTextured,
    /// Clear an offscreen target and draw the blended triangle sampling the frame itself, as a
    /// capture does. On V3D the frame is a linear (scan-out) picture the texture unit cannot
    /// read, so the driver copies the whole frame into a tiled shadow first, each time a new
    /// binding of it is used; every pass here binds a fresh one.
    ClearSampleFrame,
    /// No pass: small buffer-to-buffer copies, the way iced uploads vertices and uniforms.
    /// On V3D 4.2 the driver may run each copy as a job of its own.
    BufferCopies,
}

const MEASURED: [Kind; 14] = [
    Kind::ClearOnly,
    Kind::LoadEmpty,
    Kind::ClearOpaque,
    Kind::ClearBlendTextured,
    Kind::LoadBlendTextured,
    Kind::ClearBlendTexturedDiscard,
    Kind::LoadTinyScissored,
    Kind::LoadIcedShadowQuad,
    Kind::LoadIcedSmallQuads,
    Kind::QuarterClearBlendTextured,
    Kind::FrameLoadEmpty,
    Kind::FrameLoadBlendTextured,
    Kind::ClearSampleFrame,
    Kind::BufferCopies,
];

/// The order of segments: a baseline before every measured kind and one at the end.
fn schedule() -> Vec<Kind> {
    let mut list = Vec::new();
    for kind in MEASURED {
        list.push(Kind::Baseline);
        list.push(kind);
    }
    list.push(Kind::Baseline);
    list
}

/// Job counters of the V3D chip at one moment.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Counters {
    bin_jobs: u64,
    bin_ns: u64,
    render_jobs: u64,
    render_ns: u64,
}

impl Counters {
    fn read() -> Option<Self> {
        std::fs::read_to_string(GPU_STATS)
            .ok()
            .and_then(|text| Self::parse(&text))
    }

    fn parse(text: &str) -> Option<Self> {
        let mut counters = Self::default();
        let mut found = 0;
        for line in text.lines() {
            let fields: Vec<&str> = line.split_whitespace().collect();
            let [queue, _timestamp, jobs, runtime] = fields[..] else {
                continue;
            };
            let (Ok(jobs), Ok(runtime)) = (jobs.parse(), runtime.parse()) else {
                continue;
            };
            match queue {
                "bin" => {
                    counters.bin_jobs = jobs;
                    counters.bin_ns = runtime;
                    found += 1;
                }
                "render" => {
                    counters.render_jobs = jobs;
                    counters.render_ns = runtime;
                    found += 1;
                }
                _ => {}
            }
        }
        (found == 2).then_some(counters)
    }
}

/// The textures and pipelines the extra passes use, made for one frame size.
struct Gpu {
    size: (u32, u32),
    format: wgpu::TextureFormat,
    full: wgpu::TextureView,
    quarter: wgpu::TextureView,
    opaque: wgpu::RenderPipeline,
    blend: wgpu::RenderPipeline,
    picture: wgpu::BindGroup,
    picture_layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    shadow_quad: quad::Batch,
    small_quads: quad::Batch,
    copy_from: wgpu::Buffer,
    copy_to: wgpu::Buffer,
}

const SHADER: &str = r"
@group(0) @binding(0) var picture: texture_2d<f32>;
@group(0) @binding(1) var picture_sampler: sampler;

struct Out {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

// One triangle that covers the whole target.
@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> Out {
    let corner = vec2<f32>(f32((index << 1u) & 2u), f32(index & 2u));
    var out: Out;
    out.position = vec4<f32>(corner * 2.0 - 1.0, 0.0, 1.0);
    out.uv = vec2<f32>(corner.x, 1.0 - corner.y);
    return out;
}

// Takes the vertex output although it does not need it: wgpu 0.19 refuses a pipeline whose
// fragment stage leaves an output of the vertex stage unread.
@fragment
fn fs_opaque(input: Out) -> @location(0) vec4<f32> {
    return vec4<f32>(0.2, 0.3, 0.4, 1.0);
}

@fragment
fn fs_blend(input: Out) -> @location(0) vec4<f32> {
    let colour = textureSample(picture, picture_sampler, input.uv);
    return vec4<f32>(colour.rgb * 0.5, 0.5);
}
";

impl Gpu {
    fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        format: wgpu::TextureFormat,
        size: (u32, u32),
    ) -> Self {
        let target = |label, (width, height): (u32, u32)| {
            device
                .create_texture(&wgpu::TextureDescriptor {
                    label: Some(label),
                    size: wgpu::Extent3d {
                        width: width.max(1),
                        height: height.max(1),
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                        | wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                })
                .create_view(&wgpu::TextureViewDescriptor::default())
        };
        let full = target("homeview pass bench full", size);
        let quarter =
            target("homeview pass bench quarter", (size.0 / 2, size.1 / 2));

        // A picture of noise, so nothing about its content makes sampling cheaper.
        let picture_texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("homeview pass bench picture"),
            size: wgpu::Extent3d {
                width: size.0.max(1),
                height: size.1.max(1),
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let mut noise = vec![0u8; (size.0.max(1) * size.1.max(1) * 4) as usize];
        let mut state: u32 = 0x9E37_79B9;
        for byte in &mut noise {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            *byte = (state >> 24) as u8;
        }
        queue.write_texture(
            picture_texture.as_image_copy(),
            &noise,
            wgpu::ImageDataLayout {
                offset: 0,
                bytes_per_row: Some(size.0.max(1) * 4),
                rows_per_image: None,
            },
            wgpu::Extent3d {
                width: size.0.max(1),
                height: size.1.max(1),
                depth_or_array_layers: 1,
            },
        );
        let picture_view = picture_texture
            .create_view(&wgpu::TextureViewDescriptor::default());
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("homeview pass bench sampler"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..wgpu::SamplerDescriptor::default()
        });
        let layout =
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("homeview pass bench layout"),
                entries: &[
                    wgpu::BindGroupLayoutEntry {
                        binding: 0,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Texture {
                            sample_type: wgpu::TextureSampleType::Float {
                                filterable: true,
                            },
                            view_dimension: wgpu::TextureViewDimension::D2,
                            multisampled: false,
                        },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 1,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Sampler(
                            wgpu::SamplerBindingType::Filtering,
                        ),
                        count: None,
                    },
                ],
            });
        let picture = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("homeview pass bench picture"),
            layout: &layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&picture_view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&sampler),
                },
            ],
        });

        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("homeview pass bench shader"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let pipeline_layout =
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("homeview pass bench pipeline layout"),
                bind_group_layouts: &[&layout],
                push_constant_ranges: &[],
            });
        let pipeline = |label, entry_point, blend| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: "vs_main",
                    buffers: &[],
                },
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point,
                    targets: &[Some(wgpu::ColorTargetState {
                        format,
                        blend: Some(blend),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview: None,
            })
        };
        let opaque = pipeline(
            "homeview pass bench opaque",
            "fs_opaque",
            wgpu::BlendState::REPLACE,
        );
        let blend = pipeline(
            "homeview pass bench blend",
            "fs_blend",
            wgpu::BlendState::ALPHA_BLENDING,
        );

        let (width, height) = (size.0 as f32, size.1 as f32);
        let mut shadow_quad = quad::Batch::default();
        shadow_quad.add(
            rounded(
                [48.0, 48.0],
                [width - 96.0, height - 96.0],
                24.0,
                Color::from_rgba(0.0, 0.0, 0.0, 0.3),
                24.0,
            ),
            &Background::Color(Color::from_rgba(0.1, 0.1, 0.12, 0.9)),
        );
        let mut small_quads = quad::Batch::default();
        let columns = (width / 40.0).max(1.0) as usize;
        for i in 0..SMALL_QUADS {
            let (column, row) = (i % columns, i / columns);
            small_quads.add(
                rounded(
                    [column as f32 * 40.0 + 4.0, row as f32 * 40.0 + 4.0],
                    [32.0, 32.0],
                    8.0,
                    Color::TRANSPARENT,
                    0.0,
                ),
                &Background::Color(Color::from_rgba(0.9, 0.9, 0.9, 0.6)),
            );
        }

        let copy_buffer = |label, usage| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: COPY_BYTES * u64::from(COPIES),
                usage,
                mapped_at_creation: false,
            })
        };
        let copy_from = copy_buffer(
            "homeview pass bench copy source",
            wgpu::BufferUsages::COPY_SRC,
        );
        let copy_to = copy_buffer(
            "homeview pass bench copy target",
            wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::VERTEX,
        );

        Self {
            size,
            format,
            full,
            quarter,
            opaque,
            blend,
            picture,
            picture_layout: layout,
            sampler,
            shadow_quad,
            small_quads,
            copy_from,
            copy_to,
        }
    }
}

fn rounded(
    position: [f32; 2],
    size: [f32; 2],
    radius: f32,
    shadow: Color,
    shadow_blur: f32,
) -> Quad {
    Quad {
        position,
        size,
        border_color: color::pack(Color::TRANSPARENT),
        border_radius: [radius; 4],
        border_width: 0.0,
        shadow_color: color::pack(shadow),
        shadow_offset: [0.0, 8.0],
        shadow_blur_radius: shadow_blur,
    }
}

/// The running measurement.
pub(crate) struct PassBench {
    out: File,
    schedule: Vec<Kind>,
    segment: usize,
    started: Instant,
    frames: u32,
    at_start: Option<Counters>,
    /// Render time per frame of the last baseline segment, in ms.
    baseline_ms: Option<f64>,
    gpu: Option<Gpu>,
    segment_length: Duration,
}

impl PassBench {
    /// A measurement when `HOMEVIEW_PASS_BENCH` names a file that can be written, else `None`.
    pub(crate) fn from_env() -> Option<Self> {
        let path = PathBuf::from(std::env::var_os("HOMEVIEW_PASS_BENCH")?);
        let segment_length = std::env::var("HOMEVIEW_PASS_BENCH_SECS")
            .ok()
            .and_then(|secs| secs.parse().ok())
            .map_or(SEGMENT, Duration::from_secs);
        let mut out = match File::create(&path) {
            Ok(out) => out,
            Err(error) => {
                log::warn!("Pass bench: cannot write {}: {error}", path.display());
                return None;
            }
        };
        let _ = writeln!(
            out,
            "# pass bench: {PASSES} extra passes ({COPIES} copies of {COPY_BYTES} bytes) per frame, {} s segments, counters from {GPU_STATS}{}",
            segment_length.as_secs(),
            if Counters::read().is_some() { "" } else { " (UNREADABLE)" }
        );
        let _ = writeln!(
            out,
            "kind\tper_frame\tframes\tsecs\tfps\trender_jobs\trender_ms\tbin_jobs\tbin_ms\trender_ms_per_frame\textra_ms_each"
        );
        log::info!("Pass bench: writing to {}", path.display());
        Some(Self {
            out,
            schedule: schedule(),
            segment: 0,
            started: Instant::now(),
            frames: 0,
            at_start: Counters::read(),
            baseline_ms: None,
            gpu: None,
            segment_length,
        })
    }

    /// Adds this segment's extra passes to the frame being drawn. Call after the renderer has
    /// recorded the frame and before the encoder is submitted.
    pub(crate) fn after_frame(
        &mut self,
        engine: &mut Engine,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        frame: &wgpu::TextureView,
        format: wgpu::TextureFormat,
        size: (u32, u32),
    ) {
        if self.started.elapsed() >= self.segment_length {
            self.finish_segment();
        }
        let Some(&kind) = self.schedule.get(self.segment) else {
            return;
        };
        self.frames += 1;
        if kind == Kind::Baseline {
            return;
        }

        if self
            .gpu
            .as_ref()
            .map_or(true, |gpu| gpu.size != size || gpu.format != format)
        {
            self.gpu = Some(Gpu::new(device, queue, format, size));
        }
        let Some(gpu) = self.gpu.as_ref() else {
            return;
        };

        if kind == Kind::BufferCopies {
            for i in 0..u64::from(COPIES) {
                encoder.copy_buffer_to_buffer(
                    &gpu.copy_from,
                    i * COPY_BYTES,
                    &gpu.copy_to,
                    i * COPY_BYTES,
                    COPY_BYTES,
                );
            }
            return;
        }

        let quads = match kind {
            Kind::LoadIcedShadowQuad => Some(&gpu.shadow_quad),
            Kind::LoadIcedSmallQuads => Some(&gpu.small_quads),
            _ => None,
        };
        // The renderer has prepared its own quad layers for this frame; ours comes after them.
        let quad_layer = engine.quad_pipeline.prepared_layers();
        if let Some(quads) = quads {
            engine.quad_pipeline.prepare(
                device,
                encoder,
                &mut engine.staging_belt,
                quads,
                Transformation::orthographic(size.0, size.1),
                1.0,
            );
        }

        // A fresh binding of the frame for every pass, so each one makes the driver convert
        // the frame again, as separate captures do. Nothing to measure when it cannot be read.
        let frame_bindings: Vec<wgpu::BindGroup> = if kind == Kind::ClearSampleFrame {
            if !engine.frame_readable {
                return;
            }
            (0..PASSES)
                .map(|_| {
                    device.create_bind_group(&wgpu::BindGroupDescriptor {
                        label: Some("homeview pass bench frame"),
                        layout: &gpu.picture_layout,
                        entries: &[
                            wgpu::BindGroupEntry {
                                binding: 0,
                                resource: wgpu::BindingResource::TextureView(
                                    frame,
                                ),
                            },
                            wgpu::BindGroupEntry {
                                binding: 1,
                                resource: wgpu::BindingResource::Sampler(
                                    &gpu.sampler,
                                ),
                            },
                        ],
                    })
                })
                .collect()
        } else {
            Vec::new()
        };

        for index in 0..PASSES as usize {
            let (view, load, store) = match kind {
                Kind::Baseline | Kind::BufferCopies => return,
                Kind::ClearOnly
                | Kind::ClearOpaque
                | Kind::ClearSampleFrame
                | Kind::ClearBlendTextured => (&gpu.full, CLEAR, wgpu::StoreOp::Store),
                Kind::ClearBlendTexturedDiscard => {
                    (&gpu.full, CLEAR, wgpu::StoreOp::Discard)
                }
                Kind::LoadEmpty
                | Kind::LoadBlendTextured
                | Kind::LoadTinyScissored
                | Kind::LoadIcedShadowQuad
                | Kind::LoadIcedSmallQuads => {
                    (&gpu.full, wgpu::LoadOp::Load, wgpu::StoreOp::Store)
                }
                Kind::QuarterClearBlendTextured => {
                    (&gpu.quarter, CLEAR, wgpu::StoreOp::Store)
                }
                Kind::FrameLoadEmpty | Kind::FrameLoadBlendTextured => {
                    (frame, wgpu::LoadOp::Load, wgpu::StoreOp::Store)
                }
            };
            // Counted like every other pass, so `--bench` shows the extra passes too.
            crate::bench::pass_named("pass bench");
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("homeview pass bench"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view,
                    resolve_target: None,
                    ops: wgpu::Operations { load, store },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
            });
            match kind {
                Kind::ClearOpaque => {
                    pass.set_pipeline(&gpu.opaque);
                    pass.set_bind_group(0, &gpu.picture, &[]);
                    pass.draw(0..3, 0..1);
                }
                Kind::ClearBlendTextured
                | Kind::LoadBlendTextured
                | Kind::ClearBlendTexturedDiscard
                | Kind::QuarterClearBlendTextured
                | Kind::FrameLoadBlendTextured => {
                    pass.set_pipeline(&gpu.blend);
                    pass.set_bind_group(0, &gpu.picture, &[]);
                    pass.draw(0..3, 0..1);
                }
                Kind::ClearSampleFrame => {
                    pass.set_pipeline(&gpu.blend);
                    pass.set_bind_group(0, &frame_bindings[index], &[]);
                    pass.draw(0..3, 0..1);
                }
                Kind::LoadTinyScissored => {
                    pass.set_scissor_rect(
                        size.0.saturating_sub(200) / 2,
                        size.1.saturating_sub(200) / 2,
                        200.min(size.0),
                        200.min(size.1),
                    );
                    pass.set_pipeline(&gpu.blend);
                    pass.set_bind_group(0, &gpu.picture, &[]);
                    pass.draw(0..3, 0..1);
                }
                Kind::LoadIcedShadowQuad | Kind::LoadIcedSmallQuads => {
                    if let Some(quads) = quads {
                        engine.quad_pipeline.render(
                            quad_layer,
                            Rectangle {
                                x: 0,
                                y: 0,
                                width: size.0,
                                height: size.1,
                            },
                            quads,
                            &mut pass,
                        );
                    }
                }
                Kind::Baseline
                | Kind::BufferCopies
                | Kind::ClearOnly
                | Kind::LoadEmpty
                | Kind::FrameLoadEmpty => {}
            }
        }
    }

    /// Writes the line for the segment that just ended and starts the next one. Exits the
    /// program after the last.
    fn finish_segment(&mut self) {
        let now = Counters::read();
        let secs = self.started.elapsed().as_secs_f64();
        let kind = self.schedule.get(self.segment).copied();
        if let Some(kind) = kind {
            let passes = kind.per_frame();
            let frames = self.frames.max(1);
            let (render_jobs, render_ms, bin_jobs, bin_ms) = match (self.at_start, now) {
                (Some(a), Some(b)) => (
                    b.render_jobs.saturating_sub(a.render_jobs),
                    b.render_ns.saturating_sub(a.render_ns) as f64 / 1e6,
                    b.bin_jobs.saturating_sub(a.bin_jobs),
                    b.bin_ns.saturating_sub(a.bin_ns) as f64 / 1e6,
                ),
                _ => (0, f64::NAN, 0, f64::NAN),
            };
            let per_frame = render_ms / f64::from(frames);
            let extra = match (kind, self.baseline_ms) {
                (Kind::Baseline, _) | (_, None) => f64::NAN,
                (_, Some(base)) => (per_frame - base) / f64::from(passes),
            };
            if kind == Kind::Baseline {
                self.baseline_ms = Some(per_frame);
            }
            let _ = writeln!(
                self.out,
                "{kind:?}\t{passes}\t{frames}\t{secs:.2}\t{:.2}\t{render_jobs}\t{render_ms:.1}\t{bin_jobs}\t{bin_ms:.1}\t{per_frame:.3}\t{extra:.3}",
                f64::from(frames) / secs,
            );
            let _ = self.out.flush();
        }

        self.segment += 1;
        self.frames = 0;
        self.started = Instant::now();
        self.at_start = now;
        if self.segment >= self.schedule.len() {
            let _ = writeln!(self.out, "# done");
            let _ = self.out.flush();
            log::info!("Pass bench: done");
            std::process::exit(0);
        }
    }
}

const CLEAR: wgpu::LoadOp<wgpu::Color> = wgpu::LoadOp::Clear(wgpu::Color::BLACK);

/// Kinds of drawing a measuring run can leave out, to see what each costs on the chip.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Skip {
    pub quads: bool,
    pub meshes: bool,
    pub primitives: bool,
    pub images: bool,
    pub text: bool,
}

/// What `HOMEVIEW_DRAW_SKIP` (a comma-separated list of `quads`, `meshes`, `primitives`,
/// `images`, `text`) asks to leave out. Read once; without the variable nothing is left out.
/// Measuring only: pictures are wrong while it is set.
pub(crate) fn skip() -> Skip {
    static SKIP: std::sync::OnceLock<Skip> = std::sync::OnceLock::new();
    *SKIP.get_or_init(|| {
        let skip = std::env::var("HOMEVIEW_DRAW_SKIP")
            .map(|list| parse_skip(&list))
            .unwrap_or_default();
        if skip != Skip::default() {
            log::warn!("Measuring run: leaving out {skip:?}");
        }
        skip
    })
}

fn parse_skip(list: &str) -> Skip {
    let has = |name| list.split(',').any(|part| part.trim() == name);
    Skip {
        quads: has("quads"),
        meshes: has("meshes"),
        primitives: has("primitives"),
        images: has("images"),
        text: has("text"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_counters_are_read_from_the_kernel_table() {
        let text = "queue\ttimestamp\tjobs\truntime\n\
                    bin\t427126546296\t95535\t7521545230\n\
                    render\t427126546296\t95535\t290266658523\n\
                    tfu\t427126546296\t3\t324426\n";
        assert_eq!(
            Counters::parse(text),
            Some(Counters {
                bin_jobs: 95535,
                bin_ns: 7_521_545_230,
                render_jobs: 95535,
                render_ns: 290_266_658_523,
            })
        );
        assert_eq!(Counters::parse("queue\ttimestamp\tjobs\truntime\n"), None);
    }

    #[test]
    fn a_skip_list_names_the_kinds_left_out() {
        assert_eq!(parse_skip(""), Skip::default());
        assert_eq!(
            parse_skip("quads, text"),
            Skip {
                quads: true,
                text: true,
                ..Skip::default()
            }
        );
    }

    #[test]
    fn every_measured_kind_sits_between_two_baselines() {
        let list = schedule();
        assert_eq!(list.len(), MEASURED.len() * 2 + 1);
        for (i, kind) in list.iter().enumerate() {
            assert_eq!(*kind == Kind::Baseline, i % 2 == 0, "{list:?}");
        }
    }
}
