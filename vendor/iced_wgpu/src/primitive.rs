//! Draw custom primitives.
use crate::core::{self, Rectangle};
use crate::graphics::Viewport;

use rustc_hash::FxHashMap;
use std::any::{Any, TypeId};
use std::fmt::Debug;

/// A batch of primitives.
pub type Batch = Vec<Instance>;

/// A set of methods which allows a [`Primitive`] to be rendered.
pub trait Primitive: Debug + Send + Sync + 'static {
    /// Processes the [`Primitive`], allowing for GPU buffer allocation.
    fn prepare(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        format: wgpu::TextureFormat,
        storage: &mut Storage,
        bounds: &Rectangle,
        viewport: &Viewport,
    );

    /// Renders the [`Primitive`].
    fn render(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        storage: &Storage,
        target: &wgpu::TextureView,
        clip_bounds: &Rectangle<u32>,
    );

    /// Homeview: whether this primitive draws into the frame's open render pass with
    /// [`draw`](Self::draw) instead of recording passes of its own with
    /// [`render`](Self::render). Asked before the pass is touched, so it must not depend on
    /// anything that happens while drawing. On a tile-based chip every pass of its own loads
    /// and stores the whole frame.
    fn draws_in_pass(&self) -> bool {
        false
    }

    /// Homeview: draws the primitive inside the frame's open render pass, at the same place
    /// in the layer's order where [`render`](Self::render) would have run. Only called when
    /// [`draws_in_pass`](Self::draws_in_pass) is true, and only when `clip_bounds` is not
    /// empty. It sets its own pipeline, bindings and scissor, and must not sample the frame
    /// it draws into.
    fn draw<'a>(
        &self,
        _storage: &'a Storage,
        _render_pass: &mut wgpu::RenderPass<'a>,
        _clip_bounds: &Rectangle<u32>,
    ) {
    }

    /// Homeview: work on the primitive's own textures that does not read the frame, recorded
    /// after every primitive of the frame has been prepared and before the frame's first
    /// render pass, in layer and instance order. Only called for primitives that are drawn
    /// this frame (their clip bounds are not empty).
    fn encode_before(
        &self,
        _encoder: &mut wgpu::CommandEncoder,
        _storage: &Storage,
    ) {
    }
}

#[derive(Debug)]
/// An instance of a specific [`Primitive`].
pub struct Instance {
    /// The bounds of the [`Instance`].
    pub bounds: Rectangle,

    /// The [`Primitive`] to render.
    pub primitive: Box<dyn Primitive>,
}

impl Instance {
    /// Creates a new [`Instance`] with the given [`Primitive`].
    pub fn new(bounds: Rectangle, primitive: impl Primitive) -> Self {
        Instance {
            bounds,
            primitive: Box::new(primitive),
        }
    }
}

/// A renderer than can draw custom primitives.
pub trait Renderer: core::Renderer {
    /// Draws a custom primitive.
    fn draw_primitive(&mut self, bounds: Rectangle, primitive: impl Primitive);
}

/// Stores custom, user-provided types.
#[derive(Default, Debug)]
pub struct Storage {
    pipelines: FxHashMap<TypeId, Box<dyn Any + Send>>,
}

impl Storage {
    /// Returns `true` if `Storage` contains a type `T`.
    pub fn has<T: 'static>(&self) -> bool {
        self.pipelines.contains_key(&TypeId::of::<T>())
    }

    /// Inserts the data `T` in to [`Storage`].
    pub fn store<T: 'static + Send>(&mut self, data: T) {
        let _ = self.pipelines.insert(TypeId::of::<T>(), Box::new(data));
    }

    /// Returns a reference to the data with type `T` if it exists in [`Storage`].
    pub fn get<T: 'static>(&self) -> Option<&T> {
        self.pipelines.get(&TypeId::of::<T>()).map(|pipeline| {
            pipeline
                .downcast_ref::<T>()
                .expect("Value with this type does not exist in Storage.")
        })
    }

    /// Returns a mutable reference to the data with type `T` if it exists in [`Storage`].
    pub fn get_mut<T: 'static>(&mut self) -> Option<&mut T> {
        self.pipelines.get_mut(&TypeId::of::<T>()).map(|pipeline| {
            pipeline
                .downcast_mut::<T>()
                .expect("Value with this type does not exist in Storage.")
        })
    }
}
