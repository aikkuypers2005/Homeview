use crate::core::alignment;
use crate::core::{Rectangle, Size, Transformation};
use crate::graphics::cache;
use crate::graphics::color;
use crate::graphics::text::cache::{self as text_cache, Cache as BufferCache};
use crate::graphics::text::{font_system, to_color, Editor, Paragraph};

use rustc_hash::FxHashMap;
use std::collections::hash_map;
use std::rc::{self, Rc};
use std::sync::atomic::{self, AtomicU64};
use std::sync::Arc;

pub use crate::graphics::Text;

const COLOR_MODE: glyphon::ColorMode = if color::GAMMA_CORRECTION {
    glyphon::ColorMode::Accurate
} else {
    glyphon::ColorMode::Web
};

pub type Batch = Vec<Item>;

#[derive(Debug)]
pub enum Item {
    Group {
        transformation: Transformation,
        text: Vec<Text>,
    },
    Cached {
        transformation: Transformation,
        cache: Cache,
    },
}

#[derive(Debug, Clone)]
pub struct Cache {
    id: Id,
    group: cache::Group,
    text: Rc<[Text]>,
    version: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Id(u64);

impl Cache {
    pub fn new(group: cache::Group, text: Vec<Text>) -> Option<Self> {
        static NEXT_ID: AtomicU64 = AtomicU64::new(0);

        if text.is_empty() {
            return None;
        }

        Some(Self {
            id: Id(NEXT_ID.fetch_add(1, atomic::Ordering::Relaxed)),
            group,
            text: Rc::from(text),
            version: 0,
        })
    }

    pub fn update(&mut self, text: Vec<Text>) {
        if self.text.is_empty() && text.is_empty() {
            return;
        }

        self.text = Rc::from(text);
        self.version += 1;
    }
}

struct Upload {
    renderer: glyphon::TextRenderer,
    buffer_cache: BufferCache,
    transformation: Transformation,
    version: usize,
    group_version: usize,
    // Homeview: frame index when `renderer.prepare` last ran, so a same-frame re-prepare
    // never calls `StagingBelt::recall()` on an unsubmitted command encoder.
    last_prepared_frame: Option<u64>,
    text: rc::Weak<[Text]>,
    _atlas: rc::Weak<()>,
}

#[derive(Default)]
pub struct Storage {
    groups: FxHashMap<cache::Group, Group>,
    uploads: FxHashMap<Id, Upload>,
    frame: u64,
}

struct Group {
    atlas: glyphon::TextAtlas,
    version: usize,
    should_trim: bool,
    handle: Rc<()>, // Keeps track of active uploads
}

impl Storage {
    pub fn new() -> Self {
        Self::default()
    }

    fn get(&self, cache: &Cache) -> Option<(&glyphon::TextAtlas, &Upload)> {
        if cache.text.is_empty() {
            return None;
        }

        self.groups
            .get(&cache.group)
            .map(|group| &group.atlas)
            .zip(self.uploads.get(&cache.id))
    }

    fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        viewport: &glyphon::Viewport,
        encoder: &mut wgpu::CommandEncoder,
        format: wgpu::TextureFormat,
        state: &glyphon::Cache,
        swash_cache: &mut glyphon::SwashCache,
        cache: &Cache,
        new_transformation: Transformation,
        bounds: Rectangle,
    ) {
        let group_count = self.groups.len();

        let group = self.groups.entry(cache.group).or_insert_with(|| {
            log::debug!(
                "New text atlas: {:?} (total: {})",
                cache.group,
                group_count + 1
            );

            Group {
                atlas: glyphon::TextAtlas::with_color_mode(
                    device, queue, state, format, COLOR_MODE,
                ),
                version: 0,
                should_trim: false,
                handle: Rc::new(()),
            }
        });

        match self.uploads.entry(cache.id) {
            hash_map::Entry::Occupied(entry) => {
                let upload = entry.into_mut();

                if upload.version != cache.version
                    || upload.group_version != group.version
                    || upload.transformation != new_transformation
                {
                    if !cache.text.is_empty() {
                        // Homeview: never call `prepare` twice on the same `TextRenderer`
                        // before `queue.submit()`, or `StagingBelt::recall()` maps a chunk
                        // still referenced by the open command encoder.
                        if upload.last_prepared_frame == Some(self.frame) {
                            upload.renderer = glyphon::TextRenderer::new(
                                &mut group.atlas,
                                device,
                                wgpu::MultisampleState::default(),
                                None,
                            );
                        }
                        let _ = prepare(
                            device,
                            queue,
                            viewport,
                            encoder,
                            &mut upload.renderer,
                            &mut group.atlas,
                            &mut upload.buffer_cache,
                            swash_cache,
                            &cache.text,
                            bounds,
                            new_transformation,
                        );
                        upload.last_prepared_frame = Some(self.frame);
                    }

                    // Only trim if glyphs have changed
                    group.should_trim =
                        group.should_trim || upload.version != cache.version;

                    upload.text = Rc::downgrade(&cache.text);
                    upload.version = cache.version;
                    upload.group_version = group.version;
                    upload.transformation = new_transformation;

                    upload.buffer_cache.trim();
                }
            }
            hash_map::Entry::Vacant(entry) => {
                let mut renderer = glyphon::TextRenderer::new(
                    &mut group.atlas,
                    device,
                    wgpu::MultisampleState::default(),
                    None,
                );

                let mut buffer_cache = BufferCache::new();
                let mut last_prepared_frame = None;

                if !cache.text.is_empty() {
                    let _ = prepare(
                        device,
                        queue,
                        viewport,
                        encoder,
                        &mut renderer,
                        &mut group.atlas,
                        &mut buffer_cache,
                        swash_cache,
                        &cache.text,
                        bounds,
                        new_transformation,
                    );
                    last_prepared_frame = Some(self.frame);
                }

                let _ = entry.insert(Upload {
                    renderer,
                    buffer_cache,
                    transformation: new_transformation,
                    version: 0,
                    group_version: group.version,
                    last_prepared_frame,
                    text: Rc::downgrade(&cache.text),
                    _atlas: Rc::downgrade(&group.handle),
                });

                group.should_trim = cache.group.is_singleton();

                log::debug!(
                    "New text upload: {} (total: {})",
                    cache.id.0,
                    self.uploads.len()
                );
            }
        }
    }

    pub fn trim(&mut self) {
        self.uploads
            .retain(|_id, upload| upload.text.strong_count() > 0);

        self.groups.retain(|id, group| {
            let active_uploads = Rc::weak_count(&group.handle);

            if active_uploads == 0 {
                log::debug!("Dropping text atlas: {id:?}");

                return false;
            }

            if group.should_trim {
                log::trace!("Trimming text atlas: {id:?}");

                group.atlas.trim();
                group.should_trim = false;

                // We only need to worry about glyph fighting
                // when the atlas may be shared by multiple
                // uploads.
                if !id.is_singleton() {
                    log::debug!(
                        "Invalidating text atlas: {id:?} \
                        (uploads: {active_uploads})"
                    );

                    group.version += 1;
                }
            }

            true
        });

        self.frame = self.frame.wrapping_add(1);
    }
}

pub struct Viewport(glyphon::Viewport);

impl Viewport {
    pub fn update(&mut self, queue: &wgpu::Queue, resolution: Size<u32>) {
        self.0.update(
            queue,
            glyphon::Resolution {
                width: resolution.width,
                height: resolution.height,
            },
        );
    }
}

/// Homeview: trim the shaped `BufferCache` periodically rather than every frame, so `fill_text`
/// buffers stay warm across screen switches while memory stays bounded over long uptime.
const BUFFER_CACHE_TRIM_FRAMES: u32 = 600;

/// Homeview: pre-grow the monochrome mask atlas to 2048×2048 (4 MB R8Unorm) once before the
/// first real glyph is cached. `glyphon` starts at 256×256 and doubles by re-rasterizing and
/// re-uploading every cached glyph in `glyph_cache` (200–600 ms stalls on the Pi 4). Growing
/// on an empty atlas with one wide, thin glyph pays zero re-rasterizations (~1–2 ms at boot)
/// and holds every Homeview screen warm at once.
const TARGET_MASK_ATLAS_SIZE: u32 = 2048;

#[allow(missing_debug_implementations)]
pub struct Pipeline {
    state: glyphon::Cache,
    format: wgpu::TextureFormat,
    atlas: glyphon::TextAtlas,
    renderers: Vec<glyphon::TextRenderer>,
    prepare_layer: usize,
    cache: BufferCache,
    // Homeview: reused across layers and frames instead of allocating a fresh SwashCache per layer.
    swash_cache: glyphon::SwashCache,
    // Homeview: frames since `self.cache.trim()` last ran.
    frames_since_cache_trim: u32,
    // Homeview: whether the mask atlas has been pre-grown to `TARGET_MASK_ATLAS_SIZE`.
    atlas_pregrown: bool,
}

