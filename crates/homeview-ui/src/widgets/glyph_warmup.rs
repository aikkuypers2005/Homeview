//! Startup glyph atlas warm-up.
//!
//! Without this, opening Spotify, Weather, or Settings for the first time rasterizes hundreds
//! of glyphs into `glyphon`'s atlas mid-tap. Paired with `iced_wgpu`'s retained text atlas (T1),
//! this zero-size overlay warms the core Inter `(font, size)` pairs across all four horizontal
//! subpixel bins once on the very first frame, positioned far off-screen so `glyphon` caches
//! every glyph in the atlas and clips out every vertex before drawing anything.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use iced::advanced::layout::{self, Layout};
use iced::advanced::renderer;
use iced::advanced::text::{self, Renderer as _};
use iced::advanced::widget::{tree, Tree, Widget};
use iced::alignment::{Horizontal, Vertical};
use iced::widget::shader::{wgpu, Primitive, Storage, Viewport};
use iced::{Color, Element, Font, Length, Pixels, Point, Rectangle, Renderer, Size, Theme};
use iced_wgpu::primitive::Renderer as _;

use crate::theme::{self, UiAccessSettings};

/// Core ASCII letters, digits, and common UI punctuation used across Home, Spotify, Weather,
/// Settings, Lights, Sonos, and Cameras. Kept compact so startup warm-up stays under ~15% of
/// T1b's pre-grown 2048x2048 atlas, leaving plenty of headroom for all 20 screens plus Setup's
/// 220 px Borel greetings without growing to 4096x4096 or hitting `AtlasFull`.
const CHARSET_TEXT: &str = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789.,:-/%°";

/// Uppercase section headers (e.g. Weather bento 12 px Bold).
const CHARSET_CAPS: &str = "ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789-";

/// `cosmic-text` bins horizontal glyph positions into 4 subpixel quarters (`0.0, 0.25, 0.5, 0.75`);
/// Y positions are truncated to integers (`SubpixelBin::Zero`).
const ALL_BINS: &[f32] = &[0.0, 0.25, 0.5, 0.75];
/// Half-pixel bins for secondary/headline sizes to halve their atlas footprint while warming
/// the most common alignments.
const HALF_BINS: &[f32] = &[0.0, 0.5];

/// Hot `<= 20 px` `(font, base_sizes, charset, subpixel_offsets)` runs warmed once on the first
/// prepared frame. Large display sizes (28/40/84 px) only draw a handful of glyphs per screen
/// and would occupy tall atlas shelves disproportionate to their ~1-2 ms first-use cost.
const WARMUP_SPECS: &[(Font, &[f32], &str, &[f32])] = &[
    // Core body & list text (highest glyph count across Spotify, Settings, Weather, Wi-Fi):
    (theme::FONT_REGULAR, &[14.0, 16.0], CHARSET_TEXT, ALL_BINS),
    (
        theme::FONT_SEMIBOLD,
        &[14.0, 15.0, 16.0],
        CHARSET_TEXT,
        ALL_BINS,
    ),
    // Secondary captions, section headers, and headlines (2 bins to keep atlas lean):
    (theme::FONT_REGULAR, &[13.0], CHARSET_TEXT, HALF_BINS),
    (theme::FONT_SEMIBOLD, &[18.0, 20.0], CHARSET_TEXT, HALF_BINS),
    (theme::FONT_BOLD, &[12.0], CHARSET_CAPS, HALF_BINS),
    (theme::FONT_BOLD, &[16.0, 20.0], CHARSET_TEXT, HALF_BINS),
];

/// Returns the deduplicated `(font, pixel_size, text, offsets)` runs to warm for `access`.
fn warmup_runs(access: UiAccessSettings) -> Vec<(Font, f32, &'static str, &'static [f32])> {
    let mut runs: Vec<(Font, f32, &'static str, &'static [f32])> = Vec::new();
    for &(font, base_sizes, chars, offsets) in WARMUP_SPECS {
        for &base in base_sizes {
            let px = access.px(base);
            if let Some(existing) = runs
                .iter_mut()
                .find(|(f, s, c, _)| *f == font && *s == px && *c == chars)
            {
                if offsets.len() > existing.3.len() {
                    existing.3 = offsets;
                }
            } else {
                runs.push((font, px, chars, offsets));
            }
        }
    }
    runs
}

