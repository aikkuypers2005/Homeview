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

use iced::widget::{button, column, container, mouse_area, row, stack, text, text_input, Space};
use iced::{Alignment, Background, Border, Color, Element, Length, Padding, Theme, Vector};

use crate::app::Message;
use crate::theme::{self, space, type_scale, UiAccessSettings};
use crate::views::keyboard::{KeyboardTarget, KeyboardUi};
use crate::widgets::icon::{icon, IconKind};
use crate::widgets::motion::{pressable, transformed};

/// What a sheet shows instead of its controls when there is nothing to control yet: an icon,
/// a sentence, and one button that leads to where it can be fixed.
pub fn empty_state<'a>(
    glyph: IconKind,
    tint: Color,
    title: &'a str,
    message: &'a str,
    action: Option<(&'a str, Message)>,
    access: UiAccessSettings,
) -> Element<'a, Message> {
    let badge = container(icon(glyph, 40.0, tint))
        .width(Length::Fixed(88.0))
        .height(Length::Fixed(88.0))
        .center_x(Length::Fixed(88.0))
        .center_y(Length::Fixed(88.0))
        .style(move |_theme| container::Style {
            background: Some(Background::Color(Color { a: 0.16, ..tint })),
            border: Border {
                radius: 44.0.into(),
                ..Border::default()
            },
            ..container::Style::default()
        });

    let mut content = column![
        badge,
        text(title)
            .size(access.px(type_scale::TITLE - 4.0))
            .font(theme::FONT_BOLD)
            .color(theme::TEXT_PRIMARY),
        container(
            text(message)
                .size(access.px(type_scale::BODY))
                .color(theme::TEXT_SECONDARY)
                .width(Length::Fill)
                .align_x(Alignment::Center),
        )
        .max_width(520),
    ]
    .spacing(space::L)
    .align_x(Alignment::Center);

    if let Some((label, message)) = action {
        content = content.push(Space::with_height(Length::Fixed(space::S)));
        content = content.push(pressable(
            button(
                text(label)
                    .size(access.px(type_scale::BODY + 1.0))
                    .font(theme::FONT_SEMIBOLD),
            )
            .padding([14.0, 32.0])
            .style(theme::action_button(true, theme::SYSTEM_BLUE))
            .on_press(message),
            !access.reduce_motion,
        ));
    }

    container(content)
        .width(Length::Fill)
        .padding([56.0, space::XL])
        .center_x(Length::Fill)
        .into()
}

/// A banner that drops in from the top edge to say something did not work. progress runs
/// from 0.0 (out of sight) to 1.0 (in place). Tapping it sends it away.
pub fn toast_banner<'a>(
    title: &'a str,
    message: &'a str,
    progress: f32,
    access: UiAccessSettings,
) -> Element<'a, Message> {
    let card = container(
        row![
            container(icon(IconKind::Bell, 20.0, Color::WHITE))
                .width(Length::Fixed(40.0))
                .height(Length::Fixed(40.0))
                .center_x(Length::Fixed(40.0))
                .center_y(Length::Fixed(40.0))
                .style(|_theme| container::Style {
                    background: Some(Background::Color(theme::SYSTEM_ORANGE)),
                    border: Border {
                        radius: 10.0.into(),
                        ..Border::default()
                    },
                    ..container::Style::default()
                }),
            column![
                text(title)
                    .size(access.px(type_scale::BODY))
                    .font(theme::FONT_SEMIBOLD)
                    .color(theme::TEXT_PRIMARY),
                text(message)
                    .size(access.px(type_scale::FOOTNOTE))
                    .color(theme::TEXT_SECONDARY),
            ]
            .spacing(2)
            .width(Length::Fill),
        ]
        .spacing(space::L)
        .align_y(Alignment::Center),
    )
    .width(Length::Fixed(640.0))
    .padding([space::L, 20.0])
    .style(theme::glass_modal_sheet(access.high_contrast));

    let banner = transformed(
        mouse_area(card).on_press(Message::DismissToast),
        Vector::new(0.0, (progress.clamp(0.0, 1.0) - 1.0) * 160.0),
        1.0,
    );

    container(banner)
        .width(Length::Fill)
        .padding(Padding {
            top: space::XL,
            ..Padding::ZERO
        })
        .center_x(Length::Fill)
        .into()
}

/// How far below its resting place a sheet starts when it opens, in logical pixels.
const SHEET_RISE: f32 = 110.0;
/// How large a sheet is drawn at the start of its rise, relative to its resting size.
const SHEET_START_SCALE: f32 = 0.94;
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

    // The card rises into place and grows the last few percent as it arrives.
    let lifted = transformed(
        interactive_card,
        Vector::new(0.0, (1.0 - progress) * SHEET_RISE),
        SHEET_START_SCALE + (1.0 - SHEET_START_SCALE) * progress,
    );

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
