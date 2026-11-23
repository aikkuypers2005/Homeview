//! Building blocks shared by every settings pane: sections, grouped cards and their rows,
//! buttons, the segmented control and the small status marks.

use iced::widget::{button, canvas, column, container, row, text, Space};
use iced::{alignment, border, Alignment, Background, Border, Color, Element, Length, Padding};
use iced::{Shadow, Theme};

use crate::app::Message;
use crate::theme::{self, space, type_scale, UiAccessSettings};
use crate::widgets::icon::{icon, IconKind};
use crate::widgets::motion::pressable;
use crate::widgets::pill_slider::PillSlider;
use crate::widgets::spinner::spinner;
use crate::widgets::switch::switch;

/// Space between the edge of a card and the content of its rows.
pub(super) const ROW_INSET: f32 = space::L;
/// Rows are at least this tall, so a finger can hit them.
const ROW_MIN_HEIGHT: f32 = 56.0;
const ROW_PADDING_Y: f32 = space::M;
/// Corner radius of a grouped card; the same as `theme::settings_inset_group`.
const CARD_RADIUS: f32 = 14.0;
/// Thickness of the card outline that rows must stay inside.
const CARD_BORDER: f32 = 1.0;
/// Height of the sliders in Settings.
const SLIDER_HEIGHT: f32 = 36.0;

/// One row of a grouped card.
pub(super) enum GroupRow<'a> {
    /// Shows something; touching it does nothing (or it holds its own control).
    Plain(Element<'a, Message>),
    /// The whole row is a button that highlights while pressed.
    Tappable(Element<'a, Message>, Message),
}

/// A section of a pane: an optional small grey heading, the body, and an optional grey
/// explanation underneath.
pub(super) fn section<'a>(
    header: Option<&str>,
    body: Element<'a, Message>,
    footer: Option<&str>,
    access: UiAccessSettings,
) -> Element<'a, Message> {
    let caption = |content: String, font| {
        container(
            text(content)
                .size(access.px(type_scale::CAPTION))
                .font(font)
                .color(theme::IOS_GRAY),
        )
        .padding(Padding {
            left: ROW_INSET,
            right: ROW_INSET,
            ..Padding::ZERO
        })
    };

    let mut section = column![].spacing(space::S).width(Length::Fill);
    if let Some(header) = header {
        section = section.push(caption(header.to_uppercase(), theme::FONT_SEMIBOLD));
    }
    section = section.push(body);
    if let Some(footer) = footer {
        section = section.push(caption(footer.to_string(), theme::FONT_REGULAR));
    }
    section.into()
}

/// A grouped card: the rows stacked with hairlines between them.
pub(super) fn group<'a>(rows: Vec<GroupRow<'a>>, access: UiAccessSettings) -> Element<'a, Message> {
    let last = rows.len().saturating_sub(1);
    let mut stacked = column![].width(Length::Fill);
    for (idx, group_row) in rows.into_iter().enumerate() {
        if idx > 0 {
            stacked = stacked.push(hairline(ROW_INSET));
        }
        stacked = stacked.push(match group_row {
            GroupRow::Plain(content) => content,
            GroupRow::Tappable(content, on_press) => button(content)
                .padding(0)
                .width(Length::Fill)
                .style(row_highlight(idx == 0, idx == last))
                .on_press(on_press)
                .into(),
        });
    }
    card(stacked, CARD_BORDER, access)
}

/// The surface of a grouped card around any content.
pub(super) fn card<'a>(
    content: impl Into<Element<'a, Message>>,
    padding: impl Into<Padding>,
    access: UiAccessSettings,
) -> Element<'a, Message> {
    container(content)
        .padding(padding)
        .width(Length::Fill)
        .style(theme::settings_inset_group(access.high_contrast))
        .into()
}

/// A one-pixel divider starting `left` pixels in from the edge.
pub(super) fn hairline<'a>(left: f32) -> Element<'a, Message> {
    row![
        Space::with_width(Length::Fixed(left)),
        container(Space::new(Length::Fill, Length::Fixed(1.0))).style(theme::settings_hairline),
    ]
    .width(Length::Fill)
    .into()
}

/// Gives row content the standard padding and minimum height, centred vertically.
pub(super) fn framed<'a>(content: impl Into<Element<'a, Message>>) -> Element<'a, Message> {
    // The zero-width spacer holds the row open to its minimum height.
    let strut = Space::new(
        Length::Fixed(0.0),
        Length::Fixed(ROW_MIN_HEIGHT - 2.0 * ROW_PADDING_Y),
    );
    container(row![strut, content.into()].align_y(Alignment::Center))
        .padding([ROW_PADDING_Y, ROW_INSET])
        .width(Length::Fill)
        .into()
}

/// The main text of a row.
pub(super) fn row_label<'a>(
    label: impl Into<String>,
    access: UiAccessSettings,
) -> iced::widget::Text<'a> {
    text(label.into())
        .size(access.px(type_scale::BODY))
        .color(theme::TEXT_PRIMARY)
}

