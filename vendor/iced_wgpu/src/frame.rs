//! Homeview extension: lets custom primitives read the frame drawn so far.
//!
//! Before each frame is drawn, the renderer puts a [`FrameSource`] into the primitive
//! [`Storage`](crate::primitive::Storage). A [`Primitive`](crate::Primitive) can fetch it in
//! `render` and sample the frame from a pass of its own, as long as that pass does not also
//! draw to the frame. This is what makes snapshots, fades and blur possible.
//!
//! See `PATCH.md` at the root of this crate for every line that differs from iced_wgpu 0.13.5.

use std::sync::atomic::{AtomicBool, Ordering};

use crate::primitive::Storage;

static WINDOW_FRAMES_READABLE: AtomicBool = AtomicBool::new(false);

/// Whether frames drawn to the window can be read.
///
/// False until the window's surface has been configured, and on graphics drivers that do not
/// allow sampling the surface (Direct3D 12 and OpenGL in wgpu 0.19).
pub fn window_frames_readable() -> bool {
    WINDOW_FRAMES_READABLE.load(Ordering::Relaxed)
}

pub(crate) fn set_window_frames_readable(readable: bool) {
    WINDOW_FRAMES_READABLE.store(readable, Ordering::Relaxed);
}

/// The frame being drawn, as something a shader can sample.
#[derive(Debug)]
pub struct FrameSource {
    /// Layout of [`bind_group`](Self::bind_group): binding 0 is the frame as a filterable 2D
    /// texture, binding 1 is [`sampler`](Self::sampler).
    pub layout: wgpu::BindGroupLayout,
    /// A linear, clamping sampler.
    pub sampler: wgpu::Sampler,
    /// The frame. `None` when the target of this frame cannot be read.
    pub bind_group: Option<wgpu::BindGroup>,
    /// Size of the frame in physical pixels.
    pub size: (u32, u32),
    /// Format of the frame.
    pub format: wgpu::TextureFormat,
}

/// Refreshes the [`FrameSource`] in `storage` for the frame about to be drawn to `frame`.
pub(crate) fn update(
    storage: &mut Storage,
    device: &wgpu::Device,
    frame: &wgpu::TextureView,
    readable: bool,
    size: (u32, u32),
    format: wgpu::TextureFormat,
) {
    if !storage.has::<FrameSource>() {
        let layout =
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("homeview frame source layout"),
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
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("homeview frame source sampler"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..wgpu::SamplerDescriptor::default()
        });
        storage.store(FrameSource {
            layout,
            sampler,
            bind_group: None,
            size,
            format,
        });
    }

    let Some(source) = storage.get_mut::<FrameSource>() else {
        return;
    };
    source.size = size;
    source.format = format;
    source.bind_group = readable.then(|| {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("homeview frame source"),
            layout: &source.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(frame),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&source.sampler),
                },
            ],
        })
    });
}
