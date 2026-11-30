//! A [`wgpu`] renderer for [Iced].
//!
//! ![The native path of the Iced ecosystem](https://github.com/iced-rs/iced/blob/0525d76ff94e828b7b21634fa94a747022001c83/docs/graphs/native.png?raw=true)
//!
//! [`wgpu`] supports most modern graphics backends: Vulkan, Metal, DX11, and
//! DX12 (OpenGL and WebGL are still WIP). Additionally, it will support the
//! incoming [WebGPU API].
//!
//! Currently, `iced_wgpu` supports the following primitives:
//! - Text, which is rendered using [`glyphon`].
//! - Quads or rectangles, with rounded borders and a solid background color.
//! - Clip areas, useful to implement scrollables or hide overflowing content.
//! - Images and SVG, loaded from memory or the file system.
//! - Meshes of triangles, useful to draw geometry freely.
//!
//! [Iced]: https://github.com/iced-rs/iced
//! [`wgpu`]: https://github.com/gfx-rs/wgpu-rs
//! [WebGPU API]: https://gpuweb.github.io/gpuweb/
//! [`glyphon`]: https://github.com/grovesNL/glyphon
#![doc(
    html_logo_url = "https://raw.githubusercontent.com/iced-rs/iced/9ab6923e943f784985e9ef9ca28b10278297225d/docs/logo.svg"
)]
#![cfg_attr(docsrs, feature(doc_auto_cfg))]
#![allow(missing_docs)]
pub mod bench;
pub mod frame;
pub mod layer;
pub mod primitive;
pub mod settings;
pub mod window;

#[cfg(feature = "geometry")]
pub mod geometry;

mod buffer;
mod color;
mod engine;
mod passbench;
mod quad;
mod text;
mod triangle;

#[cfg(any(feature = "image", feature = "svg"))]
#[path = "image/mod.rs"]
mod image;

#[cfg(not(any(feature = "image", feature = "svg")))]
#[path = "image/null.rs"]
mod image;

use buffer::Buffer;

pub use iced_graphics as graphics;
pub use iced_graphics::core;

pub use wgpu;

pub use engine::Engine;
pub use layer::Layer;
pub use primitive::Primitive;
pub use settings::Settings;

#[cfg(feature = "geometry")]
pub use geometry::Geometry;

use crate::core::{
    Background, Color, Font, Pixels, Point, Rectangle, Size, Transformation,
    Vector,
};
use crate::graphics::text::{Editor, Paragraph};
use crate::graphics::Viewport;

/// A [`wgpu`] graphics renderer for [`iced`].
///
/// [`wgpu`]: https://github.com/gfx-rs/wgpu-rs
/// [`iced`]: https://github.com/iced-rs/iced
#[allow(missing_debug_implementations)]
pub struct Renderer {
    default_font: Font,
    default_text_size: Pixels,
    layers: layer::Stack,

    triangle_storage: triangle::Storage,
    text_storage: text::Storage,
    text_viewport: text::Viewport,

    // TODO: Centralize all the image feature handling
    #[cfg(any(feature = "svg", feature = "image"))]
    image_cache: std::cell::RefCell<image::Cache>,
}

impl Renderer {
    pub fn new(
        device: &wgpu::Device,
        engine: &Engine,
        default_font: Font,
        default_text_size: Pixels,
    ) -> Self {
        Self {
            default_font,
            default_text_size,
            layers: layer::Stack::new(),

            triangle_storage: triangle::Storage::new(),
            text_storage: text::Storage::new(),
            text_viewport: engine.text_pipeline.create_viewport(device),

            #[cfg(any(feature = "svg", feature = "image"))]
            image_cache: std::cell::RefCell::new(
                engine.create_image_cache(device),
            ),
        }
    }

    pub fn present<T: AsRef<str>>(
        &mut self,
        engine: &mut Engine,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        clear_color: Option<Color>,
        format: wgpu::TextureFormat,
        frame: &wgpu::TextureView,
        viewport: &Viewport,
        overlay: &[T],
    ) {
        self.draw_overlay(overlay, viewport);

        // Homeview: make the frame available to primitives before they are prepared.
        let physical_size = viewport.physical_size();
        frame::update(
            &mut engine.primitive_storage,
            device,
            frame,
            engine.frame_readable,
            (physical_size.width, physical_size.height),
            format,
        );

        self.prepare(engine, device, queue, format, encoder, viewport);
        // Homeview: time the recording of the passes for `--bench`.
        let started = bench::start();
        self.render(engine, encoder, frame, clear_color, viewport);
        bench::finish(bench::Phase::Encode, started);

        self.triangle_storage.trim();
        self.text_storage.trim();

        #[cfg(any(feature = "svg", feature = "image"))]
        self.image_cache.borrow_mut().trim();
    }

