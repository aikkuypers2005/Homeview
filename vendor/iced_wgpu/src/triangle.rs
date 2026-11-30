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

#[derive(Debug)]
struct Upload {
    layer: Layer,
    transformation: Transformation,
    version: usize,
    batch: rc::Weak<[Mesh]>,
}

#[derive(Debug, Default)]
pub struct Storage {
    uploads: FxHashMap<Id, Upload>,
    // Homeview: recycled layers from dropped cached canvases, capped by count and bytes.
    spare_layers: Vec<Layer>,
    spare_bytes: u64,
}

impl Storage {
    pub fn new() -> Self {
        Self::default()
    }

    fn get(&self, cache: &Cache) -> Option<&Upload> {
        if cache.batch.is_empty() {
            return None;
        }

        self.uploads.get(&cache.id)
    }

    fn take_or_create_layer(
        &mut self,
        device: &wgpu::Device,
        meshes: &[Mesh],
    ) -> Layer {
        let count = mesh::attribute_count_of(meshes);
        let needed = LayerCaps::for_counts(&count);
        let spare_caps: Vec<LayerCaps> =
            self.spare_layers.iter().map(Layer::caps).collect();
        if let Some(idx) = pick_spare_index(&spare_caps, needed) {
            let layer = self.spare_layers.swap_remove(idx);
            self.spare_bytes =
                self.spare_bytes.saturating_sub(layer.caps().total_bytes());
            layer
        } else {
            Layer::new(device, cached_capacity(count.indices))
        }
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
        if self.uploads.contains_key(&cache.id) {
            let upload = self.uploads.get_mut(&cache.id).unwrap();

            if !cache.batch.is_empty()
                && (upload.version != cache.version
                    || upload.transformation != new_transformation)
            {
                upload.layer.prepare(
                    device,
                    encoder,
                    belt,
                    solid,
                    gradient,
                    &cache.batch,
                    new_transformation,
                    true,
                );

                upload.batch = Rc::downgrade(&cache.batch);
                upload.version = cache.version;
                upload.transformation = new_transformation;
            }
        } else {
            let mut layer = self.take_or_create_layer(device, &cache.batch);

            if !cache.batch.is_empty() {
                layer.prepare(
                    device,
                    encoder,
                    belt,
                    solid,
                    gradient,
                    &cache.batch,
                    new_transformation,
                    true,
                );
            }

            let _ = self.uploads.insert(
                cache.id,
                Upload {
                    layer,
                    transformation: new_transformation,
                    version: 0,
                    batch: Rc::downgrade(&cache.batch),
                },
            );

            log::debug!(
                "New mesh upload: {} (total: {}, spares: {})",
                cache.id.0,
                self.uploads.len(),
                self.spare_layers.len(),
            );
        }
    }

