//! Draw meshes of triangles.
mod msaa;

use crate::core::{Rectangle, Size, Transformation};
use crate::graphics::mesh::{self, Mesh};
use crate::graphics::Antialiasing;
use crate::Buffer;

use rustc_hash::FxHashMap;
use std::rc::{self, Rc};
use std::sync::atomic::{self, AtomicU64};

const INITIAL_INDEX_COUNT: usize = 1_000;
const INITIAL_VERTEX_COUNT: usize = 1_000;

/// Homeview: minimum element count for cached canvas mesh buffers (sized via power-of-two
/// rather than unconditionally allocating 1,000 vertices / 128 KB per small icon or bar).
const CACHED_MIN_ELEMENTS: usize = 64;

/// Homeview: bounds for recycling dropped cached canvas mesh layers so re-opening screens
/// like Weather or Settings reuses existing Vulkan buffers and bind groups with 0 allocations.
const MAX_SPARE_LAYERS: usize = 64;
const MAX_SPARE_BYTES: u64 = 1024 * 1024;

fn cached_capacity(needed: usize) -> usize {
    needed.next_power_of_two().max(CACHED_MIN_ELEMENTS)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct LayerCaps {
    index_bytes: u64,
    solid_vertex_bytes: u64,
    solid_uniform_bytes: u64,
    gradient_vertex_bytes: u64,
    gradient_uniform_bytes: u64,
}

impl LayerCaps {
    fn for_counts(count: &mesh::AttributeCount) -> Self {
        Self {
            index_bytes: (std::mem::size_of::<u32>() * count.indices) as u64,
            solid_vertex_bytes: if count.solids > 0 {
                (std::mem::size_of::<mesh::SolidVertex2D>()
                    * count.solid_vertices)
                    .max(1) as u64
            } else {
                0
            },
            solid_uniform_bytes: (std::mem::size_of::<Uniforms>()
                * count.solids) as u64,
            gradient_vertex_bytes: if count.gradients > 0 {
                (std::mem::size_of::<mesh::GradientVertex2D>()
                    * count.gradient_vertices)
                    .max(1) as u64
            } else {
                0
            },
            gradient_uniform_bytes: (std::mem::size_of::<Uniforms>()
                * count.gradients) as u64,
        }
    }

    fn has_solid(self) -> bool {
        self.solid_vertex_bytes > 0 || self.solid_uniform_bytes > 0
    }

    fn has_gradient(self) -> bool {
        self.gradient_vertex_bytes > 0 || self.gradient_uniform_bytes > 0
    }

    fn total_bytes(self) -> u64 {
        self.index_bytes
            + self.solid_vertex_bytes
            + self.solid_uniform_bytes
            + self.gradient_vertex_bytes
            + self.gradient_uniform_bytes
    }

    fn fits(self, needed: Self) -> bool {
        self.index_bytes >= needed.index_bytes
            && self.solid_vertex_bytes >= needed.solid_vertex_bytes
            && self.solid_uniform_bytes >= needed.solid_uniform_bytes
            && self.gradient_vertex_bytes >= needed.gradient_vertex_bytes
            && self.gradient_uniform_bytes >= needed.gradient_uniform_bytes
    }
}

fn should_pool_spare(
    current_count: usize,
    current_bytes: u64,
    layer_bytes: u64,
) -> bool {
    current_count < MAX_SPARE_LAYERS
        && current_bytes.saturating_add(layer_bytes) <= MAX_SPARE_BYTES
}

/// Homeview: picks the best recycled layer matching the needed solid/gradient kind.
/// Prefers the smallest spare that already fits without resizing, then falls back to the
/// largest spare of the same kind so solid-only and gradient-only pools stay disjoint.
fn pick_spare_index(spares: &[LayerCaps], needed: LayerCaps) -> Option<usize> {
    let want_solid = needed.has_solid();
    let want_gradient = needed.has_gradient();

    let mut best_fit: Option<(usize, u64)> = None;
    let mut best_same_kind: Option<(usize, u64)> = None;

    for (i, &caps) in spares.iter().enumerate() {
        if caps.has_solid() != want_solid
            || caps.has_gradient() != want_gradient
        {
            continue;
        }
        let bytes = caps.total_bytes();
        if caps.fits(needed) {
            if best_fit.is_none_or(|(_, best)| bytes < best) {
                best_fit = Some((i, bytes));
            }
        } else if best_same_kind.is_none_or(|(_, best)| bytes > best) {
            best_same_kind = Some((i, bytes));
        }
    }

    best_fit.or(best_same_kind).map(|(i, _)| i)
}

pub type Batch = Vec<Item>;

#[derive(Debug)]
pub enum Item {
    Group {
        transformation: Transformation,
        meshes: Vec<Mesh>,
    },
    Cached {
        transformation: Transformation,
        cache: Cache,
    },
}

#[derive(Debug, Clone)]
pub struct Cache {
    id: Id,
    batch: Rc<[Mesh]>,
    version: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Id(u64);

impl Cache {
    pub fn new(meshes: Vec<Mesh>) -> Option<Self> {
        static NEXT_ID: AtomicU64 = AtomicU64::new(0);

        if meshes.is_empty() {
            return None;
        }

        Some(Self {
            id: Id(NEXT_ID.fetch_add(1, atomic::Ordering::Relaxed)),
            batch: Rc::from(meshes),
            version: 0,
        })
    }

    pub fn update(&mut self, meshes: Vec<Mesh>) {
        self.batch = Rc::from(meshes);
        self.version += 1;
    }
}

/// Homeview: starting mesh indices of one cached canvas inside a shared GPU slab.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct MeshRange {
    index_start: usize,
    solid_start: usize,
    gradient_start: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct SlabId(usize);

fn add_attribute_counts(
    total: &mut mesh::AttributeCount,
    delta: &mesh::AttributeCount,
) {
    total.indices += delta.indices;
    total.solid_vertices += delta.solid_vertices;
    total.solids += delta.solids;
    total.gradient_vertices += delta.gradient_vertices;
    total.gradients += delta.gradients;
}

/// Homeview: abstracts the GPU backing layer of a shared cached-mesh slab so the full
/// batching, in-place update, transform-only update, and slab recycling logic is tested
/// directly without requiring a GPU device.
trait SlabLayer: Sized {
    type Ctx<'a>;

    fn new_for_count(
        ctx: &mut Self::Ctx<'_>,
        count: &mesh::AttributeCount,
    ) -> Self;

    fn caps(&self) -> LayerCaps;

    fn prepare_batch(
        &mut self,
        ctx: &mut Self::Ctx<'_>,
        entries: &[(&[Mesh], Transformation)],
        total_count: &mesh::AttributeCount,
    ) -> Vec<MeshRange>;

    fn update_uniforms(
        &mut self,
        ctx: &mut Self::Ctx<'_>,
        meshes: &[Mesh],
        transformation: Transformation,
        range: MeshRange,
    );
}

#[derive(Debug)]
struct Slab<L> {
    layer: L,
    /// Number of tracked `Upload` entries currently referencing this slab.
    /// Recycled into `spare_layers` when this reaches 0.
    live_count: usize,
}

#[derive(Debug)]
struct Upload {
    slab: SlabId,
    range: MeshRange,
    transformation: Transformation,
    version: usize,
    batch: rc::Weak<[Mesh]>,
}

#[derive(Debug)]
struct PendingUpload {
    cache: Cache,
    transformation: Transformation,
}

#[derive(Debug)]
struct SlabStorage<L> {
    uploads: FxHashMap<Id, Upload>,
    // Homeview: shared slabs holding one or more cached canvases uploaded together,
    // indexed by SlabId and reused through `free_slab_ids`.
    slabs: Vec<Option<Slab<L>>>,
    free_slab_ids: Vec<usize>,
    // Homeview: newly seen or detached cached canvases queued during a frame's `prepare`
    // passes and flushed once into a single slab (1 copy per GPU buffer instead of 3 per canvas).
    pending: Vec<PendingUpload>,
    pending_index: FxHashMap<Id, usize>,
    // Homeview: recycled layers from dropped cached slabs, capped by count and bytes.
    spare_layers: Vec<L>,
    spare_bytes: u64,
}

impl<L> Default for SlabStorage<L> {
    fn default() -> Self {
        Self {
            uploads: FxHashMap::default(),
            slabs: Vec::new(),
            free_slab_ids: Vec::new(),
            pending: Vec::new(),
            pending_index: FxHashMap::default(),
            spare_layers: Vec::new(),
            spare_bytes: 0,
        }
    }
}

impl<L: SlabLayer> SlabStorage<L> {
    fn get(&self, cache: &Cache) -> Option<(&L, MeshRange)> {
        if cache.batch.is_empty() {
            return None;
        }

        let upload = self.uploads.get(&cache.id)?;
        let slab = self.slabs.get(upload.slab.0)?.as_ref()?;
        Some((&slab.layer, upload.range))
    }

    fn has_pending(&self) -> bool {
        !self.pending.is_empty()
    }

    fn take_or_create_layer(
        &mut self,
        ctx: &mut L::Ctx<'_>,
        total_count: &mesh::AttributeCount,
    ) -> L {
        let needed = LayerCaps::for_counts(total_count);
        let spare_caps: Vec<LayerCaps> =
            self.spare_layers.iter().map(L::caps).collect();
        if let Some(idx) = pick_spare_index(&spare_caps, needed) {
            let layer = self.spare_layers.swap_remove(idx);
            self.spare_bytes =
                self.spare_bytes.saturating_sub(layer.caps().total_bytes());
            layer
        } else {
            L::new_for_count(ctx, total_count)
        }
    }

    fn insert_slab(&mut self, layer: L, live_count: usize) -> SlabId {
        let slab = Slab { layer, live_count };
        if let Some(idx) = self.free_slab_ids.pop() {
            self.slabs[idx] = Some(slab);
            SlabId(idx)
        } else {
            let idx = self.slabs.len();
            self.slabs.push(Some(slab));
            SlabId(idx)
        }
    }

    fn release_slab_ref(&mut self, slab_id: SlabId) {
        let became_empty = self
            .slabs
            .get_mut(slab_id.0)
            .and_then(Option::as_mut)
            .is_some_and(|slab| {
                slab.live_count = slab.live_count.saturating_sub(1);
                slab.live_count == 0
            });

        if became_empty {
            if let Some(slab) = self.slabs[slab_id.0].take() {
                self.free_slab_ids.push(slab_id.0);
                let bytes = slab.layer.caps().total_bytes();
                if should_pool_spare(
                    self.spare_layers.len(),
                    self.spare_bytes,
                    bytes,
                ) {
                    self.spare_bytes += bytes;
                    self.spare_layers.push(slab.layer);
                }
            }
        }
    }

    fn queue_pending(
        &mut self,
        cache: &Cache,
        transformation: Transformation,
    ) {
        if let Some(&idx) = self.pending_index.get(&cache.id) {
            self.pending[idx] = PendingUpload {
                cache: cache.clone(),
                transformation,
            };
        } else {
            let idx = self.pending.len();
            self.pending.push(PendingUpload {
                cache: cache.clone(),
                transformation,
            });
            let _ = self.pending_index.insert(cache.id, idx);
        }
    }

    fn prepare(
        &mut self,
        ctx: &mut L::Ctx<'_>,
        cache: &Cache,
        new_transformation: Transformation,
    ) {
        if cache.batch.is_empty() {
            return;
        }

        if let Some(upload) = self.uploads.get_mut(&cache.id) {
            if upload.version == cache.version
                && upload.transformation == new_transformation
            {
                return;
            }

            let slab_id = upload.slab;

            if upload.version == cache.version {
                // Homeview: transform-only change — geometry in the slab is unchanged, so
                // overwrite only this cache's uniform slot(s) instead of re-uploading vertices.
                let range = upload.range;
                if let Some(slab) = self.slabs[slab_id.0].as_mut() {
                    slab.layer.update_uniforms(
                        ctx,
                        &cache.batch,
                        new_transformation,
                        range,
                    );
                }
                upload.batch = Rc::downgrade(&cache.batch);
                upload.transformation = new_transformation;
                return;
            }

            let sole_occupant = self.slabs[slab_id.0]
                .as_ref()
                .is_some_and(|slab| slab.live_count == 1);

            if sole_occupant {
                // Homeview: single-occupant slab (e.g. a live-updating dial or gauge) updates
                // in place without churning slabs.
                let count = mesh::attribute_count_of(&cache.batch);
                if let Some(slab) = self.slabs[slab_id.0].as_mut() {
                    let ranges = slab.layer.prepare_batch(
                        ctx,
                        &[(&cache.batch, new_transformation)],
                        &count,
                    );
                    upload.range = ranges[0];
                }
                upload.batch = Rc::downgrade(&cache.batch);
                upload.version = cache.version;
                upload.transformation = new_transformation;
                return;
            }

            // Homeview: geometry changed on a canvas packed inside a multi-occupant slab —
            // detach it from the shared slab and batch its new geometry with this frame's flush.
            let _ = self.uploads.remove(&cache.id);
            self.release_slab_ref(slab_id);
        }

        self.queue_pending(cache, new_transformation);
    }

    fn flush_pending(&mut self, ctx: &mut L::Ctx<'_>) {
        if self.pending.is_empty() {
            return;
        }

        let pending = std::mem::take(&mut self.pending);
        self.pending_index.clear();

        let mut total_count = mesh::AttributeCount {
            indices: 0,
            solid_vertices: 0,
            solids: 0,
            gradient_vertices: 0,
            gradients: 0,
        };
        for item in &pending {
            let count = mesh::attribute_count_of(&item.cache.batch);
            add_attribute_counts(&mut total_count, &count);
        }

        let mut layer = self.take_or_create_layer(ctx, &total_count);
        let entries: Vec<(&[Mesh], Transformation)> = pending
            .iter()
            .map(|item| (&*item.cache.batch, item.transformation))
            .collect();
        let ranges = layer.prepare_batch(ctx, &entries, &total_count);

        let batch_len = pending.len();
        let slab_id = self.insert_slab(layer, batch_len);

        for (item, range) in pending.into_iter().zip(ranges) {
            let _ = self.uploads.insert(
                item.cache.id,
                Upload {
                    slab: slab_id,
                    range,
                    transformation: item.transformation,
                    version: item.cache.version,
                    batch: Rc::downgrade(&item.cache.batch),
                },
            );
        }

        log::debug!(
            "Batched mesh upload: {} caches in slab {} (total uploads: {}, spares: {})",
            batch_len,
            slab_id.0,
            self.uploads.len(),
            self.spare_layers.len(),
        );
    }

    fn trim(&mut self) {
        // Homeview: remove dropped cached entries and recycle any slab whose live count
        // drops to 0 up to MAX_SPARE_LAYERS / MAX_SPARE_BYTES.
        let dead: Vec<Id> = self
            .uploads
            .iter()
            .filter_map(|(&id, upload)| {
                (upload.batch.strong_count() == 0).then_some(id)
            })
            .collect();

        for id in dead {
            if let Some(upload) = self.uploads.remove(&id) {
                self.release_slab_ref(upload.slab);
            }
        }
    }
}

struct GpuCtx<'a> {
    device: &'a wgpu::Device,
    encoder: &'a mut wgpu::CommandEncoder,
    belt: &'a mut wgpu::util::StagingBelt,
    solid: &'a solid::Pipeline,
    gradient: &'a gradient::Pipeline,
}

impl SlabLayer for Layer {
    type Ctx<'a> = GpuCtx<'a>;

    fn new_for_count(
        ctx: &mut Self::Ctx<'_>,
        count: &mesh::AttributeCount,
    ) -> Self {
        Layer::new(ctx.device, cached_capacity(count.indices))
    }

    fn caps(&self) -> LayerCaps {
        Layer::caps(self)
    }

    fn prepare_batch(
        &mut self,
        ctx: &mut Self::Ctx<'_>,
        entries: &[(&[Mesh], Transformation)],
        total_count: &mesh::AttributeCount,
    ) -> Vec<MeshRange> {
        Layer::prepare_batch(
            self,
            ctx.device,
            ctx.encoder,
            ctx.belt,
            ctx.solid,
            ctx.gradient,
            entries,
            total_count,
            true,
        )
    }

    fn update_uniforms(
        &mut self,
        ctx: &mut Self::Ctx<'_>,
        meshes: &[Mesh],
        transformation: Transformation,
        range: MeshRange,
    ) {
        Layer::update_uniforms(
            self,
            ctx.device,
            ctx.encoder,
            ctx.belt,
            meshes,
            transformation,
            range,
        );
    }
}

#[derive(Debug, Default)]
pub struct Storage {
    core: SlabStorage<Layer>,
}

impl Storage {
    pub fn new() -> Self {
        Self::default()
    }

    fn get(&self, cache: &Cache) -> Option<(&Layer, MeshRange)> {
        self.core.get(cache)
    }

    pub(crate) fn has_pending(&self) -> bool {
        self.core.has_pending()
    }

    fn prepare(
        &mut self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        belt: &mut wgpu::util::StagingBelt,
        solid: &solid::Pipeline,
        gradient: &gradient::Pipeline,
        cache: &Cache,
        new_transformation: Transformation,
    ) {
        let mut ctx = GpuCtx {
            device,
            encoder,
            belt,
            solid,
            gradient,
        };
        self.core.prepare(&mut ctx, cache, new_transformation);
    }

    fn flush_pending(
        &mut self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        belt: &mut wgpu::util::StagingBelt,
        solid: &solid::Pipeline,
        gradient: &gradient::Pipeline,
    ) {
        let mut ctx = GpuCtx {
            device,
            encoder,
            belt,
            solid,
            gradient,
        };
        self.core.flush_pending(&mut ctx);
    }

    pub fn trim(&mut self) {
        self.core.trim();
    }
}

#[derive(Debug)]
pub struct Pipeline {
    blit: Option<msaa::Blit>,
    solid: solid::Pipeline,
    gradient: gradient::Pipeline,
    layers: Vec<Layer>,
    prepare_layer: usize,
}

impl Pipeline {
    pub fn new(
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        antialiasing: Option<Antialiasing>,
    ) -> Pipeline {
        Pipeline {
            blit: antialiasing.map(|a| msaa::Blit::new(device, format, a)),
            solid: solid::Pipeline::new(device, format, antialiasing),
            gradient: gradient::Pipeline::new(device, format, antialiasing),
            layers: Vec::new(),
            prepare_layer: 0,
        }
    }

    pub fn prepare(
        &mut self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        belt: &mut wgpu::util::StagingBelt,
        storage: &mut Storage,
        items: &[Item],
        scale: Transformation,
        target_size: Size<u32>,
    ) {
        let projection = if let Some(blit) = &mut self.blit {
            blit.prepare(device, encoder, belt, target_size) * scale
        } else {
            Transformation::orthographic(target_size.width, target_size.height)
                * scale
        };

        for item in items {
            match item {
                Item::Group {
                    transformation,
                    meshes,
                } => {
                    if self.layers.len() <= self.prepare_layer {
                        self.layers
                            .push(Layer::new(device, INITIAL_INDEX_COUNT));
                    }

                    let layer = &mut self.layers[self.prepare_layer];
                    let count = mesh::attribute_count_of(meshes);
                    let _ = layer.prepare_batch(
                        device,
                        encoder,
                        belt,
                        &self.solid,
                        &self.gradient,
                        &[(meshes.as_slice(), projection * *transformation)],
                        &count,
                        false,
                    );

                    self.prepare_layer += 1;
                }
                Item::Cached {
                    transformation,
                    cache,
                } => {
                    storage.prepare(
                        device,
                        encoder,
                        belt,
                        &self.solid,
                        &self.gradient,
                        cache,
                        projection * *transformation,
                    );
                }
            }
        }
    }

    /// Homeview: uploads all cached canvases queued across the frame's layers into a single
    /// shared slab so a screen open issues 1 copy per GPU buffer instead of 3 per canvas.
    pub fn flush_cached(
        &mut self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        belt: &mut wgpu::util::StagingBelt,
        storage: &mut Storage,
    ) {
        storage.flush_pending(
            device,
            encoder,
            belt,
            &self.solid,
            &self.gradient,
        );
    }

    pub fn render(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        storage: &Storage,
        start: usize,
        batch: &Batch,
        bounds: Rectangle,
        screen_transformation: Transformation,
    ) -> usize {
        debug_assert!(!storage.has_pending());
        let mut layer_count = 0;

        let items = batch.iter().filter_map(|item| match item {
            Item::Group {
                transformation,
                meshes,
            } => {
                let layer = &self.layers[start + layer_count];
                layer_count += 1;

                Some((
                    layer,
                    meshes.as_slice(),
                    screen_transformation * *transformation,
                    MeshRange::default(),
                ))
            }
            Item::Cached {
                transformation,
                cache,
            } => {
                let (layer, range) = storage.get(cache)?;

                Some((
                    layer,
                    &*cache.batch,
                    screen_transformation * *transformation,
                    range,
                ))
            }
        });

        render(
            encoder,
            target,
            self.blit.as_ref(),
            &self.solid,
            &self.gradient,
            bounds,
            items,
        );

        layer_count
    }

    /// Homeview: whether meshes can be drawn inside the frame's open render pass. True
    /// without edge smoothing (MSAA); with it, meshes are drawn into a multisampled texture
    /// of their own and blitted onto the frame, which needs passes of their own.
    pub fn draws_in_frame_pass(&self) -> bool {
        self.blit.is_none()
    }

    /// Homeview: draws a layer's meshes inside the frame's open render pass, with exactly the
    /// draws, pipelines and scissors `render` records in a pass of its own. Only valid when
    /// [`draws_in_frame_pass`](Self::draws_in_frame_pass) is true. Returns, like `render`,
    /// how many prepared mesh layers it used.
    pub fn render_in_pass<'a>(
        &'a self,
        storage: &'a Storage,
        start: usize,
        batch: &'a Batch,
        bounds: Rectangle,
        screen_transformation: Transformation,
        render_pass: &mut wgpu::RenderPass<'a>,
    ) -> usize {
        debug_assert!(self.draws_in_frame_pass());
        debug_assert!(!storage.has_pending());
        let mut layer_count = 0;
        let mut last_is_solid = None;

        for item in batch {
            let (layer, meshes, transformation, range): (
                &'a Layer,
                &[Mesh],
                _,
                MeshRange,
            ) = match item {
                Item::Group {
                    transformation,
                    meshes,
                } => {
                    let layer = &self.layers[start + layer_count];
                    layer_count += 1;

                    (
                        layer,
                        meshes.as_slice(),
                        screen_transformation * *transformation,
                        MeshRange::default(),
                    )
                }
                Item::Cached {
                    transformation,
                    cache,
                } => {
                    let Some((layer, range)) = storage.get(cache) else {
                        continue;
                    };

                    (
                        layer,
                        &cache.batch,
                        screen_transformation * *transformation,
                        range,
                    )
                }
            };

            layer.render_range(
                &self.solid,
                &self.gradient,
                meshes,
                bounds,
                transformation,
                range,
                &mut last_is_solid,
                render_pass,
            );
        }

        layer_count
    }

    pub fn end_frame(&mut self) {
        self.prepare_layer = 0;
    }
}