    fn prepare(
        &mut self,
        engine: &mut Engine,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        _format: wgpu::TextureFormat,
        encoder: &mut wgpu::CommandEncoder,
        viewport: &Viewport,
    ) {
        let scale_factor = viewport.scale_factor() as f32;

        let started = bench::start();
        self.text_viewport.update(queue, viewport.physical_size());
        bench::finish(bench::Phase::Text, started);

        let mut text_atlas_full = false;

        for layer in self.layers.iter_mut() {
            if !layer.quads.is_empty() {
                // Homeview: time each kind of preparation for `--bench`.
                let started = bench::start();
                engine.quad_pipeline.prepare(
                    device,
                    encoder,
                    &mut engine.staging_belt,
                    &layer.quads,
                    viewport.projection(),
                    scale_factor,
                );
                bench::finish(bench::Phase::Quads, started);
            }

            if !layer.triangles.is_empty() {
                let started = bench::start();
                engine.triangle_pipeline.prepare(
                    device,
                    encoder,
                    &mut engine.staging_belt,
                    &mut self.triangle_storage,
                    &layer.triangles,
                    Transformation::scale(scale_factor),
                    viewport.physical_size(),
                );
                bench::finish(bench::Phase::Meshes, started);
            }

            if !layer.primitives.is_empty() {
                let started = bench::start();
                for instance in &layer.primitives {
                    instance.primitive.prepare(
                        device,
                        queue,
                        engine.format,
                        &mut engine.primitive_storage,
                        &instance.bounds,
                        viewport,
                    );
                }
                bench::finish(bench::Phase::Primitives, started);
            }

            #[cfg(any(feature = "svg", feature = "image"))]
            if !layer.images.is_empty() {
                let started = bench::start();
                engine.image_pipeline.prepare(
                    device,
                    encoder,
                    &mut engine.staging_belt,
                    &mut self.image_cache.borrow_mut(),
                    &layer.images,
                    viewport.projection(),
                    scale_factor,
                );
                bench::finish(bench::Phase::Images, started);
            }

            if !layer.text.is_empty() && !text_atlas_full {
                let started = bench::start();
                if !engine.text_pipeline.prepare(
                    device,
                    queue,
                    &self.text_viewport,
                    encoder,
                    &mut self.text_storage,
                    &layer.text,
                    layer.bounds,
                    Transformation::scale(scale_factor),
                ) {
                    text_atlas_full = true;
                }
                bench::finish(bench::Phase::Text, started);
            }
        }

        if self.triangle_storage.has_pending() {
            // Homeview: upload all newly queued cached canvases from this frame's layers
            // into one shared slab so screen opens issue 1 copy per GPU buffer instead of
            // 3 per canvas.
            let started = bench::start();
            engine.triangle_pipeline.flush_cached(
                device,
                encoder,
                &mut engine.staging_belt,
                &mut self.triangle_storage,
            );
            bench::finish(bench::Phase::Meshes, started);
        }

        if text_atlas_full {
            // Homeview: if the glyph atlas fills up at the device's max texture size, drop
            // Pass 1's TextRenderers (avoiding StagingBelt::recall() on the unsubmitted
            // encoder), trim unused glyphs, and re-prepare every text layer from layer 0 so no
            // layer keeps stale UV coordinates. If fragmented shelves still overflow, recreate
            // a fresh unfragmented atlas and re-prepare cleanly.
            let started = bench::start();
            engine.text_pipeline.trim_atlas_and_reset();
            let mut still_full = false;
            for layer in self.layers.iter() {
                if !layer.text.is_empty() && !still_full {
                    if !engine.text_pipeline.prepare(
                        device,
                        queue,
                        &self.text_viewport,
                        encoder,
                        &mut self.text_storage,
                        &layer.text,
                        layer.bounds,
                        Transformation::scale(scale_factor),
                    ) {
                        still_full = true;
                    }
                }
            }
            if still_full {
                engine.text_pipeline.recreate_atlas_and_reset(device, queue);
                for layer in self.layers.iter() {
                    if !layer.text.is_empty() {
                        let _ = engine.text_pipeline.prepare(
                            device,
                            queue,
                            &self.text_viewport,
                            encoder,
                            &mut self.text_storage,
                            &layer.text,
                            layer.bounds,
                            Transformation::scale(scale_factor),
                        );
                    }
                }
            }
            bench::finish(bench::Phase::Text, started);
        }
    }

