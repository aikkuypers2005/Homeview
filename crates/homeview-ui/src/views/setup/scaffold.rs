//! The one layout every step of the Setup Assistant uses, so all of them look alike: black,
//! Back in the top left, then one centred column with a blue symbol, a large bold title, one
//! grey sentence and the choice, and at the bottom one filled blue button with at most one
//! plain blue text button under it.

use iced::widget::{button, column, container, row, text, Space};
use iced::{Alignment, Background, Border, Color, Element, Length, Padding, Theme};

use super::centred::centred;
use crate::app::{Message, SetupMessage};
use crate::motion::scroll::momentum_scroll;
use crate::theme::{self, space, type_scale, UiAccessSettings};
use crate::widgets::icon::{icon, IconKind};
use crate::widgets::motion::pressable;

/// How wide the column of a step is.
pub const COLUMN_WIDTH: f32 = 620.0;
/// A device family's own setup is wider: it was laid out for Settings.
pub const WIDE_COLUMN_WIDTH: f32 = 780.0;
/// The filled button at the bottom.
const BUTTON_WIDTH: f32 = 380.0;
const BUTTON_HEIGHT: f32 = 54.0;
const BUTTON_RADIUS: f32 = 14.0;
/// Size of the symbol above the title.
pub const SYMBOL_SIZE: f32 = 72.0;
const TITLE_SIZE: f32 = 40.0;
const SENTENCE_SIZE: f32 = 19.0;
/// Space between the strip that holds Back and the symbol.
const TOP_SPACE: f32 = 40.0;
/// Height of the strip that holds Back.
const TOP_BAR: f32 = 76.0;
/// Space under the buttons, above the bottom edge of the screen.
const BOTTOM_MARGIN: f32 = 52.0;

/// The filled button: its label, and what it does (`None` dims it until a choice is made).
pub struct Primary<'a> {
    pub label: &'a str,
    pub on_press: Option<Message>,
}

/// Everything one step shows.
pub struct Step<'a> {
    pub symbol: Option<Element<'a, Message>>,
    pub title: Option<&'a str>,
    pub sentence: Option<String>,
    pub body: Option<Element<'a, Message>>,
    pub primary: Option<Primary<'a>>,
    /// The plain text button under the filled one.
    pub secondary: Option<(&'a str, Message)>,
    /// Back in the top left. Every step after Hello has it.
    pub back: bool,
    pub width: f32,
    /// Short pages (Welcome) sit in the middle of the screen instead of under the top.
    pub centred: bool,
}

impl<'a> Step<'a> {
    pub fn new(title: &'a str) -> Self {
        Self {
            symbol: None,
            title: Some(title),
            sentence: None,
            body: None,
            primary: None,
            secondary: None,
            back: true,
            width: COLUMN_WIDTH,
            centred: false,
        }
    }

    pub fn symbol(mut self, symbol: impl Into<Element<'a, Message>>) -> Self {
        self.symbol = Some(symbol.into());
        self
    }

    pub fn sentence(mut self, sentence: impl Into<String>) -> Self {
        self.sentence = Some(sentence.into());
        self
    }

    pub fn body(mut self, body: impl Into<Element<'a, Message>>) -> Self {
        self.body = Some(body.into());
        self
    }

    pub fn primary(mut self, label: &'a str, on_press: Option<Message>) -> Self {
        self.primary = Some(Primary { label, on_press });
        self
    }

    pub fn secondary(mut self, label: &'a str, on_press: Message) -> Self {
        self.secondary = Some((label, on_press));
        self
    }
}

/// A blue symbol from the icon set, at the size every step uses.
pub fn symbol<'a>(kind: IconKind) -> Element<'a, Message> {
    icon(kind, SYMBOL_SIZE, theme::SYSTEM_BLUE)
}