fn render<'a>(
    encoder: &mut wgpu::CommandEncoder,
    target: &wgpu::TextureView,
    blit: Option<&msaa::Blit>,
    solid: &solid::Pipeline,
    gradient: &gradient::Pipeline,
    bounds: Rectangle,
    group: impl Iterator<Item = (&'a Layer, &'a [Mesh], Transformation, MeshRange)>,
) {
    {
        let (attachment, resolve_target, load) = if let Some(blit) = blit {
            let (attachment, resolve_target) = blit.targets();

            (
                attachment,
                Some(resolve_target),
                wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
            )
        } else {
            (target, None, wgpu::LoadOp::Load)
        };

        crate::bench::pass_named("iced meshes"); // Homeview: counted for `--bench`.
        let mut render_pass =
            encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("iced_wgpu.triangle.render_pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: attachment,
                    resolve_target,
                    ops: wgpu::Operations {
                        load,
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
            });

        let mut last_is_solid = None;
        for (layer, meshes, transformation, range) in group {
            layer.render_range(
                solid,
                gradient,
                meshes,
                bounds,
                transformation,
                range,
                &mut last_is_solid,
                &mut render_pass,
            );
        }
    }

    if let Some(blit) = blit {
        blit.draw(encoder, target);
    }
}

#[derive(Debug)]
pub struct Layer {
    index_buffer: Buffer<u32>,
    index_strides: Vec<u32>,
    // Homeview: created lazily on first solid/gradient mesh so solid-only canvases never
    // allocate a 128 KB gradient vertex buffer + uniform buffer + bind group (and vice versa).
    solid: Option<solid::Layer>,
    gradient: Option<gradient::Layer>,
}