impl Pipeline {
    pub fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        format: wgpu::TextureFormat,
    ) -> Self {
        let state = glyphon::Cache::new(device);
        let atlas = glyphon::TextAtlas::with_color_mode(
            device, queue, &state, format, COLOR_MODE,
        );

        Pipeline {
            state,
            format,
            renderers: Vec::new(),
            atlas,
            prepare_layer: 0,
            cache: BufferCache::new(),
            swash_cache: glyphon::SwashCache::new(),
            frames_since_cache_trim: 0,
            atlas_pregrown: false,
        }
    }

    /// Homeview: returns `false` if the shared glyph atlas hit `AtlasFull`, signalling
    /// `Renderer::prepare` to trim unused glyphs and re-prepare all text layers of this frame
    /// from layer 0 so no earlier layer keeps stale atlas coordinates.
    pub fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        viewport: &Viewport,
        encoder: &mut wgpu::CommandEncoder,
        storage: &mut Storage,
        batch: &Batch,
        layer_bounds: Rectangle,
        layer_transformation: Transformation,
    ) -> bool {
        if !self.atlas_pregrown {
            self.atlas_pregrown = true;
            self.pregrow_mask_atlas(device, queue, viewport, encoder);
        }

        for item in batch {
            match item {
                Item::Group {
                    transformation,
                    text,
                } => {
                    if self.renderers.len() <= self.prepare_layer {
                        self.renderers.push(glyphon::TextRenderer::new(
                            &mut self.atlas,
                            device,
                            wgpu::MultisampleState::default(),
                            None,
                        ));
                    }

                    let renderer = &mut self.renderers[self.prepare_layer];
                    let result = prepare(
                        device,
                        queue,
                        &viewport.0,
                        encoder,
                        renderer,
                        &mut self.atlas,
                        &mut self.cache,
                        &mut self.swash_cache,
                        text,
                        layer_bounds * layer_transformation,
                        layer_transformation * *transformation,
                    );

                    match result {
                        Ok(()) => {
                            self.prepare_layer += 1;
                        }
                        Err(glyphon::PrepareError::AtlasFull) => {
                            return false;
                        }
                    }
                }
                Item::Cached {
                    transformation,
                    cache,
                } => {
                    storage.prepare(
                        device,
                        queue,
                        &viewport.0,
                        encoder,
                        self.format,
                        &self.state,
                        &mut self.swash_cache,
                        cache,
                        layer_transformation * *transformation,
                        layer_bounds * layer_transformation,
                    );
                }
            }
        }

        true
    }

    /// Homeview: pre-grow the monochrome mask atlas to `TARGET_MASK_ATLAS_SIZE` before any
    /// real glyphs are cached so `InnerAtlas::grow` runs with 0 glyphs to re-rasterize.
    fn pregrow_mask_atlas(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        viewport: &Viewport,
        encoder: &mut wgpu::CommandEncoder,
    ) {
        let target = TARGET_MASK_ATLAS_SIZE
            .min(device.limits().max_texture_dimension_2d);
        if target <= 256 {
            return;
        }

        let mut font_system = font_system().write().expect("Write font system");
        let font_system = font_system.raw();
        let Some((buffer, ch, w, h, font_size)) =
            build_pregrow_buffer(font_system, &mut self.swash_cache, target)
        else {
            return;
        };

        if self.renderers.is_empty() {
            self.renderers.push(glyphon::TextRenderer::new(
                &mut self.atlas,
                device,
                wgpu::MultisampleState::default(),
                None,
            ));
        }

        // Clipped completely off-screen (`bounds: 0..0`, `left: -10_000`) so glyphon grows
        // the atlas and caches the single strip, then exits with 0 vertices and 0 encoder ops.
        let _ = self.renderers[0].prepare(
            device,
            queue,
            encoder,
            font_system,
            &mut self.atlas,
            &viewport.0,
            [glyphon::TextArea {
                buffer: &buffer,
                left: -10_000.0,
                top: -10_000.0,
                scale: 1.0,
                bounds: glyphon::TextBounds {
                    left: 0,
                    top: 0,
                    right: 0,
                    bottom: 0,
                },
                default_color: glyphon::Color::rgb(0, 0, 0),
            }],
            &mut self.swash_cache,
        );
        // Mark the temporary glyph evictable so its shelf is reclaimed if the atlas ever fills.
        self.atlas.trim();
        log::debug!(
            "Pre-grew text mask atlas to {target}x{target} using '{ch}' ({w}x{h} at {font_size:.1}px)"
        );
    }

    /// Homeview: called only when `prepare` hit `AtlasFull` (at the device's max texture size).
    /// Drops Pass 1's `TextRenderer`s so retry allocates fresh ones and never calls
    /// `StagingBelt::recall()` / `map_async()` on staging chunks still referenced by the open,
    /// unsubmitted `CommandEncoder` (which would panic in `Queue::submit` with "Buffer is still
    /// mapped"). Clears `glyphs_in_use` so LRU eviction can reclaim space and resets
    /// `prepare_layer` so every text layer of this frame re-prepares cleanly from layer 0.
    pub(crate) fn trim_atlas_and_reset(&mut self) {
        log::warn!(
            "Text atlas full; trimming unused glyphs and re-preparing frame"
        );
        self.renderers.clear();
        self.atlas.trim();
        self.swash_cache.image_cache.clear();
        self.swash_cache.outline_command_cache.clear();
        self.prepare_layer = 0;
    }

    /// Homeview: fallback if `trim_atlas_and_reset` still hits `AtlasFull` (e.g. fragmented
    /// `etagere` shelves at max texture size): drops Pass 2's renderers and builds a fresh
    /// unfragmented atlas so the frame can always render without blank text or panics.
    pub(crate) fn recreate_atlas_and_reset(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
    ) {
        log::warn!(
            "Text atlas still full after trim; recreating fresh text atlas"
        );
        self.renderers.clear();
        self.atlas = glyphon::TextAtlas::with_color_mode(
            device,
            queue,
            &self.state,
            self.format,
            COLOR_MODE,
        );
        self.atlas_pregrown = false;
        self.swash_cache.image_cache.clear();
        self.swash_cache.outline_command_cache.clear();
        self.prepare_layer = 0;
    }

    pub fn render<'a>(
        &'a self,
        viewport: &'a Viewport,
        storage: &'a Storage,
        start: usize,
        batch: &'a Batch,
        bounds: Rectangle<u32>,
        render_pass: &mut wgpu::RenderPass<'a>,
    ) -> usize {
        let mut layer_count = 0;

        render_pass.set_scissor_rect(
            bounds.x,
            bounds.y,
            bounds.width,
            bounds.height,
        );

        for item in batch {
            match item {
                Item::Group { .. } => {
                    let renderer = &self.renderers[start + layer_count];

                    crate::bench::draw(); // Homeview: counted for `--bench`.
                    renderer
                        .render(&self.atlas, &viewport.0, render_pass)
                        .expect("Render text");

                    layer_count += 1;
                }
                Item::Cached { cache, .. } => {
                    if let Some((atlas, upload)) = storage.get(cache) {
                        crate::bench::draw(); // Homeview: counted for `--bench`.
                        upload
                            .renderer
                            .render(atlas, &viewport.0, render_pass)
                            .expect("Render cached text");
                    }
                }
            }
        }

        layer_count
    }

    pub fn create_viewport(&self, device: &wgpu::Device) -> Viewport {
        Viewport(glyphon::Viewport::new(device, &self.state))
    }

    pub fn end_frame(&mut self) {
        // Homeview: the monochrome mask atlas is pre-grown to 2048x2048 on an empty atlas
        // before the first real glyph is cached. Calling `self.atlas.trim()` here only clears
        // `glyphs_in_use` (never evicting cached glyphs while free space exists), so every
        // screen stays resident in the 4 MB atlas without mid-session `grow()` re-rasterization
        // stalls, and if 2048x2048 ever fills over long uptime, glyphon's LRU evicts only the
        // oldest unused glyphs in microseconds.
        self.atlas.trim();

        // Keep `BufferCache` warm across screen switches too, trimming periodically so memory
        // stays bounded over long uptime.
        self.frames_since_cache_trim += 1;
        if self.frames_since_cache_trim >= BUFFER_CACHE_TRIM_FRAMES {
            self.cache.trim();
            self.frames_since_cache_trim = 0;
        }

        self.prepare_layer = 0;
    }
}

