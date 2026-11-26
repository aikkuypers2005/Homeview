//! A translucent surface with the background blurred through it, like the materials behind
//! Apple's Dock, banners and keyboard.

use std::sync::atomic::{AtomicBool, Ordering};

use iced::advanced::layout::{self, Layout};
use iced::advanced::renderer::{self, Renderer as _};
use iced::advanced::widget::{Operation, Tree, Widget};
use iced::advanced::{overlay, Clipboard, Shell};
use iced::{event, mouse};
use iced::{Background, Border, Color, Element, Event, Length, Rectangle, Renderer, Size, Theme, Vector};

use super::{blur, capture, composite, Look, Slot};

static BLUR_WANTED: AtomicBool = AtomicBool::new(true);

/// Turns blurred surfaces on or off (the graphics level decides). Off, they are drawn solid,
/// which is what Apple's "Reduce Transparency" looks like.
pub fn set_blur_wanted(wanted: bool) {
    BLUR_WANTED.store(wanted, Ordering::Relaxed);
}

/// True when blurred surfaces should be drawn: wanted, and possible on this graphics driver.
pub fn blur_enabled() -> bool {
    BLUR_WANTED.load(Ordering::Relaxed) && super::available()
}

/// How far around the surface the background is read, so the blur at the edges includes what
/// lies just outside.
const BLEED: f32 = 48.0;
/// The dark wash and colour boost that turn a plain blur into Apple's dark material.
const MATERIAL_WASH: Color = Color::from_rgb(0.07, 0.07, 0.08);
const MATERIAL_WASH_AMOUNT: f32 = 0.58;
const MATERIAL_SATURATION: f32 = 1.8;
const HAIRLINE: Color = Color::from_rgba(1.0, 1.0, 1.0, 0.14);

/// Draws `content` on a blurred, translucent surface with rounded corners. `id` must be
/// unique among the materials on screen. When blur is off or not possible the surface is
/// filled with `solid` instead.
pub fn material<'a, Message: 'a>(
    id: u64,
    corner_radius: f32,
    solid: Color,
    content: impl Into<Element<'a, Message>>,
) -> Element<'a, Message> {
    Element::new(Material {
        id,
        corner_radius,
        solid,
        content: content.into(),
    })
}

struct Material<'a, Message> {
    id: u64,
    corner_radius: f32,
    solid: Color,
    content: Element<'a, Message>,
}

/// The part of a picture of `outer` that shows `inner`, as fractions.
fn crop_of(inner: Rectangle, outer: Rectangle) -> [f32; 4] {
    let w = outer.width.max(1.0);
    let h = outer.height.max(1.0);
    [
        (inner.x - outer.x) / w,
        (inner.y - outer.y) / h,
        (inner.x + inner.width - outer.x) / w,
        (inner.y + inner.height - outer.y) / h,
    ]
}

impl<Message> Widget<Message, Theme, Renderer> for Material<'_, Message> {
    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.content)]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_ref(&self.content));
    }

    fn size(&self) -> Size<Length> {
        self.content.as_widget().size()
    }

    fn layout(
        &self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        self.content
            .as_widget()
            .layout(&mut tree.children[0], renderer, limits)
    }

    fn operate(
        &self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        operation: &mut dyn Operation,
    ) {
        self.content
            .as_widget()
            .operate(&mut tree.children[0], layout, renderer, operation);
    }

    fn on_event(
        &mut self,
        tree: &mut Tree,
        event: Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        viewport: &Rectangle,
    ) -> event::Status {
        self.content.as_widget_mut().on_event(
            &mut tree.children[0],
            event,
            layout,
            cursor,
            renderer,
            clipboard,
            shell,
            viewport,
        )
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &Renderer,
    ) -> mouse::Interaction {
        self.content.as_widget().mouse_interaction(
            &tree.children[0],
            layout,
            cursor,
            viewport,
            renderer,
        )
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        let bounds = layout.bounds();
        let outline = |fill: Option<Color>| renderer::Quad {
            bounds,
            border: Border {
                color: HAIRLINE,
                width: 1.0,
                radius: self.corner_radius.into(),
            },
            shadow: if fill.is_some() {
                iced::Shadow {
                    color: Color::from_rgba(0.0, 0.0, 0.0, 0.28),
                    offset: Vector::new(0.0, 8.0),
                    blur_radius: 24.0,
                }
            } else {
                iced::Shadow::default()
            },
        };

        let region = bounds.expand(BLEED).intersection(viewport);
        match region.filter(|_| blur_enabled()) {
            Some(region) => {
                let picture = Slot(self.id);
                let blurred = Slot(self.id ^ 0x5bd1_e995_0000_0001);
                renderer.with_layer(*viewport, |renderer| {
                    capture(renderer, region, picture, None);
                    blur(renderer, bounds, picture, blurred);
                    composite(
                        renderer,
                        bounds,
                        blurred,
                        self.id,
                        Look {
                            crop: crop_of(bounds, region),
                            corner_radius: self.corner_radius,
                            wash: MATERIAL_WASH,
                            wash_amount: MATERIAL_WASH_AMOUNT,
                            saturation: MATERIAL_SATURATION,
                            ..Look::default()
                        },
                    );
                });
                // The content goes in a layer of its own so it lands on top of the blur.
                renderer.with_layer(*viewport, |renderer| {
                    renderer.fill_quad(outline(None), Background::Color(Color::TRANSPARENT));
                    self.content.as_widget().draw(
                        &tree.children[0],
                        renderer,
                        theme,
                        style,
                        layout,
                        cursor,
                        viewport,
                    );
                });
            }
            None => {
                renderer.fill_quad(outline(Some(self.solid)), Background::Color(self.solid));
                self.content.as_widget().draw(
                    &tree.children[0],
                    renderer,
                    theme,
                    style,
                    layout,
                    cursor,
                    viewport,
                );
            }
        }
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Message, Theme, Renderer>> {
        self.content.as_widget_mut().overlay(
            &mut tree.children[0],
            layout,
            renderer,
            translation,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_crop_picks_the_surface_out_of_the_larger_picture() {
        let inner = Rectangle::new((100.0, 50.0).into(), (200.0, 100.0).into());
        let outer = inner.expand(50.0);
        let crop = crop_of(inner, outer);
        for (got, want) in crop.iter().zip([1.0 / 6.0, 0.25, 5.0 / 6.0, 0.75]) {
            assert!((got - want).abs() < 1e-5, "{crop:?}");
        }
    }
}