impl Layer {
    fn new(device: &wgpu::Device, initial_indices: usize) -> Self {
        Self {
            index_buffer: Buffer::new(
                device,
                "iced_wgpu.triangle.index_buffer",
                initial_indices.max(1),
                wgpu::BufferUsages::INDEX | wgpu::BufferUsages::COPY_DST,
            ),
            index_strides: Vec::new(),
            solid: None,
            gradient: None,
        }
    }

    fn caps(&self) -> LayerCaps {
        LayerCaps {
            index_bytes: self.index_buffer.byte_size(),
            solid_vertex_bytes: self
                .solid
                .as_ref()
                .map_or(0, |s| s.vertices.byte_size()),
            solid_uniform_bytes: self
                .solid
                .as_ref()
                .map_or(0, |s| s.uniforms.byte_size()),
            gradient_vertex_bytes: self
                .gradient
                .as_ref()
                .map_or(0, |g| g.vertices.byte_size()),
            gradient_uniform_bytes: self
                .gradient
                .as_ref()
                .map_or(0, |g| g.uniforms.byte_size()),
        }
    }

    /// Homeview: uploads one or more mesh slices into this layer's GPU buffers in a single
    /// contiguous StagingBelt write per buffer (1 copy for indices, 1 for vertices, 1 for
    /// uniforms), returning each entry's starting indices inside the layer.
    #[allow(clippy::too_many_arguments)]
    fn prepare_batch(
        &mut self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        belt: &mut wgpu::util::StagingBelt,
        solid: &solid::Pipeline,
        gradient: &gradient::Pipeline,
        entries: &[(&[Mesh], Transformation)],
        count: &mesh::AttributeCount,
        cached: bool,
    ) -> Vec<MeshRange> {
        let index_alloc = if cached {
            cached_capacity(count.indices)
        } else {
            count.indices.max(INITIAL_INDEX_COUNT)
        };
        let _ = self
            .index_buffer
            .ensure_capacity(device, count.indices, index_alloc);

        if count.solids > 0 {
            let vertex_alloc = if cached {
                cached_capacity(count.solid_vertices)
            } else {
                count.solid_vertices.max(INITIAL_VERTEX_COUNT)
            };
            let uniform_alloc = count.solids.max(1);
            match &mut self.solid {
                Some(layer) => {
                    let _ = layer.vertices.ensure_capacity(
                        device,
                        count.solid_vertices,
                        vertex_alloc,
                    );
                    if layer.uniforms.ensure_capacity(
                        device,
                        count.solids,
                        uniform_alloc,
                    ) {
                        layer.constants = solid::Layer::bind_group(
                            device,
                            &layer.uniforms.raw,
                            &solid.constants_layout,
                        );
                    }
                    layer.vertices.clear();
                    layer.uniforms.clear();
                }
                None => {
                    self.solid = Some(solid::Layer::new(
                        device,
                        &solid.constants_layout,
                        vertex_alloc,
                        uniform_alloc,
                    ));
                }
            }
        } else if let Some(layer) = &mut self.solid {
            layer.vertices.clear();
            layer.uniforms.clear();
        }

        if count.gradients > 0 {
            let vertex_alloc = if cached {
                cached_capacity(count.gradient_vertices)
            } else {
                count.gradient_vertices.max(INITIAL_VERTEX_COUNT)
            };
            let uniform_alloc = count.gradients.max(1);
            match &mut self.gradient {
                Some(layer) => {
                    let _ = layer.vertices.ensure_capacity(
                        device,
                        count.gradient_vertices,
                        vertex_alloc,
                    );
                    if layer.uniforms.ensure_capacity(
                        device,
                        count.gradients,
                        uniform_alloc,
                    ) {
                        layer.constants = gradient::Layer::bind_group(
                            device,
                            &layer.uniforms.raw,
                            &gradient.constants_layout,
                        );
                    }
                    layer.vertices.clear();
                    layer.uniforms.clear();
                }
                None => {
                    self.gradient = Some(gradient::Layer::new(
                        device,
                        &gradient.constants_layout,
                        vertex_alloc,
                        uniform_alloc,
                    ));
                }
            }
        } else if let Some(layer) = &mut self.gradient {
            layer.vertices.clear();
            layer.uniforms.clear();
        }

        self.index_strides.clear();
        self.index_buffer.clear();

        let total_meshes = count.solids + count.gradients;
        let mut index_slices: Vec<&[u32]> = Vec::with_capacity(total_meshes);
        let mut solid_vertex_slices: Vec<&[mesh::SolidVertex2D]> =
            Vec::with_capacity(count.solids);
        let mut solid_uniforms: Vec<Uniforms> =
            Vec::with_capacity(count.solids);
        let mut gradient_vertex_slices: Vec<&[mesh::GradientVertex2D]> =
            Vec::with_capacity(count.gradients);
        let mut gradient_uniforms: Vec<Uniforms> =
            Vec::with_capacity(count.gradients);
        let mut ranges: Vec<MeshRange> = Vec::with_capacity(entries.len());

        for &(meshes, transformation) in entries {
            ranges.push(MeshRange {
                index_start: index_slices.len(),
                solid_start: solid_vertex_slices.len(),
                gradient_start: gradient_vertex_slices.len(),
            });

            for mesh in meshes {
                let indices = mesh.indices();
                index_slices.push(indices);
                self.index_strides.push(indices.len() as u32);

                let uniforms =
                    Uniforms::new(transformation * mesh.transformation());

                match mesh {
                    Mesh::Solid { buffers, .. } => {
                        solid_vertex_slices.push(&buffers.vertices);
                        solid_uniforms.push(uniforms);
                    }
                    Mesh::Gradient { buffers, .. } => {
                        gradient_vertex_slices.push(&buffers.vertices);
                        gradient_uniforms.push(uniforms);
                    }
                }
            }
        }

        let _ = self.index_buffer.write_slices(
            device,
            encoder,
            belt,
            0,
            &index_slices,
        );

        if let Some(layer) = &mut self.solid {
            if !solid_vertex_slices.is_empty() {
                let _ = layer.vertices.write_slices(
                    device,
                    encoder,
                    belt,
                    0,
                    &solid_vertex_slices,
                );
                let _ = layer.uniforms.write_raw(
                    device,
                    encoder,
                    belt,
                    0,
                    &solid_uniforms,
                );
            }
        }

        if let Some(layer) = &mut self.gradient {
            if !gradient_vertex_slices.is_empty() {
                let _ = layer.vertices.write_slices(
                    device,
                    encoder,
                    belt,
                    0,
                    &gradient_vertex_slices,
                );
                let _ = layer.uniforms.write_raw(
                    device,
                    encoder,
                    belt,
                    0,
                    &gradient_uniforms,
                );
            }
        }

        ranges
    }