fn prepare(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    viewport: &glyphon::Viewport,
    encoder: &mut wgpu::CommandEncoder,
    renderer: &mut glyphon::TextRenderer,
    atlas: &mut glyphon::TextAtlas,
    buffer_cache: &mut BufferCache,
    swash_cache: &mut glyphon::SwashCache,
    sections: &[Text],
    layer_bounds: Rectangle,
    layer_transformation: Transformation,
) -> Result<(), glyphon::PrepareError> {
    let mut font_system = font_system().write().expect("Write font system");
    let font_system = font_system.raw();

    enum Allocation {
        Paragraph(Paragraph),
        Editor(Editor),
        Cache(text_cache::KeyHash),
        Raw(Arc<glyphon::Buffer>),
    }

    let allocations: Vec<_> = sections
        .iter()
        .map(|section| match section {
            Text::Paragraph { paragraph, .. } => {
                paragraph.upgrade().map(Allocation::Paragraph)
            }
            Text::Editor { editor, .. } => {
                editor.upgrade().map(Allocation::Editor)
            }
            Text::Cached {
                content,
                bounds,
                size,
                line_height,
                font,
                shaping,
                ..
            } => {
                let (key, _) = buffer_cache.allocate(
                    font_system,
                    text_cache::Key {
                        content,
                        size: f32::from(*size),
                        line_height: f32::from(*line_height),
                        font: *font,
                        bounds: Size {
                            width: bounds.width,
                            height: bounds.height,
                        },
                        shaping: *shaping,
                    },
                );

                Some(Allocation::Cache(key))
            }
            Text::Raw { raw, .. } => raw.buffer.upgrade().map(Allocation::Raw),
        })
        .collect();

    let text_areas = sections.iter().zip(allocations.iter()).filter_map(
        |(section, allocation)| {
            let (
                buffer,
                bounds,
                horizontal_alignment,
                vertical_alignment,
                color,
                clip_bounds,
                transformation,
            ) = match section {
                Text::Paragraph {
                    position,
                    color,
                    clip_bounds,
                    transformation,
                    ..
                } => {
                    use crate::core::text::Paragraph as _;

                    let Some(Allocation::Paragraph(paragraph)) = allocation
                    else {
                        return None;
                    };

                    (
                        paragraph.buffer(),
                        Rectangle::new(*position, paragraph.min_bounds()),
                        paragraph.horizontal_alignment(),
                        paragraph.vertical_alignment(),
                        *color,
                        *clip_bounds,
                        *transformation,
                    )
                }
                Text::Editor {
                    position,
                    color,
                    clip_bounds,
                    transformation,
                    ..
                } => {
                    use crate::core::text::Editor as _;

                    let Some(Allocation::Editor(editor)) = allocation else {
                        return None;
                    };

                    (
                        editor.buffer(),
                        Rectangle::new(*position, editor.bounds()),
                        alignment::Horizontal::Left,
                        alignment::Vertical::Top,
                        *color,
                        *clip_bounds,
                        *transformation,
                    )
                }
                Text::Cached {
                    bounds,
                    horizontal_alignment,
                    vertical_alignment,
                    color,
                    clip_bounds,
                    ..
                } => {
                    let Some(Allocation::Cache(key)) = allocation else {
                        return None;
                    };

                    let entry =
                        buffer_cache.get(key).expect("Get cached buffer");

                    (
                        &entry.buffer,
                        Rectangle::new(bounds.position(), entry.min_bounds),
                        *horizontal_alignment,
                        *vertical_alignment,
                        *color,
                        *clip_bounds,
                        Transformation::IDENTITY,
                    )
                }
                Text::Raw {
                    raw,
                    transformation,
                } => {
                    let Some(Allocation::Raw(buffer)) = allocation else {
                        return None;
                    };

                    let (width, height) = buffer.size();

                    (
                        buffer.as_ref(),
                        Rectangle::new(
                            raw.position,
                            Size::new(
                                width.unwrap_or(layer_bounds.width),
                                height.unwrap_or(layer_bounds.height),
                            ),
                        ),
                        alignment::Horizontal::Left,
                        alignment::Vertical::Top,
                        raw.color,
                        raw.clip_bounds,
                        *transformation,
                    )
                }
            };

            let bounds = bounds * transformation * layer_transformation;

            let left = match horizontal_alignment {
                alignment::Horizontal::Left => bounds.x,
                alignment::Horizontal::Center => bounds.x - bounds.width / 2.0,
                alignment::Horizontal::Right => bounds.x - bounds.width,
            };

            let top = match vertical_alignment {
                alignment::Vertical::Top => bounds.y,
                alignment::Vertical::Center => bounds.y - bounds.height / 2.0,
                alignment::Vertical::Bottom => bounds.y - bounds.height,
            };

            let clip_bounds = layer_bounds.intersection(
                &(clip_bounds * transformation * layer_transformation),
            )?;

            Some(glyphon::TextArea {
                buffer,
                left,
                top,
                scale: transformation.scale_factor()
                    * layer_transformation.scale_factor(),
                bounds: glyphon::TextBounds {
                    left: clip_bounds.x as i32,
                    top: clip_bounds.y as i32,
                    right: (clip_bounds.x + clip_bounds.width) as i32,
                    bottom: (clip_bounds.y + clip_bounds.height) as i32,
                },
                default_color: to_color(color),
            })
        },
    );

    renderer.prepare(
        device,
        queue,
        encoder,
        font_system,
        atlas,
        viewport,
        text_areas,
        swash_cache,
    )
}