    fn render(
        &mut self,
        engine: &mut Engine,
        encoder: &mut wgpu::CommandEncoder,
        frame: &wgpu::TextureView,
        clear_color: Option<Color>,
        viewport: &Viewport,
    ) {
        let engine = &*engine;

        let scale_factor = viewport.scale_factor() as f32;
        let physical_bounds = Rectangle::<f32>::from(Rectangle::with_size(
            viewport.physical_size(),
        ));

        let scale = Transformation::scale(scale_factor);

        // Homeview: first list what each layer draws, in iced's order, marking what needs a
        // pass of its own. A render pass is then opened only where something is drawn into
        // it: on a tile-based chip every pass loads and stores the whole frame, so a pass that
        // is ended for meshes or primitives and opened again costs two full-frame passes,
        // and one opened after the last drawing costs one for nothing.
        let mut steps = Vec::new();
        // Homeview: a measuring run may leave kinds of drawing out (never in normal use).
        let skip = passbench::skip();

        for (index, layer) in self.layers.iter().enumerate() {
            let Some(physical_bounds) =
                physical_bounds.intersection(&(layer.bounds * scale))
            else {
                continue;
            };

            let Some(scissor_rect) = physical_bounds.snap() else {
                continue;
            };

            let step = |part| Step {
                layer: index,
                physical_bounds,
                scissor_rect,
                part,
            };

            if !layer.quads.is_empty() && !skip.quads {
                steps.push(step(Part::Quads));
            }

            if !layer.triangles.is_empty() && !skip.meshes {
                steps.push(step(
                    if engine.triangle_pipeline.draws_in_frame_pass() {
                        Part::Meshes
                    } else {
                        Part::MeshesApart
                    },
                ));
            }

            for (i, instance) in layer.primitives.iter().enumerate() {
                if skip.primitives {
                    break;
                }
                if let Some(clip_bounds) = (instance.bounds * scale)
                    .intersection(&physical_bounds)
                    .and_then(Rectangle::snap)
                {
                    steps.push(step(if instance.primitive.draws_in_pass() {
                        Part::Primitive(i, clip_bounds)
                    } else {
                        Part::PrimitiveApart(i, clip_bounds)
                    }));
                }
            }

            #[cfg(any(feature = "svg", feature = "image"))]
            if !layer.images.is_empty() && !skip.images {
                steps.push(step(Part::Images));
            }

            if !layer.text.is_empty() && !skip.text {
                steps.push(step(Part::Text));
            }
        }

        // Homeview: primitives' own offscreen work, before the first pass on the frame.
        let layers = self.layers.as_slice();
        for step in &steps {
            if let Part::Primitive(i, _) | Part::PrimitiveApart(i, _) = step.part
            {
                layers[step.layer].primitives[i]
                    .primitive
                    .encode_before(encoder, &engine.primitive_storage);
            }
        }

        let mut quad_layer = 0;
        let mut mesh_layer = 0;
        let mut text_layer = 0;

        #[cfg(any(feature = "svg", feature = "image"))]
        let mut image_layer = 0;
        #[cfg(any(feature = "svg", feature = "image"))]
        let image_cache = self.image_cache.borrow();

        let mut next = 0;
        let mut opened_after = None;

        // The first pass is always opened, because it clears the frame.
        while opened_after.is_none() || next < steps.len() {
            let in_pass = steps
                .get(next)
                .is_some_and(|step: &Step| step.part.in_pass());

            if opened_after.is_some() && !in_pass {
                let step = &steps[next];
                let layer = &layers[step.layer];

                match step.part {
                    Part::MeshesApart => {
                        mesh_layer += engine.triangle_pipeline.render(
                            encoder,
                            frame,
                            &self.triangle_storage,
                            mesh_layer,
                            &layer.triangles,
                            step.physical_bounds,
                            scale,
                        );
                        opened_after = Some("iced after meshes");
                    }
                    Part::PrimitiveApart(i, clip_bounds) => {
                        layer.primitives[i].primitive.render(
                            encoder,
                            &engine.primitive_storage,
                            frame,
                            &clip_bounds,
                        );
                        opened_after = Some("iced after primitives");
                    }
                    _ => unreachable!("only steps apart are drawn here"),
                }

                next += 1;
                continue;
            }

            let load = match (opened_after, clear_color) {
                (None, Some(background_color)) => wgpu::LoadOp::Clear({
                    let [r, g, b, a] =
                        graphics::color::pack(background_color).components();

                    wgpu::Color {
                        r: f64::from(r),
                        g: f64::from(g),
                        b: f64::from(b),
                        a: f64::from(a),
                    }
                }),
                _ => wgpu::LoadOp::Load,
            };

            // Homeview: count render passes for `--bench`.
            bench::pass_named(opened_after.unwrap_or("iced first"));
            opened_after = Some("iced");

            let mut render_pass =
                encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("iced_wgpu render pass"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: frame,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load,
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                });

            while let Some(step) =
                steps.get(next).filter(|step| step.part.in_pass())
            {
                let layer = &layers[step.layer];

                match step.part {
                    Part::Quads => {
                        engine.quad_pipeline.render(
                            quad_layer,
                            step.scissor_rect,
                            &layer.quads,
                            &mut render_pass,
                        );

                        quad_layer += 1;
                    }
                    Part::Meshes => {
                        mesh_layer += engine.triangle_pipeline.render_in_pass(
                            &self.triangle_storage,
                            mesh_layer,
                            &layer.triangles,
                            step.physical_bounds,
                            scale,
                            &mut render_pass,
                        );
                    }
                    Part::Primitive(i, clip_bounds) => {
                        layer.primitives[i].primitive.draw(
                            &engine.primitive_storage,
                            &mut render_pass,
                            &clip_bounds,
                        );
                    }
                    #[cfg(any(feature = "svg", feature = "image"))]
                    Part::Images => {
                        engine.image_pipeline.render(
                            &image_cache,
                            image_layer,
                            step.scissor_rect,
                            &mut render_pass,
                        );

                        image_layer += 1;
                    }
                    Part::Text => {
                        text_layer += engine.text_pipeline.render(
                            &self.text_viewport,
                            &self.text_storage,
                            text_layer,
                            &layer.text,
                            step.scissor_rect,
                            &mut render_pass,
                        );
                    }
                    Part::MeshesApart | Part::PrimitiveApart(..) => {
                        unreachable!("steps apart end the pass")
                    }
                }

                next += 1;
            }
        }
    }

    fn draw_overlay(
        &mut self,
        overlay: &[impl AsRef<str>],
        viewport: &Viewport,
    ) {
        use crate::core::alignment;
        use crate::core::text::Renderer as _;
        use crate::core::Renderer as _;

        self.with_layer(
            Rectangle::with_size(viewport.logical_size()),
            |renderer| {
                for (i, line) in overlay.iter().enumerate() {
                    let text = crate::core::Text {
                        content: line.as_ref().to_owned(),
                        bounds: viewport.logical_size(),
                        size: Pixels(20.0),
                        line_height: core::text::LineHeight::default(),
                        font: Font::MONOSPACE,
                        horizontal_alignment: alignment::Horizontal::Left,
                        vertical_alignment: alignment::Vertical::Top,
                        shaping: core::text::Shaping::Basic,
                        wrapping: core::text::Wrapping::Word,
                    };

                    renderer.fill_text(
                        text.clone(),
                        Point::new(11.0, 11.0 + 25.0 * i as f32),
                        Color::new(0.9, 0.9, 0.9, 1.0),
                        Rectangle::with_size(Size::INFINITY),
                    );

                    renderer.fill_text(
                        text,
                        Point::new(11.0, 11.0 + 25.0 * i as f32)
                            + Vector::new(-1.0, -1.0),
                        Color::BLACK,
                        Rectangle::with_size(Size::INFINITY),
                    );
                }
            },
        );
    }
}