/// Lays a step out.
pub fn screen<'a>(step: Step<'a>, access: UiAccessSettings) -> Element<'a, Message> {
    let back: Element<'a, Message> = if step.back {
        pressable(
            button(
                row![
                    icon(IconKind::ChevronLeft, 17.0, theme::SYSTEM_BLUE),
                    text(homeview_i18n::tr("Back"))
                        .size(access.px(type_scale::BODY + 2.0))
                        .color(theme::SYSTEM_BLUE),
                ]
                .spacing(space::XS)
                .align_y(Alignment::Center),
            )
            .padding([space::M, space::L])
            .style(theme::settings_nav_back_button)
            .on_press(Message::Setup(SetupMessage::Back)),
            !access.reduce_motion,
        )
    } else {
        Space::new(Length::Shrink, Length::Shrink).into()
    };
    let top_bar = container(back)
        .height(Length::Fixed(TOP_BAR))
        .padding(Padding {
            left: space::L,
            ..Padding::ZERO
        })
        .center_y(Length::Fixed(TOP_BAR));

    let mut middle = column![].spacing(space::L).align_x(Alignment::Center);
    if let Some(symbol) = step.symbol {
        middle = middle.push(symbol);
    }
    let mut heading = column![]
        .spacing(space::M)
        .align_x(Alignment::Center)
        .width(Length::Fill);
    if let Some(title) = step.title {
        heading = heading.push(centred(
            title,
            access.px(TITLE_SIZE),
            theme::FONT_BOLD,
            theme::TEXT_PRIMARY,
        ));
    }
    if let Some(sentence) = step.sentence {
        heading = heading.push(centred(
            sentence,
            access.px(SENTENCE_SIZE),
            theme::FONT_REGULAR,
            theme::IOS_GRAY,
        ));
    }
    middle = middle.push(heading);
    if let Some(body) = step.body {
        middle = middle.push(Space::with_height(Length::Fixed(space::M)));
        middle = middle.push(body);
    }
    let column_box = container(container(middle).max_width(step.width).width(Length::Fill))
        .padding(Padding {
            top: TOP_SPACE,
            bottom: space::XXL,
            left: space::XL,
            right: space::XL,
        })
        .width(Length::Fill)
        .center_x(Length::Fill);
    let middle: Element<'a, Message> = if step.centred {
        column_box.center_y(Length::Fill).into()
    } else {
        momentum_scroll(column_box).height(Length::Fill).into()
    };

    let mut bottom = column![]
        .spacing(space::S)
        .align_x(Alignment::Center)
        .width(Length::Fill);
    if let Some(primary) = step.primary {
        bottom = bottom.push(filled_button(primary.label, primary.on_press, access));
    }
    match step.secondary {
        Some((label, on_press)) => bottom = bottom.push(text_button(label, on_press, access)),
        // The space a text button would take, so the filled button sits at the same height on
        // every step.
        None => {
            bottom = bottom.push(Space::with_height(Length::Fixed(text_button_height(
                access,
            ))))
        }
    }
    let bottom = container(bottom)
        .padding(Padding {
            top: space::L,
            bottom: BOTTOM_MARGIN,
            ..Padding::ZERO
        })
        .width(Length::Fill);

    container(
        column![top_bar, middle, bottom]
            .width(Length::Fill)
            .height(Length::Fill),
    )
    .width(Length::Fill)
    .height(Length::Fill)
    .style(|_theme| container::Style {
        background: Some(Background::Color(Color::BLACK)),
        ..container::Style::default()
    })
    .into()
}

/// How tall the plain text button is, for keeping its place when there is none.
fn text_button_height(access: UiAccessSettings) -> f32 {
    access.px(type_scale::BODY + 1.0) * 1.3 + 2.0 * space::M
}

/// The filled blue button; dimmed and untappable without `on_press`.
pub fn filled_button<'a>(
    label: &'a str,
    on_press: Option<Message>,
    access: UiAccessSettings,
) -> Element<'a, Message> {
    let enabled = on_press.is_some();
    let content = container(
        text(label)
            .size(access.px(type_scale::BODY + 1.0))
            .font(theme::FONT_SEMIBOLD),
    )
    .center_x(Length::Fill)
    .center_y(Length::Fill);
    let mut filled = button(content)
        .width(Length::Fixed(BUTTON_WIDTH))
        .height(Length::Fixed(BUTTON_HEIGHT))
        .padding(0)
        .style(filled_style);
    if let Some(message) = on_press {
        filled = filled.on_press(message);
    }
    pressable(filled, enabled && !access.reduce_motion)
}

/// A plain blue text button.
pub fn text_button<'a>(
    label: &'a str,
    on_press: Message,
    access: UiAccessSettings,
) -> Element<'a, Message> {
    pressable(
        button(
            text(label)
                .size(access.px(type_scale::BODY + 1.0))
                .color(theme::SYSTEM_BLUE),
        )
        .padding([space::M, space::L])
        .style(theme::settings_nav_back_button)
        .on_press(on_press),
        !access.reduce_motion,
    )
}

fn filled_style(_theme: &Theme, status: button::Status) -> button::Style {
    let (background, text_color) = match status {
        button::Status::Disabled => (
            Color::from_rgb(0.17, 0.17, 0.18),
            Color::from_rgb(0.42, 0.42, 0.45),
        ),
        button::Status::Pressed => (Color::from_rgb(0.03, 0.42, 0.85), Color::WHITE),
        button::Status::Hovered => (Color::from_rgb(0.12, 0.56, 1.0), Color::WHITE),
        button::Status::Active => (theme::SYSTEM_BLUE, Color::WHITE),
    };
    button::Style {
        background: Some(Background::Color(background)),
        text_color,
        border: Border {
            radius: BUTTON_RADIUS.into(),
            ..Border::default()
        },
        ..button::Style::default()
    }
}