    pub fn trim(&mut self) {
        // Homeview: recycle dropped cached layers up to MAX_SPARE_LAYERS / MAX_SPARE_BYTES
        // instead of destroying and re-allocating Vulkan buffers when screens reopen.
        let dead: Vec<Id> = self
            .uploads
            .iter()
            .filter_map(|(&id, upload)| {
                (upload.batch.strong_count() == 0).then_some(id)
            })
            .collect();

        for id in dead {
            if let Some(upload) = self.uploads.remove(&id) {
                let bytes = upload.layer.caps().total_bytes();
                if should_pool_spare(
                    self.spare_layers.len(),
                    self.spare_bytes,
                    bytes,
                ) {
                    self.spare_bytes += bytes;
                    self.spare_layers.push(upload.layer);
                }
            }
        }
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
                    layer.prepare(
                        device,
                        encoder,
                        belt,
                        &self.solid,
                        &self.gradient,
                        meshes,
                        projection * *transformation,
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
                ))
            }
            Item::Cached {
                transformation,
                cache,
            } => {
                let upload = storage.get(cache)?;

                Some((
                    &upload.layer,
                    &cache.batch,
                    screen_transformation * *transformation,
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
        let mut layer_count = 0;

        for item in batch {
            let (layer, meshes, transformation): (&'a Layer, &[Mesh], _) =
                match item {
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
                        )
                    }
                    Item::Cached {
                        transformation,
                        cache,
                    } => {
                        let Some(upload) = storage.get(cache) else {
                            continue;
                        };

                        (
                            &upload.layer,
                            &cache.batch,
                            screen_transformation * *transformation,
                        )
                    }
                };

            layer.render(
                &self.solid,
                &self.gradient,
                meshes,
                bounds,
                transformation,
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
    group: impl Iterator<Item = (&'a Layer, &'a [Mesh], Transformation)>,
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

        for (layer, meshes, transformation) in group {
            layer.render(
                solid,
                gradient,
                meshes,
                bounds,
                transformation,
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

    fn prepare(
        &mut self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        belt: &mut wgpu::util::StagingBelt,
        solid: &solid::Pipeline,
        gradient: &gradient::Pipeline,
        meshes: &[Mesh],
        transformation: Transformation,
        cached: bool,
    ) {
        // Count the total amount of vertices & indices we need to handle
        let count = mesh::attribute_count_of(meshes);

        let index_cap = if cached {
            cached_capacity(count.indices)
        } else {
            count.indices
        };
        let _ = self.index_buffer.resize(device, index_cap);

        if count.solids > 0 {
            let vertex_cap = if cached {
                cached_capacity(count.solid_vertices)
            } else {
                count.solid_vertices.max(INITIAL_VERTEX_COUNT)
            };
            let uniform_cap = count.solids.max(1);
            match &mut self.solid {
                Some(layer) => {
                    let _ = layer.vertices.resize(device, vertex_cap);
                    if layer.uniforms.resize(device, uniform_cap) {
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
                        vertex_cap,
                        uniform_cap,
                    ));
                }
            }
        } else if let Some(layer) = &mut self.solid {
            layer.vertices.clear();
            layer.uniforms.clear();
        }

        if count.gradients > 0 {
            let vertex_cap = if cached {
                cached_capacity(count.gradient_vertices)
            } else {
                count.gradient_vertices.max(INITIAL_VERTEX_COUNT)
            };
            let uniform_cap = count.gradients.max(1);
            match &mut self.gradient {
                Some(layer) => {
                    let _ = layer.vertices.resize(device, vertex_cap);
                    if layer.uniforms.resize(device, uniform_cap) {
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
                        vertex_cap,
                        uniform_cap,
                    ));
                }
            }
        } else if let Some(layer) = &mut self.gradient {
            layer.vertices.clear();
            layer.uniforms.clear();
        }

        self.index_strides.clear();
        self.index_buffer.clear();

        let mut solid_vertex_offset = 0;
        let mut solid_uniform_offset = 0;
        let mut gradient_vertex_offset = 0;
        let mut gradient_uniform_offset = 0;
        let mut index_offset = 0;

        for mesh in meshes {
            let indices = mesh.indices();

            let uniforms =
                Uniforms::new(transformation * mesh.transformation());

            index_offset += self.index_buffer.write(
                device,
                encoder,
                belt,
                index_offset,
                indices,
            );

            self.index_strides.push(indices.len() as u32);

            match mesh {
                Mesh::Solid { buffers, .. } => {
                    let layer =
                        self.solid.as_mut().expect("solid sub-layer prepared");
                    solid_vertex_offset += layer.vertices.write(
                        device,
                        encoder,
                        belt,
                        solid_vertex_offset,
                        &buffers.vertices,
                    );

                    solid_uniform_offset += layer.uniforms.write(
                        device,
                        encoder,
                        belt,
                        solid_uniform_offset,
                        &[uniforms],
                    );
                }
                Mesh::Gradient { buffers, .. } => {
                    let layer = self
                        .gradient
                        .as_mut()
                        .expect("gradient sub-layer prepared");
                    gradient_vertex_offset += layer.vertices.write(
                        device,
                        encoder,
                        belt,
                        gradient_vertex_offset,
                        &buffers.vertices,
                    );

                    gradient_uniform_offset += layer.uniforms.write(
                        device,
                        encoder,
                        belt,
                        gradient_uniform_offset,
                        &[uniforms],
                    );
                }
            }
        }
    }

    fn render<'a>(
        &'a self,
        solid: &'a solid::Pipeline,
        gradient: &'a gradient::Pipeline,
        meshes: &[Mesh],
        bounds: Rectangle,
        transformation: Transformation,
        render_pass: &mut wgpu::RenderPass<'a>,
    ) {
        let mut num_solids = 0;
        let mut num_gradients = 0;
        let mut last_is_solid = None;

        for (index, mesh) in meshes.iter().enumerate() {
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

                    if !last_is_solid.unwrap_or(false) {
                        render_pass.set_pipeline(&solid.pipeline);

                        last_is_solid = Some(true);
                    }

                    render_pass.set_bind_group(
                        0,
                        &layer.constants,
                        &[(num_solids * std::mem::size_of::<Uniforms>())
                            as u32],
                    );

                    render_pass.set_vertex_buffer(
                        0,
                        layer.vertices.slice_from_index(num_solids),
                    );

                    num_solids += 1;
                }
                Mesh::Gradient { .. } => {
                    let Some(layer) = &self.gradient else {
                        num_gradients += 1;
                        continue;
                    };

                    if last_is_solid.unwrap_or(true) {
                        render_pass.set_pipeline(&gradient.pipeline);

                        last_is_solid = Some(false);
                    }

                    render_pass.set_bind_group(
                        0,
                        &layer.constants,
                        &[(num_gradients * std::mem::size_of::<Uniforms>())
                            as u32],
                    );

                    render_pass.set_vertex_buffer(
                        0,
                        layer.vertices.slice_from_index(num_gradients),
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
}