/// Homeview: one thing a layer draws, in the order iced draws it (see `Renderer::render`).
#[derive(Debug, Clone, Copy)]
struct Step {
    layer: usize,
    physical_bounds: Rectangle,
    scissor_rect: Rectangle<u32>,
    part: Part,
}

/// Homeview: what a [`Step`] draws.
#[derive(Debug, Clone, Copy)]
enum Part {
    Quads,
    /// Meshes drawn in the open pass (no edge smoothing).
    Meshes,
    /// Meshes with edge smoothing: drawn into a multisampled texture and blitted onto the
    /// frame, in passes of their own.
    MeshesApart,
    /// A primitive drawn in the open pass, with its clip bounds.
    Primitive(usize, Rectangle<u32>),
    /// A primitive that records passes of its own, with its clip bounds.
    PrimitiveApart(usize, Rectangle<u32>),
    #[cfg(any(feature = "svg", feature = "image"))]
    Images,
    Text,
}

impl Part {
    /// Whether this is drawn inside the frame's open render pass.
    fn in_pass(self) -> bool {
        !matches!(self, Part::MeshesApart | Part::PrimitiveApart(..))
    }
}

impl core::Renderer for Renderer {
    fn start_layer(&mut self, bounds: Rectangle) {
        self.layers.push_clip(bounds);
    }