/// Homeview: builds a single wide, thin ASCII glyph buffer whose rasterized extent lies in
/// `(target / 2, target]`, forcing `glyphon`'s mask atlas to double straight to `target`
/// before any real glyphs exist to re-rasterize.
fn build_pregrow_buffer(
    font_system: &mut glyphon::FontSystem,
    swash_cache: &mut glyphon::SwashCache,
    target: u32,
) -> Option<(glyphon::Buffer, &'static str, u32, u32, f32)> {
    let min_dim = target / 2;
    let desired = min_dim + (target / 16).max(16);

    for ch in ["_", "-", "M"] {
        let mut probe = glyphon::Buffer::new(
            font_system,
            glyphon::Metrics::new(100.0, 120.0),
        );
        probe.set_size(font_system, Some(4096.0), Some(4096.0));
        probe.set_text(
            font_system,
            ch,
            glyphon::Attrs::new(),
            glyphon::Shaping::Basic,
        );
        probe.shape_until_scroll(font_system, false);

        let dim = probe
            .layout_runs()
            .next()
            .and_then(|run| run.glyphs.first())
            .and_then(|g| {
                swash_cache.get_image_uncached(
                    font_system,
                    g.physical((0.0, 0.0), 1.0).cache_key,
                )
            })
            .map(|img| img.placement.width.max(img.placement.height))
            .unwrap_or(0);

        if dim == 0 {
            continue;
        }

        let mut font_size =
            (100.0 * desired as f32 / dim as f32).clamp(1.0, 8192.0);
        for _ in 0..3 {
            let mut buf = glyphon::Buffer::new(
                font_system,
                glyphon::Metrics::new(font_size, font_size * 1.25),
            );
            buf.set_size(font_system, Some(8192.0), Some(8192.0));
            buf.set_text(
                font_system,
                ch,
                glyphon::Attrs::new(),
                glyphon::Shaping::Basic,
            );
            buf.shape_until_scroll(font_system, false);

            let dims = buf
                .layout_runs()
                .next()
                .and_then(|run| run.glyphs.first())
                .and_then(|g| {
                    swash_cache.get_image_uncached(
                        font_system,
                        g.physical((0.0, 0.0), 1.0).cache_key,
                    )
                })
                .map(|img| (img.placement.width, img.placement.height));

            let Some((w, h)) = dims else {
                break;
            };
            let biggest = w.max(h);
            if biggest > min_dim && biggest <= target {
                return Some((buf, ch, w, h, font_size));
            }
            if biggest > target {
                font_size *= 0.85;
            } else if biggest > 0 {
                font_size *= desired as f32 / biggest as f32;
            } else {
                break;
            }
        }
    }

    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pregrow_probe_picks_a_thin_glyph_strictly_between_half_and_target_atlas_size()
    {
        let mut fs = glyphon::FontSystem::new();
        let mut sc = glyphon::SwashCache::new();
        let (_, ch, w, h, _) =
            build_pregrow_buffer(&mut fs, &mut sc, TARGET_MASK_ATLAS_SIZE)
                .expect("system fonts should supply a pregrow glyph");
        let biggest = w.max(h);
        assert!(
            biggest > TARGET_MASK_ATLAS_SIZE / 2
                && biggest <= TARGET_MASK_ATLAS_SIZE,
            "'{ch}' measured {w}x{h}, outside ({}, {}]",
            TARGET_MASK_ATLAS_SIZE / 2,
            TARGET_MASK_ATLAS_SIZE
        );
        // Should stay a narrow strip (well under 500 KB) so rasterizing it at startup is ~1 ms.
        assert!(
            (w as u64) * (h as u64) < 500_000,
            "'{ch}' area {w}x{h} unexpectedly large"
        );
    }
}
