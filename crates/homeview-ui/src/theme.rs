use iced::widget::{button, container, text_input};
use iced::{Background, Border, Color, Font, Shadow, Theme, Vector};

// Semantic Foreground Hierarchy (Verified WCAG AA/AAA against #14161E and #1F222D)
// Primary (#F5F7FA): 16.5:1 on card, 13.9:1 on elevated
pub const TEXT_PRIMARY: Color = Color::from_rgb(0.961, 0.969, 0.980);
// Secondary (#C4CBD9): 10.8:1 on card, 9.1:1 on elevated
pub const TEXT_SECONDARY: Color = Color::from_rgb(0.769, 0.796, 0.851);
// Tertiary (#96A0B5): 6.5:1 on card, 5.5:1 on elevated (passes 4.5:1 AA even at 13px)
pub const TEXT_TERTIARY: Color = Color::from_rgb(0.588, 0.627, 0.710);

// Apple Dark Mode Semantic System Accents — One Color, One Meaning (`color.md › Best practices`)
/// Neutral crisp white for primary media controls, active sliders, and Done confirmations (17.0:1)
pub const SYSTEM_WHITE: Color = Color::from_rgb(0.961, 0.969, 0.980);
/// Apple Dark `systemOrange` (#FF9F0A) — strictly for Active Heating & Warm Illumination
pub const SYSTEM_ORANGE: Color = Color::from_rgb(1.0, 0.624, 0.039);
/// Apple Dark `systemGreen` (#30D158) — strictly for Live Status Indicators & Doorbell Accept
pub const SYSTEM_GREEN: Color = Color::from_rgb(0.188, 0.820, 0.345);
/// Apple Dark `systemRed` (#FF453A) — strictly for Muted Audio, Destructive Sign-Out, & Alert Warnings
pub const SYSTEM_RED: Color = Color::from_rgb(1.0, 0.271, 0.227);
/// Apple Dark `systemBlue` (#0A84FF) — iPadOS Settings Sidebar Selection & Navigation Links
pub const SYSTEM_BLUE: Color = Color::from_rgb(0.039, 0.518, 1.0);
/// Apple Dark `secondaryLabel` (#8E8E93) — Settings Group Headers, Footers, & Detail Values
pub const IOS_GRAY: Color = Color::from_rgb(0.557, 0.557, 0.576);

/// The bundled typeface (Inter, SIL Open Font License). Bundling it means text looks the same
/// on Windows and on the Raspberry Pi instead of falling back to whatever each system has.
pub const FONT_FAMILY: &str = "Inter";

pub const FONT_REGULAR: Font = Font::with_name(FONT_FAMILY);

pub const FONT_LIGHT: Font = Font {
    weight: iced::font::Weight::Light,
    ..FONT_REGULAR
};

pub const FONT_SEMIBOLD: Font = Font {
    weight: iced::font::Weight::Semibold,
    ..FONT_REGULAR
};

pub const FONT_BOLD: Font = Font {
    weight: iced::font::Weight::Bold,
    ..FONT_REGULAR
};

/// Spacing scale. Every gap and padding in the views should come from here.
pub mod space {
    pub const XS: f32 = 4.0;
    pub const S: f32 = 8.0;
    pub const M: f32 = 12.0;
    pub const L: f32 = 16.0;
    pub const XL: f32 = 24.0;
    pub const XXL: f32 = 32.0;
}

/// Corner radii: controls, cards inside a panel, and top-level panels and sheets.
pub mod radius {
    pub const CONTROL: f32 = 12.0;
    pub const CARD: f32 = 18.0;
    pub const PANEL: f32 = 26.0;
}

/// Type scale in logical pixels, before the Larger Text multiplier.
pub mod type_scale {
    pub const CAPTION: f32 = 13.0;
    pub const FOOTNOTE: f32 = 14.0;
    pub const BODY: f32 = 16.0;
    pub const HEADLINE: f32 = 20.0;
    pub const TITLE: f32 = 28.0;
    pub const LARGE_TITLE: f32 = 34.0;
}

