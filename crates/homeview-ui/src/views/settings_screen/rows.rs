//! Building blocks shared by every settings pane: grouped cards, rows, switches and dividers.

use iced::widget::{button, column, container, row, text, Space};
use iced::{Alignment, Background, Border, Color, Element, Length, Padding};

use crate::app::Message;
use crate::theme::{self, UiAccessSettings};
use crate::widgets::icon::{icon, IconKind};
pub(super) fn labeled_section<'a>(
    header: &'static str,
    card: Element<'a, Message>,
    footer: Option<&'static str>,
    access: UiAccessSettings,
) -> Element<'a, Message> {
    let mut col = column![
        container(
            text(header)
                .size(access.px(13.0))
                .font(theme::FONT_SEMIBOLD)
                .color(theme::IOS_GRAY),
        )
        .padding(Padding {
            top: 0.0,
            right: 0.0,
            bottom: 0.0,
            left: 16.0,
        }),
        card,
    ]
    .spacing(8)
    .width(Length::Fill);

    if let Some(foot) = footer {
        col = col.push(
            container(text(foot).size(access.px(13.0)).color(theme::IOS_GRAY)).padding(Padding {
                top: 2.0,
                right: 16.0,
                bottom: 0.0,
                left: 16.0,
            }),
        );
    }

    col.into()
}

pub(super) fn inset_group_card<'a>(
    rows: Vec<Element<'a, Message>>,
    access: UiAccessSettings,
) -> Element<'a, Message> {
    let mut seq: Vec<Element<'a, Message>> = Vec::with_capacity(rows.len() * 2);
    for (idx, r) in rows.into_iter().enumerate() {
        if idx > 0 {
            seq.push(indented_hairline(18.0));
        }
        seq.push(r);
    }

    container(column(seq).width(Length::Fill))
        .width(Length::Fill)
        .style(theme::settings_inset_group(access.high_contrast))
        .into()
}

pub(super) fn indented_hairline<'a>(left_px: f32) -> Element<'a, Message> {
    row![
        Space::with_width(Length::Fixed(left_px)),
        container(Space::new(Length::Fill, Length::Fixed(1.0))).style(theme::settings_hairline),
    ]
    .width(Length::Fill)
    .into()
}

pub(super) fn kv_row<'a>(
    label: &'static str,
    value: String,
    access: UiAccessSettings,
) -> Element<'a, Message> {
    kv_row_colored(label, value, theme::IOS_GRAY, access)
}

pub(super) fn kv_row_colored<'a>(
    label: &'static str,
    value: String,
    value_color: Color,
    access: UiAccessSettings,
) -> Element<'a, Message> {
    container(
        row![
            text(label).size(access.px(16.0)).color(Color::WHITE),
            Space::with_width(Length::Fill),
            text(value).size(access.px(16.0)).color(value_color),
        ]
        .spacing(16)
        .align_y(Alignment::Center),
    )
    .padding([14, 18])
    .width(Length::Fill)
    .into()
}

pub(super) fn action_nav_row<'a>(
    label: &'static str,
    right_hint: String,
    on_press: Message,
    access: UiAccessSettings,
) -> Element<'a, Message> {
    container(
        button(
            row![
                text(label).size(access.px(16.0)).color(Color::WHITE),
                Space::with_width(Length::Fill),
                text(right_hint)
                    .size(access.px(15.0))
                    .color(theme::IOS_GRAY),
                icon(IconKind::ChevronRight, 15.0, theme::IOS_GRAY),
            ]
            .spacing(10)
            .align_y(Alignment::Center),
        )
        .padding([12, 14])
        .width(Length::Fill)
        .style(theme::settings_table_row_button)
        .on_press(on_press),
    )
    .padding(4)
    .width(Length::Fill)
    .into()
}

/// Authentic iOS / iPadOS `#30D158` Pill Switch Row inside an Inset Grouped Card.
pub(super) fn toggle_table_row<'a>(
    title: &'static str,
    subtitle: Option<&'static str>,
    enabled: bool,
    on_toggle: Message,
    access: UiAccessSettings,
) -> Element<'a, Message> {
    let mut text_col = column![text(title).size(access.px(16.0)).color(Color::WHITE),]
        .spacing(3)
        .width(Length::Fill);

    if let Some(sub) = subtitle {
        text_col = text_col.push(text(sub).size(access.px(13.0)).color(theme::IOS_GRAY));
    }

    container(
        row![text_col, ios_pill_switch(enabled, on_toggle)]
            .spacing(18)
            .align_y(Alignment::Center),
    )
    .padding([13, 18])
    .width(Length::Fill)
    .into()
}

pub(super) fn ios_pill_switch<'a>(enabled: bool, on_toggle: Message) -> Element<'a, Message> {
    let thumb = container(Space::new(Length::Fixed(26.0), Length::Fixed(26.0))).style(|_theme| {
        container::Style {
            background: Some(Background::Color(Color::WHITE)),
            border: Border {
                radius: 999.0.into(),
                ..Border::default()
            },
            shadow: iced::Shadow {
                color: Color::from_rgba(0.0, 0.0, 0.0, 0.30),
                offset: iced::Vector::new(0.0, 1.5),
                blur_radius: 3.0,
            },
            ..container::Style::default()
        }
    });

    let switch_row = if enabled {
        row![Space::with_width(Length::Fill), thumb].align_y(Alignment::Center)
    } else {
        row![thumb, Space::with_width(Length::Fill)].align_y(Alignment::Center)
    };

    button(switch_row)
        .width(Length::Fixed(52.0))
        .height(Length::Fixed(32.0))
        .padding([3, 3])
        .style(move |_theme, status| {
            let pressed = matches!(status, button::Status::Pressed);
            let bg = if enabled {
                if pressed {
                    Color::from_rgb8(42, 192, 80)
                } else {
                    theme::SYSTEM_GREEN
                }
            } else if pressed {
                Color::from_rgb8(76, 76, 82)
            } else {
                Color::from_rgb8(57, 57, 61)
            };
            button::Style {
                background: Some(Background::Color(bg)),
                text_color: Color::WHITE,
                border: Border {
                    color: Color::TRANSPARENT,
                    width: 0.0,
                    radius: 999.0.into(),
                },
                shadow: iced::Shadow::default(),
            }
        })
        .on_press(on_toggle)
        .into()
}