    /// Homeview: overwrites only the uniform transform slot(s) for a cached canvas inside a
    /// shared slab when its geometry version is unchanged.
    fn update_uniforms(
        &mut self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        belt: &mut wgpu::util::StagingBelt,
        meshes: &[Mesh],
        transformation: Transformation,
        range: MeshRange,
    ) {
        if let [mesh] = meshes {
            let uniform = [Uniforms::new(transformation * mesh.transformation())];
            match mesh {
                Mesh::Solid { .. } => {
                    let layer =
                        self.solid.as_mut().expect("solid sub-layer prepared");
                    let byte_offset =
                        range.solid_start * std::mem::size_of::<Uniforms>();
                    let _ = layer.uniforms.write_raw(
                        device,
                        encoder,
                        belt,
                        byte_offset,
                        &uniform,
                    );
                }
                Mesh::Gradient { .. } => {
                    let layer = self
                        .gradient
                        .as_mut()
                        .expect("gradient sub-layer prepared");
                    let byte_offset =
                        range.gradient_start * std::mem::size_of::<Uniforms>();
                    let _ = layer.uniforms.write_raw(
                        device,
                        encoder,
                        belt,
                        byte_offset,
                        &uniform,
                    );
                }
            }
            return;
        }

        let mut solid_uniforms = Vec::new();
        let mut gradient_uniforms = Vec::new();

        for mesh in meshes {
            let uniform = Uniforms::new(transformation * mesh.transformation());
            match mesh {
                Mesh::Solid { .. } => solid_uniforms.push(uniform),
                Mesh::Gradient { .. } => gradient_uniforms.push(uniform),
            }
        }

        if !solid_uniforms.is_empty() {
            let layer = self.solid.as_mut().expect("solid sub-layer prepared");
            let byte_offset =
                range.solid_start * std::mem::size_of::<Uniforms>();
            let _ = layer.uniforms.write_raw(
                device,
                encoder,
                belt,
                byte_offset,
                &solid_uniforms,
            );
        }

        if !gradient_uniforms.is_empty() {
            let layer = self
                .gradient
                .as_mut()
                .expect("gradient sub-layer prepared");
            let byte_offset =
                range.gradient_start * std::mem::size_of::<Uniforms>();
            let _ = layer.uniforms.write_raw(
                device,
                encoder,
                belt,
                byte_offset,
                &gradient_uniforms,
            );
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn render_range<'a>(
        &'a self,
        solid: &'a solid::Pipeline,
        gradient: &'a gradient::Pipeline,
        meshes: &[Mesh],
        bounds: Rectangle,
        transformation: Transformation,
        range: MeshRange,
        last_is_solid: &mut Option<bool>,
        render_pass: &mut wgpu::RenderPass<'a>,
    ) {
        let mut num_solids = 0;
        let mut num_gradients = 0;

        for (mesh_i, mesh) in meshes.iter().enumerate() {
            let index = range.index_start + mesh_i;
            let Some(clip_bounds) = bounds
                .intersection(&(mesh.clip_bounds() * transformation))
                .and_then(Rectangle::snap)
            else {
                match mesh {
                    Mesh::Solid { .. } => {
                        num_solids += 1;
                    }
                    Mesh::Gradient { .. } => {
                        num_gradients += 1;
                    }
                }
                continue;
            };

            render_pass.set_scissor_rect(
                clip_bounds.x,
                clip_bounds.y,
                clip_bounds.width,
                clip_bounds.height,
            );

            match mesh {
                Mesh::Solid { .. } => {
                    let Some(layer) = &self.solid else {
                        num_solids += 1;
                        continue;
                    };

                    let solid_index = range.solid_start + num_solids;

                    if !last_is_solid.unwrap_or(false) {
                        render_pass.set_pipeline(&solid.pipeline);

                        *last_is_solid = Some(true);
                    }

                    render_pass.set_bind_group(
                        0,
                        &layer.constants,
                        &[(solid_index * std::mem::size_of::<Uniforms>())
                            as u32],
                    );

                    render_pass.set_vertex_buffer(
                        0,
                        layer.vertices.slice_from_index(solid_index),
                    );

                    num_solids += 1;
                }
                Mesh::Gradient { .. } => {
                    let Some(layer) = &self.gradient else {
                        num_gradients += 1;
                        continue;
                    };

                    let gradient_index = range.gradient_start + num_gradients;

                    if last_is_solid.unwrap_or(true) {
                        render_pass.set_pipeline(&gradient.pipeline);

                        *last_is_solid = Some(false);
                    }

                    render_pass.set_bind_group(
                        0,
                        &layer.constants,
                        &[(gradient_index * std::mem::size_of::<Uniforms>())
                            as u32],
                    );

                    render_pass.set_vertex_buffer(
                        0,
                        layer.vertices.slice_from_index(gradient_index),
                    );

                    num_gradients += 1;
                }
            };

            render_pass.set_index_buffer(
                self.index_buffer.slice_from_index(index),
                wgpu::IndexFormat::Uint32,
            );

            crate::bench::draw(); // Homeview: counted for `--bench`.
            render_pass.draw_indexed(0..self.index_strides[index], 0, 0..1);
        }
    }
}

fn fragment_target(
    texture_format: wgpu::TextureFormat,
) -> wgpu::ColorTargetState {
    wgpu::ColorTargetState {
        format: texture_format,
        blend: Some(wgpu::BlendState::ALPHA_BLENDING),
        write_mask: wgpu::ColorWrites::ALL,
    }
}

fn primitive_state() -> wgpu::PrimitiveState {
    wgpu::PrimitiveState {
        topology: wgpu::PrimitiveTopology::TriangleList,
        front_face: wgpu::FrontFace::Cw,
        ..Default::default()
    }
}

fn multisample_state(
    antialiasing: Option<Antialiasing>,
) -> wgpu::MultisampleState {
    wgpu::MultisampleState {
        count: antialiasing.map(Antialiasing::sample_count).unwrap_or(1),
        mask: !0,
        alpha_to_coverage_enabled: false,
    }
}

#[derive(Debug, Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
#[repr(C)]
pub struct Uniforms {
    transform: [f32; 16],
    /// Uniform values must be 256-aligned;
    /// see: [`wgpu::Limits`] `min_uniform_buffer_offset_alignment`.
    _padding: [f32; 48],
}

impl Uniforms {
    pub fn new(transform: Transformation) -> Self {
        Self {
            transform: transform.into(),
            _padding: [0.0; 48],
        }
    }