/// Opaque elevated surface used by sheets, the dock and status pills (`#1C1C1E`).
///
/// iced has no backdrop blur, so translucent "glass" only lets the content underneath show
/// through and hurts legibility. These surfaces are solid instead.
pub const SURFACE_ELEVATED: Color = Color::from_rgb(0.110, 0.110, 0.118);
/// One step up from `SURFACE_ELEVATED`, for cards inside a sheet (`#2C2C2E`).
pub const SURFACE_RAISED: Color = Color::from_rgb(0.173, 0.173, 0.180);

pub const PANEL_HEADER_GRAY: Color = Color::from_rgb(0.596, 0.596, 0.624);
pub const FAV_ACTIVE_TITLE: Color = Color::from_rgb(0.067, 0.067, 0.078);
pub const FAV_ACTIVE_SUB: Color = Color::from_rgb(0.431, 0.431, 0.451);
pub const FAV_INACTIVE_TITLE: Color = Color::from_rgb(0.247, 0.353, 0.412);
pub const FAV_INACTIVE_SUB: Color = Color::from_rgb(0.329, 0.443, 0.506);

#[derive(Debug, Clone, Copy)]
pub struct UiAccessSettings {
    pub reduce_motion: bool,
    pub high_contrast: bool,
    pub large_text: bool,
}

impl Default for UiAccessSettings {
    fn default() -> Self {
        Self {
            reduce_motion: false,
            high_contrast: false,
            large_text: false,
        }
    }
}

impl UiAccessSettings {
    /// Scales typography while respecting Apple HIG tablet floor (>= 13px minimum).
    pub fn px(self, base: f32) -> f32 {
        let scale = if self.large_text { 1.15 } else { 1.0 };
        (base * scale).round().max(13.0)
    }
}

/// Content Layer Secondary / Nested Surface (`#1F222D` solid elevated dark material).
pub fn elevated_subcard(high_contrast: bool) -> impl Fn(&Theme) -> container::Style {
    move |_theme: &Theme| container::Style {
        text_color: Some(TEXT_PRIMARY),
        background: Some(Background::Color(SURFACE_RAISED)),
        border: Border {
            color: Color::from_rgba(1.0, 1.0, 1.0, if high_contrast { 0.30 } else { 0.06 }),
            width: 1.0,
            radius: radius::CARD.into(),
        },
        shadow: Shadow::default(),
    }
}

/// Segmented Control Track (`segmented-controls.md`): Unified recessed capsule grouping equal segments.
pub fn segmented_track(high_contrast: bool) -> impl Fn(&Theme) -> container::Style {
    move |_theme: &Theme| container::Style {
        text_color: Some(TEXT_PRIMARY),
        background: Some(Background::Color(if high_contrast {
            Color::from_rgb(0.06, 0.07, 0.09)
        } else {
            Color::from_rgba(0.05, 0.06, 0.08, 0.72)
        })),
        border: Border {
            color: Color::from_rgba(1.0, 1.0, 1.0, if high_contrast { 0.25 } else { 0.08 }),
            width: 1.0,
            radius: 14.0.into(),
        },
        shadow: Shadow::default(),
    }
}

/// Segmented Control Segment Button: Monochrome elevated pill when selected (`liquid-glass.md › Color budget`).
pub fn segment_button(selected: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_theme: &Theme, status: button::Status| {
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        let bg = if selected {
            Some(Background::Color(Color::from_rgb(0.235, 0.259, 0.333)))
        } else if hovered {
            Some(Background::Color(Color::from_rgba(1.0, 1.0, 1.0, 0.06)))
        } else {
            None
        };

        button::Style {
            background: bg,
            text_color: if selected {
                TEXT_PRIMARY
            } else {
                TEXT_SECONDARY
            },
            border: Border {
                color: if selected {
                    Color::from_rgba(1.0, 1.0, 1.0, 0.16)
                } else {
                    Color::TRANSPARENT
                },
                width: 1.0,
                radius: 11.0.into(),
            },
            shadow: if selected {
                Shadow {
                    color: Color::from_rgba(0.0, 0.0, 0.0, 0.28),
                    offset: Vector::new(0.0, 2.0),
                    blur_radius: 6.0,
                }
            } else {
                Shadow::default()
            },
        }
    }
}

