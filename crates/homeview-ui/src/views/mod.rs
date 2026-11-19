pub mod camera_fullscreen;
pub mod dashboard;
pub mod doorbell_takeover;
pub mod light_modal;
pub mod lights_overview_modal;
pub mod settings_screen;
pub mod sonos_modal;
pub mod spotify_sheet;
pub mod weather_screen;

use iced::widget::{column, container, mouse_area, stack, Space};
use iced::{Alignment, Color, Element, Length, Padding};

use crate::app::Message;
use crate::theme::{self, UiAccessSettings};

/// Wraps a modal sheet over a tap-to-dismiss dimmed backdrop with an Apple HIG top grabber pill
/// and generous balanced outer padding (`sheets.md › Best practices` & `Mobile`).
pub fn modal_sheet_frame<'a>(
    sheet_body: Element<'a, Message>,
    width: f32,
    access: UiAccessSettings,
    dismiss_msg: Message,
) -> Element<'a, Message> {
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

    let interactive_card = mouse_area(card).on_press(Message::NoOp);

    let backdrop = mouse_area(
        container(Space::new(Length::Fill, Length::Fill))
            .width(Length::Fill)
            .height(Length::Fill)
            .style(|_theme| container::Style {
                background: Some(iced::Background::Color(Color::from_rgba(
                    0.01, 0.02, 0.04, 0.74,
                ))),
                ..container::Style::default()
            }),
    )
    .on_press(dismiss_msg);

    stack![
        backdrop,
        container(interactive_card)
            .width(Length::Fill)
            .height(Length::Fill)
            .center_x(Length::Fill)
            .center_y(Length::Fill)
    ]
    .width(Length::Fill)
    .height(Length::Fill)
    .into()
}
