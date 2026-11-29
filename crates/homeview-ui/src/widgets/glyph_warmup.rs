//! Startup glyph atlas warm-up.
//!
//! Without this, opening Spotify, Weather, or Settings for the first time rasterizes hundreds
//! of glyphs into `glyphon`'s atlas mid-tap (60-244 ms on the Raspberry Pi 4). This invisible
//! widget emits every common `(font, size)` pair across all four horizontal subpixel bins on
//! the first frame (and again if `TextSize` changes), positioned far off-screen so `glyphon`
//! caches every glyph in the atlas and clips every vertex before drawing anything.

use std::cell::Cell;

use homeview_core::accounts::TextSize;
use iced::advanced::layout::{self, Layout};
use iced::advanced::renderer;
use iced::advanced::text::{self, Renderer as _};
use iced::advanced::widget::{tree, Tree, Widget};
use iced::alignment::{Horizontal, Vertical};
use iced::{Color, Element, Font, Length, Pixels, Point, Rectangle, Renderer, Size, Theme};

use crate::theme::{self, UiAccessSettings};

/// Common ASCII + Dutch/European punctuation and diacritics seen across Home, Spotify,
/// Weather, Settings, Lights, Sonos, Cameras, and the on-screen keyboard.
const CHARSET_TEXT: &str = concat!(
    "ABCDEFGHIJKLMNOPQRSTUVWXYZ",
    "abcdefghijklmnopqrstuvwxyz",
    "0123456789",
    " .,:-/%()!?&'\"+–—…·°éèëïüóöáàçñ",
);

/// Digits and weather symbols for large display temperatures (e.g. Weather hero 84 px).
const CHARSET_DIGITS: &str = "0123456789°–-.%";

/// `cosmic-text` bins horizontal glyph positions into 4 subpixel quarters (`0.0, 0.25, 0.5, 0.75`);
/// Y positions are truncated to integers (`SubpixelBin::Zero`).
const SUBPIXEL_OFFSETS: [f32; 4] = [0.0, 0.25, 0.5, 0.75];

/// Base logical sizes (before `access.px(...)` scaling) warmed for each Inter weight.
const WARMUP_SPECS: &[(Font, &[f32], &str)] = &[
    (
        theme::FONT_REGULAR,
        &[13.0, 14.0, 16.0, 18.0, 20.0, 22.0],
        CHARSET_TEXT,
    ),
    (
        theme::FONT_SEMIBOLD,
        &[13.0, 14.0, 16.0, 18.0, 20.0, 22.0, 24.0],
        CHARSET_TEXT,
    ),
    (
        theme::FONT_BOLD,
        &[14.0, 16.0, 20.0, 24.0, 28.0, 34.0],
        CHARSET_TEXT,
    ),
    (theme::FONT_LIGHT, &[84.0], CHARSET_DIGITS),
];

/// Returns the deduplicated `(font, pixel_size, text)` runs to warm for `access`.
fn warmup_runs(access: UiAccessSettings) -> Vec<(Font, f32, &'static str)> {
    let mut runs = Vec::new();
    for &(font, base_sizes, chars) in WARMUP_SPECS {
        for &base in base_sizes {
            let px = access.px(base);
            if !runs
                .iter()
                .any(|&(f, s, c): &(Font, f32, &str)| f == font && s == px && c == chars)
            {
                runs.push((font, px, chars));
            }
        }
    }
    runs
}

/// Zero-size overlay widget that warms the glyph atlas once on startup (and when `TextSize`
/// changes), drawing zero visible pixels.
pub fn glyph_warmup<'a, Message: 'a>(access: UiAccessSettings) -> Element<'a, Message> {
    Element::new(GlyphWarmup { access })
}

struct GlyphWarmup {
    access: UiAccessSettings,
}

#[derive(Default)]
struct State {
    warmed: Cell<Option<TextSize>>,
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
        if state.warmed.get() == Some(self.access.text_size) {
            return;
        }
        state.warmed.set(Some(self.access.text_size));

        // Intersects `layer_bounds` so `iced_wgpu::text` hands the runs to `glyphon`, while
        // the `y = -10_000` origin ensures every glyph is clipped out before vertex emission
        // (zero vertices, zero draw calls, zero pixels touched).
        let clip = Rectangle::new(viewport.position(), Size::new(1.0, 1.0));
        let bounds = Size::new(100_000.0, 200.0);

        for (font, px, chars) in warmup_runs(self.access) {
            for offset in SUBPIXEL_OFFSETS {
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
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn warmup_runs_scale_with_text_size_and_avoid_duplicates() {
        let default = warmup_runs(UiAccessSettings::default());
        assert!(!default.is_empty());
        // No duplicate (font, px, chars) entries.
        for (i, a) in default.iter().enumerate() {
            for b in &default[i + 1..] {
                assert_ne!(a, b);
            }
        }

        let large = warmup_runs(UiAccessSettings {
            text_size: TextSize::Large,
            ..UiAccessSettings::default()
        });
        assert!(large.iter().any(|(_, px, _)| *px > 34.0 && *px < 84.0));
    }
}