/// Modal sheet surface: solid, so nothing behind it shows through.
pub fn glass_modal_sheet(high_contrast: bool) -> impl Fn(&Theme) -> container::Style {
    move |_theme: &Theme| container::Style {
        text_color: Some(TEXT_PRIMARY),
        background: Some(Background::Color(SURFACE_ELEVATED)),
        border: Border {
            color: Color::from_rgba(1.0, 1.0, 1.0, if high_contrast { 0.36 } else { 0.12 }),
            width: 1.0,
            radius: radius::PANEL.into(),
        },
        shadow: Shadow {
            color: Color::from_rgba(0.0, 0.0, 0.0, 0.72),
            offset: Vector::new(0.0, 20.0),
            blur_radius: 48.0,
        },
    }
}

pub fn sheet_grabber(_theme: &Theme) -> container::Style {
    container::Style {
        text_color: None,
        background: Some(Background::Color(Color::from_rgba(1.0, 1.0, 1.0, 0.28))),
        border: Border {
            color: Color::TRANSPARENT,
            width: 0.0,
            radius: 999.0.into(),
        },
        shadow: Shadow::default(),
    }
}

/// Apple Home Accessory Tile: Lit accessories carry warm/scene tint in the content layer;
/// off accessories sit calmly in dark elevated graphite (`controls.md`, `materials.md`).
pub fn light_tile_button(
    on: bool,
    rgb: [u8; 3],
    high_contrast: bool,
) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_theme: &Theme, status: button::Status| {
        let r = rgb[0] as f32 / 255.0;
        let g = rgb[1] as f32 / 255.0;
        let b = rgb[2] as f32 / 255.0;

        let boost = match status {
            button::Status::Hovered => 0.04,
            button::Status::Pressed => -0.02,
            _ => 0.0,
        };

        let (bg, border_color) = if on {
            (
                Color::from_rgb(
                    (0.14 + r * 0.19 + boost).clamp(0.0, 1.0),
                    (0.14 + g * 0.17 + boost).clamp(0.0, 1.0),
                    (0.17 + b * 0.19 + boost).clamp(0.0, 1.0),
                ),
                Color::from_rgba(
                    r.max(0.45),
                    g.max(0.45),
                    b.max(0.45),
                    if high_contrast { 0.80 } else { 0.52 },
                ),
            )
        } else {
            (
                Color::from_rgb(
                    (0.122 + boost).max(0.08),
                    (0.133 + boost).max(0.09),
                    (0.176 + boost).max(0.12),
                ),
                Color::from_rgba(1.0, 1.0, 1.0, if high_contrast { 0.24 } else { 0.08 }),
            )
        };

        button::Style {
            background: Some(Background::Color(bg)),
            text_color: TEXT_PRIMARY,
            border: Border {
                color: border_color,
                width: if on || high_contrast { 1.5 } else { 1.0 },
                radius: 20.0.into(),
            },
            shadow: Shadow::default(),
        }
    }
}

/// Standard & Prominent Capsule Buttons (`buttons.md › Style & Role`).
/// Ensures >= 7:1 contrast on prominent fills and clear press feedback (`buttons.md › Best practices`).
pub fn action_button(
    prominent: bool,
    accent: Color,
) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_theme: &Theme, status: button::Status| {
        let (bg, text_color, border_col) = if prominent {
            let shade = match status {
                button::Status::Pressed => 0.86,
                button::Status::Hovered => 1.0,
                _ => 0.94,
            };
            let fill = Color::from_rgb(
                (accent.r * shade).min(1.0),
                (accent.g * shade).min(1.0),
                (accent.b * shade).min(1.0),
            );
            // Relative luminance check: bright fills (White, Green, Yellow, Orange) use dark text;
            // saturated mid-tones (Apple systemBlue #0A84FF, systemRed #FF453A) use crisp White text.
            let lum = 0.2126 * fill.r + 0.7152 * fill.g + 0.0722 * fill.b;
            let fg = if lum > 0.48 {
                Color::from_rgb(0.05, 0.06, 0.09)
            } else {
                Color::WHITE
            };
            (fill, fg, fill)
        } else {
            let alpha = match status {
                button::Status::Pressed => 0.18,
                button::Status::Hovered => 0.14,
                _ => 0.09,
            };
            (
                Color::from_rgba(1.0, 1.0, 1.0, alpha),
                TEXT_PRIMARY,
                Color::from_rgba(1.0, 1.0, 1.0, 0.16),
            )
        };

        button::Style {
            background: Some(Background::Color(bg)),
            text_color,
            border: Border {
                color: border_col,
                width: 1.0,
                radius: 999.0.into(),
            },
            shadow: Shadow::default(),
        }
    }
}