    fn end_layer(&mut self) {
        self.layers.pop_clip();
    }

    fn start_transformation(&mut self, transformation: Transformation) {
        self.layers.push_transformation(transformation);
    }

    fn end_transformation(&mut self) {
        self.layers.pop_transformation();
    }

    fn fill_quad(
        &mut self,
        quad: core::renderer::Quad,
        background: impl Into<Background>,
    ) {
        let (layer, transformation) = self.layers.current_mut();
        layer.draw_quad(quad, background.into(), transformation);
    }

    fn clear(&mut self) {
        self.layers.clear();
    }
}

impl core::text::Renderer for Renderer {
    type Font = Font;
    type Paragraph = Paragraph;
    type Editor = Editor;

    const ICON_FONT: Font = Font::with_name("Iced-Icons");
    const CHECKMARK_ICON: char = '\u{f00c}';
    const ARROW_DOWN_ICON: char = '\u{e800}';

    fn default_font(&self) -> Self::Font {
        self.default_font
    }

    fn default_size(&self) -> Pixels {
        self.default_text_size
    }

    fn fill_paragraph(
        &mut self,
        text: &Self::Paragraph,
        position: Point,
        color: Color,
        clip_bounds: Rectangle,
    ) {
        let (layer, transformation) = self.layers.current_mut();

        layer.draw_paragraph(
            text,
            position,
            color,
            clip_bounds,
            transformation,
        );
    }

    fn fill_editor(
        &mut self,
        editor: &Self::Editor,
        position: Point,
        color: Color,
        clip_bounds: Rectangle,
    ) {
        let (layer, transformation) = self.layers.current_mut();
        layer.draw_editor(editor, position, color, clip_bounds, transformation);
    }

    fn fill_text(
        &mut self,
        text: core::Text,
        position: Point,
        color: Color,
        clip_bounds: Rectangle,
    ) {
        let (layer, transformation) = self.layers.current_mut();
        layer.draw_text(text, position, color, clip_bounds, transformation);
    }
}

#[cfg(feature = "image")]
impl core::image::Renderer for Renderer {
    type Handle = core::image::Handle;

    fn measure_image(&self, handle: &Self::Handle) -> Size<u32> {
        self.image_cache.borrow_mut().measure_image(handle)
    }

    fn draw_image(&mut self, image: core::Image, bounds: Rectangle) {
        let (layer, transformation) = self.layers.current_mut();
        layer.draw_raster(image, bounds, transformation);
    }
}

#[cfg(feature = "svg")]
impl core::svg::Renderer for Renderer {
    fn measure_svg(&self, handle: &core::svg::Handle) -> Size<u32> {
        self.image_cache.borrow_mut().measure_svg(handle)
    }

    fn draw_svg(&mut self, svg: core::Svg, bounds: Rectangle) {
        let (layer, transformation) = self.layers.current_mut();
        layer.draw_svg(svg, bounds, transformation);
    }
}

impl graphics::mesh::Renderer for Renderer {
    fn draw_mesh(&mut self, mesh: graphics::Mesh) {
        let (layer, transformation) = self.layers.current_mut();
        layer.draw_mesh(mesh, transformation);
    }
}

#[cfg(feature = "geometry")]
impl graphics::geometry::Renderer for Renderer {
    type Geometry = Geometry;
    type Frame = geometry::Frame;

    fn new_frame(&self, size: Size) -> Self::Frame {
        geometry::Frame::new(size)
    }

    fn draw_geometry(&mut self, geometry: Self::Geometry) {
        let (layer, transformation) = self.layers.current_mut();

        match geometry {
            Geometry::Live {
                meshes,
                images,
                text,
            } => {
                layer.draw_mesh_group(meshes, transformation);

                for image in images {
                    layer.draw_image(image, transformation);
                }

                layer.draw_text_group(text, transformation);
            }
            Geometry::Cached(cache) => {
                if let Some(meshes) = cache.meshes {
                    layer.draw_mesh_cache(meshes, transformation);
                }

                if let Some(images) = cache.images {
                    for image in images.iter().cloned() {
                        layer.draw_image(image, transformation);
                    }
                }

                if let Some(text) = cache.text {
                    layer.draw_text_cache(text, transformation);
                }
            }
        }
    }
}

impl primitive::Renderer for Renderer {
    fn draw_primitive(&mut self, bounds: Rectangle, primitive: impl Primitive) {
        let (layer, transformation) = self.layers.current_mut();
        layer.draw_primitive(bounds, Box::new(primitive), transformation);
    }
}

impl graphics::compositor::Default for crate::Renderer {
    type Compositor = window::Compositor;
}