/// Zero-size overlay widget that warms the glyph atlas once on the first frame, drawing zero
/// visible pixels.
pub fn glyph_warmup<'a, Message: 'a>(access: UiAccessSettings) -> Element<'a, Message> {
    Element::new(GlyphWarmup { access })
}

struct GlyphWarmup {
    access: UiAccessSettings,
}

#[derive(Default)]
struct State {
    done: Arc<AtomicBool>,
}

/// Zero-bounds no-op primitive whose `prepare` runs only when the frame actually reaches
/// `Renderer::prepare` inside `compositor.present()`. Setting `done` here instead of inside
/// `Widget::draw` prevents `iced_winit`'s startup viewport-resize double-draw (which calls
/// `renderer.clear()` between the two `ui.draw()` calls) from discarding the warmup runs before
/// `glyphon` ever sees them.
#[derive(Debug)]
struct WarmupAck {
    done: Arc<AtomicBool>,
    run_count: usize,
}

impl Primitive for WarmupAck {
    fn prepare(
        &self,
        _device: &wgpu::Device,
        _queue: &wgpu::Queue,
        _format: wgpu::TextureFormat,
        _storage: &mut Storage,
        _bounds: &Rectangle,
        _viewport: &Viewport,
    ) {
        if !self.done.swap(true, Ordering::AcqRel) {
            tracing::debug!(
                "Warmed {} startup glyph runs into text atlas",
                self.run_count
            );
        }
    }

    fn render(
        &self,
        _encoder: &mut wgpu::CommandEncoder,
        _storage: &Storage,
        _target: &wgpu::TextureView,
        _clip_bounds: &Rectangle<u32>,
    ) {
    }
}

impl<Message> Widget<Message, Theme, Renderer> for GlyphWarmup {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State::default())
    }

    fn size(&self) -> Size<Length> {
        Size::new(Length::Fixed(0.0), Length::Fixed(0.0))
    }

    fn layout(
        &self,
        _tree: &mut Tree,
        _renderer: &Renderer,
        _limits: &layout::Limits,
    ) -> layout::Node {
        layout::Node::new(Size::ZERO)
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        _theme: &Theme,
        _style: &renderer::Style,
        _layout: Layout<'_>,
        _cursor: iced::mouse::Cursor,
        viewport: &Rectangle,
    ) {
        let state = tree.state.downcast_ref::<State>();
        if state.done.load(Ordering::Acquire) {
            return;
        }

        // Intersects `layer_bounds` so `iced_wgpu::text` hands the runs to `glyphon`, while
        // the `y = -10_000` origin ensures every glyph is clipped out before vertex emission
        // (zero vertices, zero draw calls, zero pixels touched).
        let clip = Rectangle::new(viewport.position(), Size::new(1.0, 1.0));
        let bounds = Size::new(100_000.0, 200.0);
        let runs = warmup_runs(self.access);

        for &(font, px, chars, offsets) in &runs {
            for &offset in offsets {
                renderer.fill_text(
                    text::Text {
                        content: chars.to_string(),
                        bounds,
                        size: Pixels(px),
                        line_height: text::LineHeight::default(),
                        font,
                        horizontal_alignment: Horizontal::Left,
                        vertical_alignment: Vertical::Top,
                        shaping: text::Shaping::Advanced,
                        wrapping: text::Wrapping::None,
                    },
                    Point::new(-10_000.0 + offset, -10_000.0),
                    Color::TRANSPARENT,
                    clip,
                );
            }
        }

        // Zero-size bounds are culled before `Renderer::render` (0 passes, 0 draws), while
        // `Renderer::prepare` always runs `WarmupAck::prepare` alongside `text_pipeline.prepare`.
        renderer.draw_primitive(
            Rectangle::new(Point::new(-1.0, -1.0), Size::ZERO),
            WarmupAck {
                done: Arc::clone(&state.done),
                run_count: runs.len(),
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use homeview_core::accounts::TextSize;

    #[test]
    fn warmup_runs_scale_with_text_size_and_stay_compact() {
        let default = warmup_runs(UiAccessSettings::default());
        assert_eq!(default.len(), 11);
        for (i, a) in default.iter().enumerate() {
            for b in &default[i + 1..] {
                assert_ne!((a.0, a.1, a.2), (b.0, b.1, b.2));
            }
        }

        let large = warmup_runs(UiAccessSettings {
            text_size: TextSize::Large,
            ..UiAccessSettings::default()
        });
        assert!(large.iter().any(|(_, px, _, _)| *px > 20.0));
    }
}