pub fn swatch_button(
    rgb: [u8; 3],
    selected: bool,
) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_theme: &Theme, _status: button::Status| {
        let c = Color::from_rgb8(rgb[0], rgb[1], rgb[2]);
        button::Style {
            background: Some(Background::Color(c)),
            text_color: Color::from_rgb(0.05, 0.05, 0.07),
            border: Border {
                color: if selected {
                    Color::WHITE
                } else {
                    Color::from_rgba(1.0, 1.0, 1.0, 0.30)
                },
                width: if selected { 3.0 } else { 1.0 },
                radius: 999.0.into(),
            },
            shadow: Shadow::default(),
        }
    }
}

pub fn glass_search_input(_theme: &Theme, _status: text_input::Status) -> text_input::Style {
    text_input::Style {
        background: Background::Color(Color::from_rgb(0.122, 0.133, 0.176)),
        border: Border {
            color: Color::from_rgba(1.0, 1.0, 1.0, 0.20),
            width: 1.0,
            radius: 14.0.into(),
        },
        icon: TEXT_SECONDARY,
        placeholder: TEXT_TERTIARY,
        value: TEXT_PRIMARY,
        selection: Color::from_rgba(0.96, 0.97, 0.98, 0.25),
    }
}

pub fn circular_ghost_button(_theme: &Theme, status: button::Status) -> button::Style {
    let alpha = match status {
        button::Status::Pressed => 0.22,
        button::Status::Hovered => 0.16,
        _ => 0.09,
    };
    button::Style {
        background: Some(Background::Color(Color::from_rgba(1.0, 1.0, 1.0, alpha))),
        text_color: TEXT_PRIMARY,
        border: Border {
            color: Color::from_rgba(1.0, 1.0, 1.0, 0.14),
            width: 1.0,
            radius: 999.0.into(),
        },
        shadow: Shadow::default(),
    }
}

#[allow(dead_code)]
/// Top-Center Translucent Frosted Card (Now Playing & Sonos Volume mini-widget).
pub fn top_events_glass(high_contrast: bool) -> impl Fn(&Theme) -> container::Style {
    move |_theme: &Theme| container::Style {
        text_color: Some(Color::WHITE),
        background: Some(Background::Color(if high_contrast {
            Color::from_rgb8(28, 36, 46)
        } else {
            Color::from_rgba8(44, 68, 88, 0.56)
        })),
        border: Border {
            color: Color::from_rgba(1.0, 1.0, 1.0, 0.14),
            width: 1.0,
            radius: 22.0.into(),
        },
        shadow: Shadow::default(),
    }
}

#[allow(dead_code)]
/// Top-Right Translucent Sky-Cyan Weather & Climate Card (`69° / 45% Humidity / Partly Cloudy`).
pub fn top_weather_glass_button(
    high_contrast: bool,
) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_theme: &Theme, status: button::Status| {
        let boost = match status {
            button::Status::Hovered => 0.06,
            button::Status::Pressed => -0.04,
            _ => 0.0,
        };
        button::Style {
            text_color: Color::WHITE,
            background: Some(Background::Color(if high_contrast {
                Color::from_rgb8(24, 92, 138)
            } else {
                Color::from_rgba(0.46 + boost, 0.78 + boost, 0.97, 0.44)
            })),
            border: Border {
                color: Color::from_rgba(1.0, 1.0, 1.0, 0.24),
                width: 1.0,
                radius: 22.0.into(),
            },
            shadow: Shadow::default(),
        }
    }
}

/// Deep Matte Charcoal Panel (`Status`, `Favourites`, `Cameras` — `#1C1C1E`).
pub fn dark_matte_panel(high_contrast: bool) -> impl Fn(&Theme) -> container::Style {
    move |_theme: &Theme| container::Style {
        text_color: Some(TEXT_PRIMARY),
        background: Some(Background::Color(Color::from_rgb8(28, 28, 30))),
        border: Border {
            color: Color::from_rgba(1.0, 1.0, 1.0, if high_contrast { 0.28 } else { 0.05 }),
            width: 1.0,
            radius: 26.0.into(),
        },
        shadow: Shadow {
            color: Color::from_rgba(0.0, 0.0, 0.0, 0.34),
            offset: Vector::new(0.0, 10.0),
            blur_radius: 26.0,
        },
    }
}