/// The grey value at the right-hand end of a row. It takes the space the label leaves and
/// wraps rather than running off the card.
pub(super) fn row_value<'a>(
    value: impl Into<String>,
    color: Color,
    access: UiAccessSettings,
) -> iced::widget::Text<'a> {
    text(value.into())
        .size(access.px(type_scale::BODY))
        .color(color)
        .width(Length::Fill)
        .align_x(alignment::Horizontal::Right)
}

/// A row with a label on the left and its value on the right.
pub(super) fn value_row<'a>(
    label: impl Into<String>,
    value: impl Into<String>,
    access: UiAccessSettings,
) -> GroupRow<'a> {
    GroupRow::Plain(framed(
        row![
            row_label(label, access),
            row_value(value, theme::IOS_GRAY, access),
        ]
        .spacing(space::L),
    ))
}

/// A row that leads somewhere else: label, an optional grey hint, and a chevron.
pub(super) fn nav_row<'a>(
    label: impl Into<String>,
    hint: impl Into<String>,
    on_press: Message,
    access: UiAccessSettings,
) -> GroupRow<'a> {
    GroupRow::Tappable(
        framed(
            row![
                row_label(label, access),
                row_value(hint, theme::IOS_GRAY, access),
                chevron(),
            ]
            .spacing(space::M)
            .align_y(Alignment::Center),
        ),
        on_press,
    )
}

/// A row that does something when tapped, with its label in `tint` (blue for actions, red
/// for removing). With no `on_press` it is shown greyed out and does nothing.
pub(super) fn action_row<'a>(
    label: impl Into<String>,
    tint: Color,
    on_press: Option<Message>,
    access: UiAccessSettings,
) -> GroupRow<'a> {
    let label = |color| {
        framed(
            text(label.into())
                .size(access.px(type_scale::BODY))
                .color(color)
                .width(Length::Fill),
        )
    };
    match on_press {
        Some(on_press) => GroupRow::Tappable(label(tint), on_press),
        None => GroupRow::Plain(label(theme::IOS_GRAY)),
    }
}

/// A row with a title, an optional explanation under it, and a switch.
pub(super) fn toggle_row<'a>(
    title: &str,
    explanation: Option<&str>,
    enabled: bool,
    on_toggle: Message,
    access: UiAccessSettings,
) -> GroupRow<'a> {
    let mut words = column![row_label(title, access)]
        .spacing(2)
        .width(Length::Fill);
    if let Some(explanation) = explanation {
        words = words.push(
            text(explanation.to_string())
                .size(access.px(type_scale::FOOTNOTE))
                .color(theme::IOS_GRAY),
        );
    }
    GroupRow::Plain(framed(
        row![words, switch(enabled, on_toggle, access)]
            .spacing(space::L)
            .align_y(Alignment::Center),
    ))
}

/// A row of plain words: an optional title in white and a paragraph in grey.
pub(super) fn note_row<'a>(
    title: Option<&str>,
    body: impl Into<String>,
    access: UiAccessSettings,
) -> GroupRow<'a> {
    let mut words = column![].spacing(space::XS).width(Length::Fill);
    if let Some(title) = title {
        words = words.push(row_label(title, access));
    }
    words = words.push(
        text(body.into())
            .size(access.px(type_scale::FOOTNOTE))
            .color(theme::TEXT_SECONDARY),
    );
    GroupRow::Plain(framed(words))
}

/// A row holding a slider: its name and value above, the slider between two icons below.
pub(super) fn slider_row<'a>(
    title: &str,
    percent: u8,
    lowest: f32,
    ends: (IconKind, IconKind),
    on_change: fn(u8) -> Message,
    access: UiAccessSettings,
) -> GroupRow<'a> {
    let slider = canvas(PillSlider::horizontal(
        percent as f32,
        lowest,
        100.0,
        theme::SYSTEM_WHITE,
        move |value| on_change(value.round() as u8),
    ))
    .width(Length::Fill)
    .height(Length::Fixed(SLIDER_HEIGHT));

    GroupRow::Plain(
        container(
            column![
                row![
                    row_label(title, access),
                    row_value(format!("{percent}%"), theme::IOS_GRAY, access),
                ]
                .spacing(space::L),
                row![
                    icon(ends.0, 20.0, theme::IOS_GRAY),
                    slider,
                    icon(ends.1, 24.0, theme::TEXT_PRIMARY),
                ]
                .spacing(space::M)
                .align_y(Alignment::Center),
            ]
            .spacing(space::M),
        )
        .padding([space::L, ROW_INSET])
        .width(Length::Fill)
        .into(),
    )
}

/// A row holding a segmented control under its title.
pub(super) fn choice_row<'a>(
    title: Option<&str>,
    choices: Vec<(&'static str, bool, Message)>,
    access: UiAccessSettings,
) -> GroupRow<'a> {
    let mut content = column![].spacing(space::M).width(Length::Fill);
    if let Some(title) = title {
        content = content.push(row_label(title, access));
    }
    content = content.push(segmented(choices, access));
    GroupRow::Plain(
        container(content)
            .padding([space::L, ROW_INSET])
            .width(Length::Fill)
            .into(),
    )
}