    pub fn entry() -> wgpu::BindGroupLayoutEntry {
        wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: true,
                min_binding_size: wgpu::BufferSize::new(
                    std::mem::size_of::<Self>() as u64,
                ),
            },
            count: None,
        }
    }

    pub fn min_size() -> Option<wgpu::BufferSize> {
        wgpu::BufferSize::new(std::mem::size_of::<Self>() as u64)
    }
}

mod solid {
    use crate::graphics::mesh;
    use crate::graphics::Antialiasing;
    use crate::triangle;
    use crate::Buffer;

    #[derive(Debug)]
    pub struct Pipeline {
        pub pipeline: wgpu::RenderPipeline,
        pub constants_layout: wgpu::BindGroupLayout,
    }

    #[derive(Debug)]
    pub struct Layer {
        pub vertices: Buffer<mesh::SolidVertex2D>,
        pub uniforms: Buffer<triangle::Uniforms>,
        pub constants: wgpu::BindGroup,
    }

    impl Layer {
        pub fn new(
            device: &wgpu::Device,
            constants_layout: &wgpu::BindGroupLayout,
            initial_vertices: usize,
            initial_uniforms: usize,
        ) -> Self {
            let vertices = Buffer::new(
                device,
                "iced_wgpu.triangle.solid.vertex_buffer",
                initial_vertices.max(1),
                wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            );

            let uniforms = Buffer::new(
                device,
                "iced_wgpu.triangle.solid.uniforms",
                initial_uniforms.max(1),
                wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            );

            let constants =
                Self::bind_group(device, &uniforms.raw, constants_layout);

            Self {
                vertices,
                uniforms,
                constants,
            }
        }