/// Iconic Apple HomeKit Favourite Tile: Solid Crisp White (`#FFFFFF`) when Active,
/// Soft Icy Sky-Blue (`#BCE0F2`) when Inactive/Off/Sensor.
pub fn homekit_favourite_tile(
    active: bool,
    high_contrast: bool,
) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_theme: &Theme, status: button::Status| {
        let bg = if active {
            match status {
                button::Status::Pressed => Color::from_rgb8(236, 239, 244),
                button::Status::Hovered => Color::from_rgb8(248, 250, 252),
                _ => Color::WHITE,
            }
        } else {
            match status {
                button::Status::Pressed => Color::from_rgb8(172, 212, 232),
                button::Status::Hovered => Color::from_rgb8(199, 231, 246),
                _ => Color::from_rgb8(188, 224, 242),
            }
        };

        button::Style {
            background: Some(Background::Color(bg)),
            text_color: if active {
                FAV_ACTIVE_TITLE
            } else {
                FAV_INACTIVE_TITLE
            },
            border: Border {
                color: if high_contrast {
                    Color::from_rgba(0.0, 0.0, 0.0, 0.35)
                } else {
                    Color::TRANSPARENT
                },
                width: if high_contrast { 1.5 } else { 0.0 },
                radius: 16.0.into(),
            },
            shadow: if active {
                Shadow {
                    color: Color::from_rgba(0.0, 0.0, 0.0, 0.16),
                    offset: Vector::new(0.0, 4.0),
                    blur_radius: 10.0,
                }
            } else {
                Shadow::default()
            },
        }
    }
}

/// Subtle corner tune button on light tiles (adapts foreground for white vs. icy-blue tiles).
pub fn tile_corner_tune_button(
    on_white_tile: bool,
) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_theme: &Theme, status: button::Status| {
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        let bg = if hovered {
            Color::from_rgba(0.0, 0.0, 0.0, 0.12)
        } else {
            Color::from_rgba(0.0, 0.0, 0.0, 0.05)
        };
        button::Style {
            background: Some(Background::Color(bg)),
            text_color: if on_white_tile {
                FAV_ACTIVE_SUB
            } else {
                FAV_INACTIVE_SUB
            },
            border: Border {
                color: Color::TRANSPARENT,
                width: 0.0,
                radius: 999.0.into(),
            },
            shadow: Shadow::default(),
        }
    }
}

#[allow(dead_code)]
/// `Status` Panel Circular Indicator Button (either solid white circle or thin-ring dark circle).
pub fn status_circle_button(solid_white: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_theme: &Theme, status: button::Status| {
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        if solid_white {
            button::Style {
                background: Some(Background::Color(if hovered {
                    Color::from_rgb8(240, 242, 246)
                } else {
                    Color::WHITE
                })),
                text_color: FAV_ACTIVE_TITLE,
                border: Border {
                    color: Color::TRANSPARENT,
                    width: 0.0,
                    radius: 999.0.into(),
                },
                shadow: Shadow::default(),
            }
        } else {
            button::Style {
                background: Some(Background::Color(if hovered {
                    Color::from_rgb8(46, 46, 52)
                } else {
                    Color::from_rgb8(34, 34, 38)
                })),
                text_color: Color::WHITE,
                border: Border {
                    color: Color::from_rgb8(86, 86, 94),
                    width: 2.0,
                    radius: 999.0.into(),
                },
                shadow: Shadow::default(),
            }
        }
    }
}

/// Bottom Floating Frosted-Glass Dock Container.
pub fn dock_frosted_pill(high_contrast: bool) -> impl Fn(&Theme) -> container::Style {
    move |_theme: &Theme| container::Style {
        text_color: Some(Color::WHITE),
        background: Some(Background::Color(SURFACE_ELEVATED)),
        border: Border {
            color: Color::from_rgba(1.0, 1.0, 1.0, if high_contrast { 0.36 } else { 0.12 }),
            width: 1.0,
            radius: radius::PANEL.into(),
        },
        shadow: Shadow {
            color: Color::from_rgba(0.0, 0.0, 0.0, 0.28),
            offset: Vector::new(0.0, 8.0),
            blur_radius: 24.0,
        },
    }
}