/// A segmented control: equal segments in one track, the chosen one raised.
fn segmented<'a>(
    choices: Vec<(&'static str, bool, Message)>,
    access: UiAccessSettings,
) -> Element<'a, Message> {
    let mut segments = row![].spacing(space::XS);
    for (label, chosen, on_press) in choices {
        segments = segments.push(
            button(
                container(
                    text(label)
                        .size(access.px(type_scale::BODY))
                        .font(if chosen {
                            theme::FONT_SEMIBOLD
                        } else {
                            theme::FONT_REGULAR
                        }),
                )
                .width(Length::Fill)
                .center_x(Length::Fill),
            )
            .width(Length::FillPortion(1))
            .padding([space::M, space::S])
            .style(theme::segment_button(chosen))
            .on_press(on_press),
        );
    }
    container(segments)
        .padding(space::XS)
        .width(Length::Fill)
        .style(theme::segmented_track(access.high_contrast))
        .into()
}

/// What a capsule button is for, which decides its colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ButtonRole {
    /// The one thing to do next: filled blue.
    Primary,
    /// Something else that can be done: quiet grey.
    Secondary,
    /// Removes something: filled red.
    Destructive,
}

/// A capsule button that shrinks slightly while pressed.
pub(super) fn capsule_button<'a>(
    label: impl Into<String>,
    role: ButtonRole,
    on_press: Message,
    access: UiAccessSettings,
) -> Element<'a, Message> {
    let capsule = button(
        text(label.into())
            .size(access.px(type_scale::BODY))
            .font(theme::FONT_SEMIBOLD),
    )
    .padding([14.0, 28.0])
    .on_press(on_press);
    let capsule = match role {
        ButtonRole::Primary => capsule.style(theme::action_button(true, theme::SYSTEM_BLUE)),
        ButtonRole::Secondary => capsule.style(theme::action_button(false, theme::SYSTEM_WHITE)),
        ButtonRole::Destructive => capsule.style(theme::action_button(true, theme::SYSTEM_RED)),
    };
    pressable(capsule, !access.reduce_motion)
}

/// The chevron at the end of a row that leads somewhere.
pub(super) fn chevron<'a>() -> Element<'a, Message> {
    icon(IconKind::ChevronRight, 15.0, theme::IOS_GRAY)
}

/// A turning activity indicator. With Reduce Motion it stands still.
pub(super) fn activity<'a>(
    size: f32,
    color: Color,
    access: UiAccessSettings,
) -> Element<'a, Message> {
    let phase = if access.reduce_motion {
        0.0
    } else {
        access.phase
    };
    spinner(size, color, phase)
}

/// A small filled circle, optionally ringed so it stays visible on a coloured background.
pub(super) fn dot<'a>(diameter: f32, color: Color, ring: Option<Color>) -> Element<'a, Message> {
    container(Space::new(Length::Fixed(diameter), Length::Fixed(diameter)))
        .style(move |_theme: &Theme| container::Style {
            background: Some(Background::Color(color)),
            border: Border {
                color: ring.unwrap_or(Color::TRANSPARENT),
                width: if ring.is_some() { 1.5 } else { 0.0 },
                radius: 999.0.into(),
            },
            ..container::Style::default()
        })
        .into()
}

/// A capsule label tinted with `tint`: a mark (dot or spinner) and a word or two.
pub(super) fn pill<'a>(
    mark: Element<'a, Message>,
    label: &'static str,
    tint: Color,
    access: UiAccessSettings,
) -> Element<'a, Message> {
    let high_contrast = access.high_contrast;
    container(
        row![
            mark,
            text(label)
                .size(access.px(type_scale::FOOTNOTE))
                .font(theme::FONT_SEMIBOLD)
                .color(tint),
        ]
        .spacing(space::S)
        .align_y(Alignment::Center),
    )
    .padding([space::S, 14.0])
    .style(move |_theme: &Theme| container::Style {
        background: Some(Background::Color(Color { a: 0.16, ..tint })),
        border: Border {
            color: Color {
                a: if high_contrast { 0.7 } else { 0.0 },
                ..tint
            },
            width: 1.0,
            radius: 999.0.into(),
        },
        ..container::Style::default()
    })
    .into()
}

/// Pressed and hovered backgrounds for a tappable row. The first and last rows of a card
/// follow its rounded corners.
fn row_highlight(first: bool, last: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    let inner = CARD_RADIUS - CARD_BORDER;
    let top = if first { inner } else { 0.0 };
    let bottom = if last { inner } else { 0.0 };
    move |_theme: &Theme, status: button::Status| {
        let alpha = match status {
            button::Status::Pressed => 0.12,
            button::Status::Hovered => 0.05,
            _ => 0.0,
        };
        button::Style {
            background: Some(Background::Color(Color::from_rgba(1.0, 1.0, 1.0, alpha))),
            text_color: theme::TEXT_PRIMARY,
            border: Border {
                color: Color::TRANSPARENT,
                width: 0.0,
                radius: border::Radius {
                    top_left: top,
                    top_right: top,
                    bottom_right: bottom,
                    bottom_left: bottom,
                },
            },
            shadow: Shadow::default(),
        }
    }
}