        pub fn bind_group(
            device: &wgpu::Device,
            buffer: &wgpu::Buffer,
            layout: &wgpu::BindGroupLayout,
        ) -> wgpu::BindGroup {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("iced_wgpu.triangle.solid.bind_group"),
                layout,
                entries: &[wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::Buffer(
                        wgpu::BufferBinding {
                            buffer,
                            offset: 0,
                            size: triangle::Uniforms::min_size(),
                        },
                    ),
                }],
            })
        }
    }

    impl Pipeline {
        pub fn new(
            device: &wgpu::Device,
            format: wgpu::TextureFormat,
            antialiasing: Option<Antialiasing>,
        ) -> Self {
            let constants_layout = device.create_bind_group_layout(
                &wgpu::BindGroupLayoutDescriptor {
                    label: Some("iced_wgpu.triangle.solid.bind_group_layout"),
                    entries: &[triangle::Uniforms::entry()],
                },
            );

            let layout = device.create_pipeline_layout(
                &wgpu::PipelineLayoutDescriptor {
                    label: Some("iced_wgpu.triangle.solid.pipeline_layout"),
                    bind_group_layouts: &[&constants_layout],
                    push_constant_ranges: &[],
                },
            );

            let shader =
                device.create_shader_module(wgpu::ShaderModuleDescriptor {
                    label: Some("iced_wgpu.triangle.solid.shader"),
                    source: wgpu::ShaderSource::Wgsl(
                        std::borrow::Cow::Borrowed(concat!(
                            include_str!("shader/triangle.wgsl"),
                            "\n",
                            include_str!("shader/triangle/solid.wgsl"),
                        )),
                    ),
                });

            let pipeline =
                device.create_render_pipeline(
                    &wgpu::RenderPipelineDescriptor {
                        label: Some("iced_wgpu::triangle::solid pipeline"),
                        layout: Some(&layout),
                        vertex: wgpu::VertexState {
                            module: &shader,
                            entry_point: "solid_vs_main",
                            buffers: &[wgpu::VertexBufferLayout {
                                array_stride: std::mem::size_of::<
                                    mesh::SolidVertex2D,
                                >(
                                )
                                    as u64,
                                step_mode: wgpu::VertexStepMode::Vertex,
                                attributes: &wgpu::vertex_attr_array!(
                                    // Position
                                    0 => Float32x2,
                                    // Color
                                    1 => Float32x4,
                                ),
                            }],
                        },
                        fragment: Some(wgpu::FragmentState {
                            module: &shader,
                            entry_point: "solid_fs_main",
                            targets: &[Some(triangle::fragment_target(format))],
                        }),
                        primitive: triangle::primitive_state(),
                        depth_stencil: None,
                        multisample: triangle::multisample_state(antialiasing),
                        multiview: None,
                    },
                );

            Self {
                pipeline,
                constants_layout,
            }
        }
    }
}

mod gradient {
    use crate::graphics::color;
    use crate::graphics::mesh;
    use crate::graphics::Antialiasing;
    use crate::triangle;
    use crate::Buffer;

    #[derive(Debug)]
    pub struct Pipeline {
        pub pipeline: wgpu::RenderPipeline,
        pub constants_layout: wgpu::BindGroupLayout,
    }

    #[derive(Debug)]
    pub struct Layer {
        pub vertices: Buffer<mesh::GradientVertex2D>,
        pub uniforms: Buffer<triangle::Uniforms>,
        pub constants: wgpu::BindGroup,
    }

    impl Layer {
        pub fn new(
            device: &wgpu::Device,
            constants_layout: &wgpu::BindGroupLayout,
            initial_vertices: usize,
            initial_uniforms: usize,
        ) -> Self {
            let vertices = Buffer::new(
                device,
                "iced_wgpu.triangle.gradient.vertex_buffer",
                initial_vertices.max(1),
                wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            );

            let uniforms = Buffer::new(
                device,
                "iced_wgpu.triangle.gradient.uniforms",
                initial_uniforms.max(1),
                wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            );

            let constants =
                Self::bind_group(device, &uniforms.raw, constants_layout);

            Self {
                vertices,
                uniforms,
                constants,
            }
        }