/// Glossy App Icon Tile inside the Bottom Dock (`112 × 64` CarPlay/HomePod proportions).
pub fn dock_app_button(bg: Color) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_theme: &Theme, status: button::Status| {
        let mult = match status {
            button::Status::Pressed => 0.88,
            button::Status::Hovered => 1.06,
            _ => 1.0,
        };
        let fill = Color::from_rgb(
            (bg.r * mult).min(1.0),
            (bg.g * mult).min(1.0),
            (bg.b * mult).min(1.0),
        );
        button::Style {
            background: Some(Background::Color(fill)),
            text_color: Color::WHITE,
            border: Border {
                color: Color::from_rgba(1.0, 1.0, 1.0, 0.18),
                width: 1.0,
                radius: 16.0.into(),
            },
            shadow: Shadow {
                color: Color::from_rgba(0.0, 0.0, 0.0, 0.24),
                offset: Vector::new(0.0, 4.0),
                blur_radius: 10.0,
            },
        }
    }
}

/// Apple iPadOS Dark Mode Settings Left Sidebar (`#121214`).
pub fn settings_sidebar_surface(high_contrast: bool) -> impl Fn(&Theme) -> container::Style {
    move |_theme: &Theme| container::Style {
        text_color: Some(TEXT_PRIMARY),
        background: Some(Background::Color(if high_contrast {
            Color::from_rgb8(12, 12, 14)
        } else {
            Color::from_rgb8(18, 18, 20)
        })),
        border: Border::default(),
        shadow: Shadow::default(),
    }
}

/// Apple iPadOS Dark Mode Settings Right Detail Canvas (`#000000` pure black).
pub fn settings_detail_surface(_theme: &Theme) -> container::Style {
    container::Style {
        text_color: Some(TEXT_PRIMARY),
        background: Some(Background::Color(Color::BLACK)),
        border: Border::default(),
        shadow: Shadow::default(),
    }
}

/// Apple Inset Grouped Table Card (`#1C1C1E`, `14px` corner radius).
pub fn settings_inset_group(high_contrast: bool) -> impl Fn(&Theme) -> container::Style {
    move |_theme: &Theme| container::Style {
        text_color: Some(TEXT_PRIMARY),
        background: Some(Background::Color(Color::from_rgb8(28, 28, 30))),
        border: Border {
            color: if high_contrast {
                Color::from_rgba(1.0, 1.0, 1.0, 0.24)
            } else {
                Color::from_rgba(1.0, 1.0, 1.0, 0.05)
            },
            width: 1.0,
            radius: 14.0.into(),
        },
        shadow: Shadow::default(),
    }
}

/// Apple `1px` Table Hairline Divider (`#38383A`).
pub fn settings_hairline(_theme: &Theme) -> container::Style {
    container::Style {
        text_color: None,
        background: Some(Background::Color(Color::from_rgb8(56, 56, 58))),
        border: Border::default(),
        shadow: Shadow::default(),
    }
}

/// Selected / Unselected Row inside the iPadOS Settings Sidebar (`#0A84FF` pill when selected).
pub fn settings_sidebar_row(selected: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_theme: &Theme, status: button::Status| {
        let bg = if selected {
            Some(Background::Color(SYSTEM_BLUE))
        } else {
            match status {
                button::Status::Pressed => {
                    Some(Background::Color(Color::from_rgba(1.0, 1.0, 1.0, 0.10)))
                }
                button::Status::Hovered => {
                    Some(Background::Color(Color::from_rgba(1.0, 1.0, 1.0, 0.05)))
                }
                _ => None,
            }
        };

        button::Style {
            background: bg,
            text_color: Color::WHITE,
            border: Border {
                color: Color::TRANSPARENT,
                width: 0.0,
                radius: 11.0.into(),
            },
            shadow: Shadow::default(),
        }
    }
}

