pub mod camera_fullscreen;
pub mod dashboard;
pub mod doorbell_takeover;
pub mod keyboard;
pub mod light_modal;
pub mod lights_overview_modal;
pub mod settings_screen;
pub mod sonos_modal;
pub mod spotify_sheet;
pub mod weather_screen;

use iced::widget::{column, container, mouse_area, stack, text_input, Space};
use iced::{Alignment, Color, Element, Length, Padding, Theme};

use crate::app::Message;
use crate::theme::{self, UiAccessSettings};
use crate::views::keyboard::{KeyboardTarget, KeyboardUi};

/// How far below its resting place a sheet starts when it opens, in logical pixels.
const SHEET_RISE: f32 = 56.0;
/// Opacity of the dimming layer behind a fully open sheet.
const BACKDROP_DIM: f32 = 0.55;

/// Wraps sheet content in a card with a grabber, centred over a dimmed backdrop that dismisses
/// the sheet when tapped. `access.sheet_progress` drives the open and close motion.
pub fn modal_sheet_frame<'a>(
    sheet_body: Element<'a, Message>,
    width: f32,
    access: UiAccessSettings,
    dismiss_msg: Message,
) -> Element<'a, Message> {
    let progress = access.sheet_progress.clamp(0.0, 1.0);

    let grabber =
        container(Space::new(Length::Fixed(42.0), Length::Fixed(5.0))).style(theme::sheet_grabber);

    let card = container(
        column![grabber, sheet_body]
            .spacing(20)
            .align_x(Alignment::Center),
    )
    .width(Length::Fixed(width))
    .padding(Padding {
        top: 16.0,
        right: 32.0,
        bottom: 30.0,
        left: 32.0,
    })
    .style(theme::glass_modal_sheet(access.high_contrast));

    // Taps on the card itself must not fall through to the backdrop.
    let interactive_card = mouse_area(card).on_press(Message::NoOp);

    let backdrop = mouse_area(
        container(Space::new(Length::Fill, Length::Fill))
            .width(Length::Fill)
            .height(Length::Fill)
            .style(move |_theme| container::Style {
                background: Some(iced::Background::Color(Color::from_rgba(
                    0.0,
                    0.0,
                    0.0,
                    BACKDROP_DIM * progress,
                ))),
                ..container::Style::default()
            }),
    )
    .on_press(dismiss_msg);

    // A spacer above the centred card pushes it down by half the spacer's height, so the card
    // rises into place as the spacer shrinks.
    let rise = (1.0 - progress) * SHEET_RISE * 2.0;
    let lifted = column![Space::with_height(Length::Fixed(rise)), interactive_card]
        .align_x(Alignment::Center);

    stack![
        backdrop,
        container(lifted)
            .width(Length::Fill)
            .height(Length::Fill)
            .center_x(Length::Fill)
            .center_y(Length::Fill)
    ]
    .width(Length::Fill)
    .height(Length::Fill)
    .into()
}

/// A search field that works with either a hardware keyboard or the on-screen one.
///
/// With the on-screen keyboard enabled the field is a tap target that raises it; otherwise it
/// is an ordinary focusable text input.
#[allow(clippy::too_many_arguments)]
pub fn search_field<'a>(
    placeholder: &str,
    value: &str,
    target: KeyboardTarget,
    keyboard: KeyboardUi,
    on_input: fn(String) -> Message,
    size: f32,
    padding: impl Into<Padding>,
    width: Length,
    style: fn(&Theme, text_input::Status) -> text_input::Style,
) -> Element<'a, Message> {
    if keyboard.enabled {
        // A text input with no `on_input` only displays; the tap is handled around it. The bar
        // after the text stands in for the caret while this field is being typed into.
        let shown = if keyboard.is_typing_into(target) {
            format!("{value}|")
        } else {
            value.to_string()
        };
        mouse_area(
            text_input(placeholder, &shown)
                .padding(padding)
                .size(size)
                .width(width)
                .style(style),
        )
        .on_press(Message::OpenKeyboard(target))
        .into()
    } else {
        text_input(placeholder, value)
            .on_input(on_input)
            .padding(padding)
            .size(size)
            .width(width)
            .style(style)
            .into()
    }
}
