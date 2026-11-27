//! The card that sends the owner to the setup page on their phone: a QR code, the steps, and
//! the address to type if the camera cannot be used.

use homeview_core::accounts::{IntegrationApp, PairingSession};
use homeview_i18n::{tr, trf};
use iced::widget::{column, container, image, row, text};
use iced::{Alignment, Background, Border, Color, Element, Length, Theme};

use super::rows::{activity, capsule_button, card, section, ButtonRole};
use crate::app::Message;
use crate::theme::{self, radius, space, type_scale, UiAccessSettings};

/// Side of the QR picture, and the white margin a camera needs around it.
const QR_SIZE: f32 = 208.0;
const QR_MARGIN: f32 = 12.0;
/// Diameter of the numbered circle in front of each step.
const STEP_MARK: f32 = 28.0;

/// What is true of every code, shown under the card.
fn code_note() -> &'static str {
    tr("The code works for 10 minutes. Homeview does not ask for a password and does not store one.")
}

/// Draws the phone setup section for `app` under `heading`. While the code has not arrived
/// yet a spinner stands in for the QR picture.
pub(super) fn phone_section<'a>(
    app: IntegrationApp,
    heading: &'static str,
    session: Option<&'a (PairingSession, image::Handle)>,
    access: UiAccessSettings,
) -> Element<'a, Message> {
    let mut words = column![text(heading)
        .size(access.px(type_scale::HEADLINE))
        .font(theme::FONT_BOLD)
        .color(theme::TEXT_PRIMARY)]
    .spacing(space::L)
    .width(Length::Fill);

    let mut steps = column![].spacing(space::M);
    for (idx, step) in app.scan_steps().into_iter().enumerate() {
        steps = steps.push(
            row![
                step_mark(idx + 1, access),
                text(step)
                    .size(access.px(type_scale::BODY))
                    .color(theme::TEXT_SECONDARY)
                    .width(Length::Fill),
            ]
            .spacing(space::M)
            .align_y(Alignment::Center),
        );
    }
    words = words.push(steps);

    if let Some((session, _)) = session {
        words = words.push(
            column![
                text(tr("Or type this address into the phone's browser:"))
                    .size(access.px(type_scale::FOOTNOTE))
                    .color(theme::IOS_GRAY),
                address_box(&session.pair_url, access),
            ]
            .spacing(space::S),
        );
    }
    words = words.push(capsule_button(
        tr("New QR Code"),
        ButtonRole::Secondary,
        Message::RefreshPairingQr(app),
        access,
    ));

    let code: Element<'a, Message> = match session {
        Some((session, handle)) => column![
            qr_picture(handle),
            text(trf!("Code {code}", code = session.code))
                .size(access.px(type_scale::BODY))
                .font(theme::FONT_SEMIBOLD)
                .color(theme::TEXT_PRIMARY),
        ]
        .spacing(space::M)
        .align_x(Alignment::Center)
        .into(),
        None => qr_placeholder(access),
    };

    section(
        None,
        card(
            row![code, words]
                .spacing(space::XXL)
                .align_y(Alignment::Center),
            space::XL,
            access,
        ),
        Some(code_note()),
        access,
    )
}

/// The QR code on the white background a phone camera needs.
fn qr_picture<'a>(handle: &image::Handle) -> Element<'a, Message> {
    container(
        image(handle.clone())
            .width(Length::Fixed(QR_SIZE))
            .height(Length::Fixed(QR_SIZE)),
    )
    .padding(QR_MARGIN)
    .style(|_theme: &Theme| container::Style {
        background: Some(Background::Color(Color::WHITE)),
        border: Border {
            radius: radius::CARD.into(),
            ..Border::default()
        },
        ..container::Style::default()
    })
    .into()
}

/// Shown where the QR code will be while it is still being made: a spinner in an outlined
/// square of the same size, so nothing moves when the code arrives.
fn qr_placeholder<'a>(access: UiAccessSettings) -> Element<'a, Message> {
    let side = QR_SIZE + 2.0 * QR_MARGIN;
    let high_contrast = access.high_contrast;
    container(
        column![
            activity(28.0, theme::TEXT_SECONDARY, access),
            text(tr("Preparing code…"))
                .size(access.px(type_scale::FOOTNOTE))
                .color(theme::IOS_GRAY),
        ]
        .spacing(space::M)
        .align_x(Alignment::Center),
    )
    .width(Length::Fixed(side))
    .height(Length::Fixed(side))
    .center_x(Length::Fixed(side))
    .center_y(Length::Fixed(side))
    .style(move |_theme: &Theme| container::Style {
        background: Some(Background::Color(Color::from_rgba(1.0, 1.0, 1.0, 0.04))),
        border: Border {
            color: Color::from_rgba(1.0, 1.0, 1.0, if high_contrast { 0.30 } else { 0.10 }),
            width: 1.0,
            radius: radius::CARD.into(),
        },
        ..container::Style::default()
    })
    .into()
}

/// The blue circle with a step's number in it.
fn step_mark<'a>(number: usize, access: UiAccessSettings) -> Element<'a, Message> {
    container(
        text(number.to_string())
            .size(access.px(type_scale::FOOTNOTE))
            .font(theme::FONT_BOLD)
            .color(Color::WHITE),
    )
    .width(Length::Fixed(STEP_MARK))
    .height(Length::Fixed(STEP_MARK))
    .center_x(Length::Fixed(STEP_MARK))
    .center_y(Length::Fixed(STEP_MARK))
    .style(|_theme: &Theme| container::Style {
        background: Some(Background::Color(theme::SYSTEM_BLUE)),
        border: Border {
            radius: 999.0.into(),
            ..Border::default()
        },
        ..container::Style::default()
    })
    .into()
}

/// The setup page's address in a blue-tinted box. Long addresses wrap inside it.
fn address_box<'a>(address: &str, access: UiAccessSettings) -> Element<'a, Message> {
    let high_contrast = access.high_contrast;
    container(
        text(address.to_string())
            .size(access.px(type_scale::FOOTNOTE))
            .font(theme::FONT_SEMIBOLD)
            .color(theme::SYSTEM_BLUE),
    )
    .padding([space::S, space::M])
    .style(move |_theme: &Theme| container::Style {
        background: Some(Background::Color(Color {
            a: 0.14,
            ..theme::SYSTEM_BLUE
        })),
        border: Border {
            color: Color {
                a: if high_contrast { 0.7 } else { 0.0 },
                ..theme::SYSTEM_BLUE
            },
            width: 1.0,
            radius: radius::CONTROL.into(),
        },
        ..container::Style::default()
    })
    .into()
}