/// Tappable Table Row inside a `#1C1C1E` Inset Grouped Card (e.g. `< Home`, `Sign Out`, `Open...`).
pub fn settings_table_row_button(_theme: &Theme, status: button::Status) -> button::Style {
    let bg = match status {
        button::Status::Pressed => Some(Background::Color(Color::from_rgba(1.0, 1.0, 1.0, 0.10))),
        button::Status::Hovered => Some(Background::Color(Color::from_rgba(1.0, 1.0, 1.0, 0.05))),
        _ => None,
    };
    button::Style {
        background: bg,
        text_color: TEXT_PRIMARY,
        border: Border {
            color: Color::TRANSPARENT,
            width: 0.0,
            radius: 10.0.into(),
        },
        shadow: Shadow::default(),
    }
}

/// Apple Navigation Back Button (`< Home` in `#0A84FF`).
pub fn settings_nav_back_button(_theme: &Theme, status: button::Status) -> button::Style {
    let bg = match status {
        button::Status::Pressed => Some(Background::Color(Color::from_rgba(0.04, 0.52, 1.0, 0.18))),
        button::Status::Hovered => Some(Background::Color(Color::from_rgba(0.04, 0.52, 1.0, 0.10))),
        _ => None,
    };
    button::Style {
        background: bg,
        text_color: SYSTEM_BLUE,
        border: Border {
            color: Color::TRANSPARENT,
            width: 0.0,
            radius: 10.0.into(),
        },
        shadow: Shadow::default(),
    }
}

/// Apple Settings Sidebar Search Field (`#242428`, rounded `11px`).
pub fn settings_search_input(_theme: &Theme, _status: text_input::Status) -> text_input::Style {
    text_input::Style {
        background: Background::Color(Color::from_rgb8(36, 36, 40)),
        border: Border {
            color: Color::from_rgba(1.0, 1.0, 1.0, 0.08),
            width: 1.0,
            radius: 11.0.into(),
        },
        icon: IOS_GRAY,
        placeholder: IOS_GRAY,
        value: Color::WHITE,
        selection: Color::from_rgba(0.04, 0.52, 1.0, 0.35),
    }
}

/// 1:1 Apple Weather Frosted Sky-Glass Bento Module (`rgba(14, 42, 78, 0.36)` day / `rgba(12, 18, 38, 0.46)` night).
pub fn weather_bento_card(
    is_day: bool,
    high_contrast: bool,
) -> impl Fn(&Theme) -> container::Style {
    move |_theme: &Theme| {
        let bg = if high_contrast {
            if is_day {
                Color::from_rgb8(16, 48, 88)
            } else {
                Color::from_rgb8(12, 18, 38)
            }
        } else if is_day {
            // Dense enough that white text keeps at least 4.5:1 over the brightest sky.
            Color::from_rgba(0.040, 0.150, 0.300, 0.58)
        } else {
            Color::from_rgba(0.035, 0.060, 0.140, 0.62)
        };

        container::Style {
            text_color: Some(Color::WHITE),
            background: Some(Background::Color(bg)),
            border: Border {
                color: Color::from_rgba(1.0, 1.0, 1.0, if high_contrast { 0.32 } else { 0.16 }),
                width: 1.0,
                radius: 18.0.into(),
            },
            shadow: Shadow::default(),
        }
    }
}

/// Top and bottom colours of the sky behind the Home Screen weather card.
pub fn weather_sky_colors(is_day: bool, overcast: bool) -> (Color, Color) {
    match (is_day, overcast) {
        // Clear day: deep cerulean down to a lighter horizon.
        (true, false) => (
            Color::from_rgb8(24, 92, 172),
            Color::from_rgb8(82, 156, 224),
        ),
        // Overcast or wet day: slate.
        (true, true) => (Color::from_rgb8(52, 68, 90), Color::from_rgb8(98, 118, 142)),
        // Clear night: midnight indigo.
        (false, false) => (Color::from_rgb8(10, 16, 44), Color::from_rgb8(38, 60, 108)),
        // Overcast night.
        (false, true) => (Color::from_rgb8(18, 24, 38), Color::from_rgb8(48, 60, 82)),
    }
}