        pub fn bind_group(
            device: &wgpu::Device,
            uniform_buffer: &wgpu::Buffer,
            layout: &wgpu::BindGroupLayout,
        ) -> wgpu::BindGroup {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("iced_wgpu.triangle.gradient.bind_group"),
                layout,
                entries: &[wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::Buffer(
                        wgpu::BufferBinding {
                            buffer: uniform_buffer,
                            offset: 0,
                            size: triangle::Uniforms::min_size(),
                        },
                    ),
                }],
            })
        }
    }

    impl Pipeline {
        pub fn new(
            device: &wgpu::Device,
            format: wgpu::TextureFormat,
            antialiasing: Option<Antialiasing>,
        ) -> Self {
            let constants_layout = device.create_bind_group_layout(
                &wgpu::BindGroupLayoutDescriptor {
                    label: Some(
                        "iced_wgpu.triangle.gradient.bind_group_layout",
                    ),
                    entries: &[triangle::Uniforms::entry()],
                },
            );

            let layout = device.create_pipeline_layout(
                &wgpu::PipelineLayoutDescriptor {
                    label: Some("iced_wgpu.triangle.gradient.pipeline_layout"),
                    bind_group_layouts: &[&constants_layout],
                    push_constant_ranges: &[],
                },
            );

            let shader =
                device.create_shader_module(wgpu::ShaderModuleDescriptor {
                    label: Some("iced_wgpu.triangle.gradient.shader"),
                    source: wgpu::ShaderSource::Wgsl(
                        std::borrow::Cow::Borrowed(
                            if color::GAMMA_CORRECTION {
                                concat!(
                                    include_str!("shader/triangle.wgsl"),
                                    "\n",
                                    include_str!(
                                        "shader/triangle/gradient.wgsl"
                                    ),
                                    "\n",
                                    include_str!("shader/color/oklab.wgsl")
                                )
                            } else {
                                concat!(
                                    include_str!("shader/triangle.wgsl"),
                                    "\n",
                                    include_str!(
                                        "shader/triangle/gradient.wgsl"
                                    ),
                                    "\n",
                                    include_str!(
                                        "shader/color/linear_rgb.wgsl"
                                    )
                                )
                            },
                        ),
                    ),
                });

            let pipeline = device.create_render_pipeline(
                &wgpu::RenderPipelineDescriptor {
                    label: Some("iced_wgpu.triangle.gradient.pipeline"),
                    layout: Some(&layout),
                    vertex: wgpu::VertexState {
                        module: &shader,
                        entry_point: "gradient_vs_main",
                        buffers: &[wgpu::VertexBufferLayout {
                            array_stride: std::mem::size_of::<
                                mesh::GradientVertex2D,
                            >()
                                as u64,
                            step_mode: wgpu::VertexStepMode::Vertex,
                            attributes: &wgpu::vertex_attr_array!(
                                // Position
                                0 => Float32x2,
                                // Colors 1-2
                                1 => Uint32x4,
                                // Colors 3-4
                                2 => Uint32x4,
                                // Colors 5-6
                                3 => Uint32x4,
                                // Colors 7-8
                                4 => Uint32x4,
                                // Offsets
                                5 => Uint32x4,
                                // Direction
                                6 => Float32x4
                            ),
                        }],
                    },
                    fragment: Some(wgpu::FragmentState {
                        module: &shader,
                        entry_point: "gradient_fs_main",
                        targets: &[Some(triangle::fragment_target(format))],
                    }),
                    primitive: triangle::primitive_state(),
                    depth_stencil: None,
                    multisample: triangle::multisample_state(antialiasing),
                    multiview: None,
                },
            );

            Self {
                pipeline,
                constants_layout,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cached_mesh_capacity_rounds_up_to_power_of_two_with_compact_floor() {
        assert_eq!(cached_capacity(0), 64);
        assert_eq!(cached_capacity(12), 64);
        assert_eq!(cached_capacity(64), 64);
        assert_eq!(cached_capacity(65), 128);
        assert_eq!(cached_capacity(300), 512);
    }

    #[test]
    fn layer_caps_keeps_solid_only_and_gradient_only_counts_disjoint() {
        let solid_only = LayerCaps::for_counts(&mesh::AttributeCount {
            indices: 60,
            solid_vertices: 40,
            solids: 1,
            gradient_vertices: 0,
            gradients: 0,
        });
        assert!(solid_only.has_solid());
        assert!(!solid_only.has_gradient());
        assert_eq!(solid_only.gradient_vertex_bytes, 0);
        assert_eq!(solid_only.gradient_uniform_bytes, 0);

        let grad_only = LayerCaps::for_counts(&mesh::AttributeCount {
            indices: 18,
            solid_vertices: 0,
            solids: 0,
            gradient_vertices: 12,
            gradients: 1,
        });
        assert!(!grad_only.has_solid());
        assert!(grad_only.has_gradient());
        assert_eq!(grad_only.solid_vertex_bytes, 0);
        assert_eq!(grad_only.solid_uniform_bytes, 0);
    }

    #[test]
    fn spare_picker_matches_kind_and_chooses_tightest_fit_without_cross_polluting()
    {
        let small_solid = LayerCaps {
            index_bytes: 256,
            solid_vertex_bytes: 2_048,
            solid_uniform_bytes: 256,
            gradient_vertex_bytes: 0,
            gradient_uniform_bytes: 0,
        };
        let big_solid = LayerCaps {
            index_bytes: 2_048,
            solid_vertex_bytes: 16_384,
            solid_uniform_bytes: 256,
            gradient_vertex_bytes: 0,
            gradient_uniform_bytes: 0,
        };
        let grad_bar = LayerCaps {
            index_bytes: 256,
            solid_vertex_bytes: 0,
            solid_uniform_bytes: 0,
            gradient_vertex_bytes: 8_192,
            gradient_uniform_bytes: 256,
        };
        let spares = [big_solid, grad_bar, small_solid];

        // Small solid request picks tightest fitting solid spare (index 2, not 0).
        let need_small_solid = LayerCaps {
            index_bytes: 120,
            solid_vertex_bytes: 960,
            solid_uniform_bytes: 256,
            gradient_vertex_bytes: 0,
            gradient_uniform_bytes: 0,
        };
        assert_eq!(pick_spare_index(&spares, need_small_solid), Some(2));

        // Medium solid request picks big_solid (index 0) because small_solid does not fit.
        let need_med_solid = LayerCaps {
            index_bytes: 600,
            solid_vertex_bytes: 4_000,
            solid_uniform_bytes: 256,
            gradient_vertex_bytes: 0,
            gradient_uniform_bytes: 0,
        };
        assert_eq!(pick_spare_index(&spares, need_med_solid), Some(0));

        // Huge solid request still reuses the largest same-kind spare (index 0) over a gradient spare.
        let need_huge_solid = LayerCaps {
            index_bytes: 8_000,
            solid_vertex_bytes: 40_000,
            solid_uniform_bytes: 256,
            gradient_vertex_bytes: 0,
            gradient_uniform_bytes: 0,
        };
        assert_eq!(pick_spare_index(&spares, need_huge_solid), Some(0));

        // Gradient request picks the gradient spare (index 1) and never takes a solid spare.
        let need_grad = LayerCaps {
            index_bytes: 72,
            solid_vertex_bytes: 0,
            solid_uniform_bytes: 0,
            gradient_vertex_bytes: 1_248,
            gradient_uniform_bytes: 256,
        };
        assert_eq!(pick_spare_index(&spares, need_grad), Some(1));

        // Mixed solid+gradient request returns None so we do not cross-pollute single-kind spares.
        let need_mixed = LayerCaps {
            index_bytes: 100,
            solid_vertex_bytes: 500,
            solid_uniform_bytes: 256,
            gradient_vertex_bytes: 1_000,
            gradient_uniform_bytes: 256,
        };
        assert_eq!(pick_spare_index(&spares, need_mixed), None);
    }

    #[test]
    fn spare_pool_respects_count_and_byte_caps() {
        assert!(should_pool_spare(0, 0, 4_096));
        assert!(!should_pool_spare(MAX_SPARE_LAYERS, 0, 4_096));
        assert!(!should_pool_spare(0, MAX_SPARE_BYTES - 1_024, 2_048));
        assert!(should_pool_spare(
            MAX_SPARE_LAYERS - 1,
            MAX_SPARE_BYTES - 4_096,
            4_096
        ));
    }

    #[derive(Default)]
    struct MockCtx {
        allocs: usize,
        resizes: usize,
        prepare_batch_calls: usize,
        uniform_updates: Vec<(MeshRange, Transformation)>,
    }

    struct MockLayer {
        caps: LayerCaps,
    }

    fn pow2_bytes(elem_size: usize, count: usize) -> u64 {
        let align_mask = wgpu::COPY_BUFFER_ALIGNMENT - 1;
        (((elem_size * count).next_power_of_two() as u64 + align_mask)
            & !align_mask)
            .max(wgpu::COPY_BUFFER_ALIGNMENT)
    }

    fn mock_caps_for(count: &mesh::AttributeCount) -> LayerCaps {
        LayerCaps {
            index_bytes: pow2_bytes(
                std::mem::size_of::<u32>(),
                cached_capacity(count.indices),
            ),
            solid_vertex_bytes: if count.solids > 0 {
                pow2_bytes(
                    std::mem::size_of::<mesh::SolidVertex2D>(),
                    cached_capacity(count.solid_vertices),
                )
            } else {
                0
            },
            solid_uniform_bytes: if count.solids > 0 {
                pow2_bytes(std::mem::size_of::<Uniforms>(), count.solids.max(1))
            } else {
                0
            },
            gradient_vertex_bytes: if count.gradients > 0 {
                pow2_bytes(
                    std::mem::size_of::<mesh::GradientVertex2D>(),
                    cached_capacity(count.gradient_vertices),
                )
            } else {
                0
            },
            gradient_uniform_bytes: if count.gradients > 0 {
                pow2_bytes(
                    std::mem::size_of::<Uniforms>(),
                    count.gradients.max(1),
                )
            } else {
                0
            },
        }
    }

    impl SlabLayer for MockLayer {
        type Ctx<'a> = MockCtx;

        fn new_for_count(
            ctx: &mut Self::Ctx<'_>,
            count: &mesh::AttributeCount,
        ) -> Self {
            ctx.allocs += 1;
            Self {
                caps: LayerCaps {
                    index_bytes: pow2_bytes(
                        std::mem::size_of::<u32>(),
                        cached_capacity(count.indices),
                    ),
                    solid_vertex_bytes: 0,
                    solid_uniform_bytes: 0,
                    gradient_vertex_bytes: 0,
                    gradient_uniform_bytes: 0,
                },
            }
        }

        fn caps(&self) -> LayerCaps {
            self.caps
        }

        fn prepare_batch(
            &mut self,
            ctx: &mut Self::Ctx<'_>,
            entries: &[(&[Mesh], Transformation)],
            total_count: &mesh::AttributeCount,
        ) -> Vec<MeshRange> {
            ctx.prepare_batch_calls += 1;
            let needed = LayerCaps::for_counts(total_count);
            let grown = mock_caps_for(total_count);
            if self.caps.index_bytes < needed.index_bytes {
                ctx.resizes += 1;
                self.caps.index_bytes = grown.index_bytes;
            }
            if total_count.solids > 0 {
                if self.caps.solid_vertex_bytes == 0 {
                    self.caps.solid_vertex_bytes = grown.solid_vertex_bytes;
                    self.caps.solid_uniform_bytes = grown.solid_uniform_bytes;
                } else {
                    if self.caps.solid_vertex_bytes < needed.solid_vertex_bytes {
                        ctx.resizes += 1;
                        self.caps.solid_vertex_bytes = grown.solid_vertex_bytes;
                    }
                    if self.caps.solid_uniform_bytes
                        < needed.solid_uniform_bytes
                    {
                        ctx.resizes += 1;
                        self.caps.solid_uniform_bytes =
                            grown.solid_uniform_bytes;
                    }
                }
            }
            if total_count.gradients > 0 {
                if self.caps.gradient_vertex_bytes == 0 {
                    self.caps.gradient_vertex_bytes =
                        grown.gradient_vertex_bytes;
                    self.caps.gradient_uniform_bytes =
                        grown.gradient_uniform_bytes;
                } else {
                    if self.caps.gradient_vertex_bytes
                        < needed.gradient_vertex_bytes
                    {
                        ctx.resizes += 1;
                        self.caps.gradient_vertex_bytes =
                            grown.gradient_vertex_bytes;
                    }
                    if self.caps.gradient_uniform_bytes
                        < needed.gradient_uniform_bytes
                    {
                        ctx.resizes += 1;
                        self.caps.gradient_uniform_bytes =
                            grown.gradient_uniform_bytes;
                    }
                }
            }

            let mut index_start = 0;
            let mut solid_start = 0;
            let mut gradient_start = 0;
            entries
                .iter()
                .map(|&(meshes, _)| {
                    let range = MeshRange {
                        index_start,
                        solid_start,
                        gradient_start,
                    };
                    for m in meshes {
                        index_start += 1;
                        match m {
                            Mesh::Solid { .. } => solid_start += 1,
                            Mesh::Gradient { .. } => gradient_start += 1,
                        }
                    }
                    range
                })
                .collect()
        }

        fn update_uniforms(
            &mut self,
            ctx: &mut Self::Ctx<'_>,
            _meshes: &[Mesh],
            transformation: Transformation,
            range: MeshRange,
        ) {
            ctx.uniform_updates.push((range, transformation));
        }
    }

    fn solid_mesh(vertex_count: usize, index_count: usize) -> Mesh {
        let vertices = vec![
            mesh::SolidVertex2D {
                position: [0.0, 0.0],
                color: crate::graphics::color::pack(crate::core::Color::WHITE),
            };
            vertex_count
        ];
        let indices = vec![0u32; index_count];
        Mesh::Solid {
            buffers: mesh::Indexed { vertices, indices },
            transformation: Transformation::IDENTITY,
            clip_bounds: Rectangle::with_size(Size::new(100.0, 100.0)),
        }
    }

    #[test]
    fn batched_slab_packs_many_caches_into_one_slab_with_distinct_ranges() {
        let mut storage: SlabStorage<MockLayer> = SlabStorage::default();
        let mut ctx = MockCtx::default();

        let caches: Vec<Cache> = (0..50)
            .map(|_| Cache::new(vec![solid_mesh(12, 18)]).unwrap())
            .collect();

        for cache in &caches {
            storage.prepare(&mut ctx, cache, Transformation::IDENTITY);
        }
        // Duplicate of cache 0 in the same frame overwrites pending entry, no duplicate slot.
        storage.prepare(&mut ctx, &caches[0], Transformation::scale(2.0));
        assert!(storage.has_pending());
        assert_eq!(storage.pending.len(), 50);

        storage.flush_pending(&mut ctx);
        assert!(!storage.has_pending());
        assert_eq!(ctx.allocs, 1);
        assert_eq!(ctx.prepare_batch_calls, 1);
        assert_eq!(storage.uploads.len(), 50);
        assert_eq!(storage.slabs.len(), 1);
        assert_eq!(storage.slabs[0].as_ref().unwrap().live_count, 50);

        for (i, cache) in caches.iter().enumerate() {
            let (_, range) = storage.get(cache).expect("uploaded cache");
            assert_eq!(
                range,
                MeshRange {
                    index_start: i,
                    solid_start: i,
                    gradient_start: 0,
                }
            );
        }
    }

    #[test]
    fn transform_only_update_writes_only_uniforms_at_slot_without_reuploading_geometry()
    {
        let mut storage: SlabStorage<MockLayer> = SlabStorage::default();
        let mut ctx = MockCtx::default();

        let c0 = Cache::new(vec![solid_mesh(8, 12)]).unwrap();
        let c1 = Cache::new(vec![solid_mesh(8, 12)]).unwrap();
        let c2 = Cache::new(vec![solid_mesh(8, 12)]).unwrap();

        for c in [&c0, &c1, &c2] {
            storage.prepare(&mut ctx, c, Transformation::IDENTITY);
        }
        storage.flush_pending(&mut ctx);
        assert_eq!(ctx.prepare_batch_calls, 1);

        let moved = Transformation::translate(10.0, 20.0);
        storage.prepare(&mut ctx, &c1, moved);
        assert!(!storage.has_pending());
        assert_eq!(ctx.prepare_batch_calls, 1);
        assert_eq!(ctx.uniform_updates.len(), 1);
        assert_eq!(
            ctx.uniform_updates[0],
            (
                MeshRange {
                    index_start: 1,
                    solid_start: 1,
                    gradient_start: 0,
                },
                moved
            )
        );
        assert_eq!(storage.slabs[0].as_ref().unwrap().live_count, 3);

        // Same transform on the next frame is a no-op.
        storage.prepare(&mut ctx, &c1, moved);
        assert_eq!(ctx.uniform_updates.len(), 1);
    }

    #[test]
    fn version_update_detaches_from_shared_slab_and_updates_single_occupant_slab_in_place()
    {
        let mut storage: SlabStorage<MockLayer> = SlabStorage::default();
        let mut ctx = MockCtx::default();

        let c0 = Cache::new(vec![solid_mesh(8, 12)]).unwrap();
        let mut c1 = Cache::new(vec![solid_mesh(8, 12)]).unwrap();
        let c2 = Cache::new(vec![solid_mesh(8, 12)]).unwrap();

        for c in [&c0, &c1, &c2] {
            storage.prepare(&mut ctx, c, Transformation::IDENTITY);
        }
        storage.flush_pending(&mut ctx);
        assert_eq!(ctx.allocs, 1);

        // Geometry change on a multi-occupant slab detaches c1 into a fresh single-occupant slab.
        c1.update(vec![solid_mesh(16, 24)]);
        storage.prepare(&mut ctx, &c1, Transformation::IDENTITY);
        assert!(storage.has_pending());
        assert_eq!(storage.slabs[0].as_ref().unwrap().live_count, 2);

        storage.flush_pending(&mut ctx);
        assert_eq!(ctx.allocs, 2);
        assert_eq!(ctx.prepare_batch_calls, 2);
        assert_eq!(storage.uploads[&c1.id].version, 1);
        assert_eq!(storage.slabs[1].as_ref().unwrap().live_count, 1);

        // Next frame without change is a hit (verifies version=1 was stored, not 0).
        storage.prepare(&mut ctx, &c1, Transformation::IDENTITY);
        assert!(!storage.has_pending());
        assert_eq!(ctx.prepare_batch_calls, 2);

        // Subsequent geometry change updates the single-occupant slab in place with 0 new slabs.
        c1.update(vec![solid_mesh(14, 21)]);
        storage.prepare(&mut ctx, &c1, Transformation::IDENTITY);
        assert!(!storage.has_pending());
        assert_eq!(ctx.allocs, 2);
        assert_eq!(ctx.prepare_batch_calls, 3);
        assert_eq!(storage.uploads[&c1.id].version, 2);
        assert_eq!(storage.uploads[&c1.id].slab, SlabId(1));
    }

    #[test]
    fn slab_recycles_only_when_live_count_hits_zero_and_reuses_exact_fit_with_zero_resizes()
    {
        let mut storage: SlabStorage<MockLayer> = SlabStorage::default();
        let mut ctx = MockCtx::default();

        // 50 canvases x 70 solid vertices -> total 3,500 vertices (tests non-pow2 SolidVertex2D
        // exact-fit check where cached_capacity(3500) = 4096).
        let mut caches: Vec<Cache> = (0..50)
            .map(|_| Cache::new(vec![solid_mesh(70, 90)]).unwrap())
            .collect();
        for c in &caches {
            storage.prepare(&mut ctx, c, Transformation::IDENTITY);
        }
        storage.flush_pending(&mut ctx);
        assert_eq!(ctx.allocs, 1);
        assert_eq!(ctx.resizes, 0);
        assert_eq!(storage.spare_layers.len(), 0);

        // Drop 49 of 50 caches: slab stays alive for the 1 survivor.
        let survivor = caches.pop().unwrap();
        drop(caches);
        storage.trim();
        assert_eq!(storage.uploads.len(), 1);
        assert_eq!(storage.slabs[0].as_ref().unwrap().live_count, 1);
        assert_eq!(storage.spare_layers.len(), 0);
        assert!(storage.get(&survivor).is_some());

        // Drop the last survivor: slab recycles into spare_layers and SlabId(0) is freed.
        drop(survivor);
        storage.trim();
        assert!(storage.uploads.is_empty());
        assert!(storage.slabs[0].is_none());
        assert_eq!(storage.free_slab_ids, vec![0]);
        assert_eq!(storage.spare_layers.len(), 1);

        // Reopen 50 new canvases of the same size: reuses recycled slab with 0 allocs & 0 resizes.
        let reopened: Vec<Cache> = (0..50)
            .map(|_| Cache::new(vec![solid_mesh(70, 90)]).unwrap())
            .collect();
        for c in &reopened {
            storage.prepare(&mut ctx, c, Transformation::IDENTITY);
        }
        storage.flush_pending(&mut ctx);
        assert_eq!(ctx.allocs, 1);
        assert_eq!(ctx.resizes, 0);
        assert_eq!(storage.spare_layers.len(), 0);
        assert_eq!(storage.slabs.len(), 1);
        assert_eq!(storage.slabs[0].as_ref().unwrap().live_count, 50);
    }
}