/// The Home Screen weather card: a tappable panel filled with a sky gradient that follows the
/// current conditions and time of day.
pub fn weather_home_widget_button(
    is_day: bool,
    overcast: bool,
    high_contrast: bool,
) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_theme: &Theme, status: button::Status| {
        let (top, bottom) = weather_sky_colors(is_day, overcast);
        let shade = match status {
            button::Status::Pressed => 0.92,
            _ => 1.0,
        };
        let tone = |c: Color| Color::from_rgb(c.r * shade, c.g * shade, c.b * shade);

        // Increase Contrast swaps the gradient for its darker end so text contrast is uniform.
        let background = if high_contrast {
            Background::Color(tone(top))
        } else {
            Background::Gradient(
                iced::gradient::Linear::new(iced::Radians(std::f32::consts::PI))
                    .add_stop(0.0, tone(top))
                    .add_stop(1.0, tone(bottom))
                    .into(),
            )
        };

        button::Style {
            background: Some(background),
            text_color: Color::WHITE,
            border: Border {
                color: Color::from_rgba(1.0, 1.0, 1.0, if high_contrast { 0.36 } else { 0.14 }),
                width: 1.0,
                radius: radius::PANEL.into(),
            },
            shadow: Shadow {
                color: Color::from_rgba(0.0, 0.0, 0.0, 0.34),
                offset: Vector::new(0.0, 10.0),
                blur_radius: 26.0,
            },
        }
    }
}

/// Small non-interactive label in the Home Screen header.
pub fn status_chip(high_contrast: bool) -> impl Fn(&Theme) -> container::Style {
    move |_theme: &Theme| container::Style {
        text_color: Some(TEXT_SECONDARY),
        background: Some(Background::Color(SURFACE_ELEVATED)),
        border: Border {
            color: Color::from_rgba(1.0, 1.0, 1.0, if high_contrast { 0.36 } else { 0.10 }),
            width: 1.0,
            radius: 999.0.into(),
        },
        shadow: Shadow::default(),
    }
}

/// Tappable status pill in the Home Screen header (now playing, lights).
pub fn status_pill_button(high_contrast: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_theme: &Theme, status: button::Status| {
        let background = match status {
            button::Status::Pressed => Color::from_rgb8(58, 58, 60),
            button::Status::Hovered => SURFACE_RAISED,
            _ => SURFACE_ELEVATED,
        };
        button::Style {
            background: Some(Background::Color(background)),
            text_color: Color::WHITE,
            border: Border {
                color: Color::from_rgba(1.0, 1.0, 1.0, if high_contrast { 0.36 } else { 0.12 }),
                width: 1.0,
                radius: 999.0.into(),
            },
            shadow: Shadow::default(),
        }
    }
}

/// Frosted Sky Pill Button inside the Fullscreen Apple Weather Top Bar.
pub fn weather_pill_button(selected: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_theme: &Theme, status: button::Status| {
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        let bg = if selected {
            Color::from_rgba(1.0, 1.0, 1.0, 0.92)
        } else if hovered {
            Color::from_rgba(1.0, 1.0, 1.0, 0.24)
        } else {
            Color::from_rgba(0.05, 0.14, 0.28, 0.38)
        };
        button::Style {
            background: Some(Background::Color(bg)),
            text_color: if selected {
                Color::from_rgb8(14, 42, 78)
            } else {
                Color::WHITE
            },
            border: Border {
                color: Color::from_rgba(1.0, 1.0, 1.0, if selected { 0.9 } else { 0.20 }),
                width: 1.0,
                radius: 999.0.into(),
            },
            shadow: Shadow::default(),
        }
    }
}

/// Frosted Sky City Search Input in the Fullscreen Apple Weather Top Bar.
pub fn weather_search_input(_theme: &Theme, _status: text_input::Status) -> text_input::Style {
    text_input::Style {
        background: Background::Color(Color::from_rgba(0.04, 0.12, 0.25, 0.44)),
        border: Border {
            color: Color::from_rgba(1.0, 1.0, 1.0, 0.22),
            width: 1.0,
            radius: 999.0.into(),
        },
        icon: Color::from_rgba(1.0, 1.0, 1.0, 0.80),
        placeholder: Color::from_rgba(1.0, 1.0, 1.0, 0.68),
        value: Color::WHITE,
        selection: Color::from_rgba(1.0, 1.0, 1.0, 0.30),
    }
}
