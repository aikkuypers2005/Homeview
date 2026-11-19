//! On-screen keyboard for the wall panel, which has no physical keyboard.
//!
//! When it is enabled the search fields become tap targets that raise this keyboard instead of
//! waiting for hardware keys. Hardware keys still work while it is open.

use iced::alignment::Vertical;
use iced::widget::{button, column, container, mouse_area, row, text, Space};
use iced::{Alignment, Background, Border, Color, Element, Length, Padding, Theme};

use crate::app::Message;
use crate::theme::{self, radius, space, type_scale, UiAccessSettings};

/// The text field the keyboard is typing into.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyboardTarget {
    SpotifySearch,
    SettingsSearch,
    WeatherCity,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyPress {
    Char(char),
    Space,
    Backspace,
    Clear,
    Shift,
    ToggleSymbols,
    Done,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct KeyboardState {
    pub target: Option<KeyboardTarget>,
    pub shift: bool,
    pub symbols: bool,
}

/// What a view needs to know to draw its search field.
#[derive(Debug, Clone, Copy, Default)]
pub struct KeyboardUi {
    /// The on-screen keyboard is in use, so fields open it instead of taking hardware focus.
    pub enabled: bool,
    pub target: Option<KeyboardTarget>,
}

impl KeyboardUi {
    pub fn is_typing_into(self, target: KeyboardTarget) -> bool {
        self.enabled && self.target == Some(target)
    }
}

/// Applies a key to `text`. Returns `true` if the keyboard should close.
pub fn apply_key(state: &mut KeyboardState, text: &mut String, key: KeyPress) -> bool {
    const MAX_CHARS: usize = 60;
    match key {
        KeyPress::Char(c) => {
            if text.chars().count() < MAX_CHARS {
                if state.shift {
                    text.extend(c.to_uppercase());
                } else {
                    text.push(c);
                }
            }
            state.shift = false;
        }
        KeyPress::Space => {
            if !text.is_empty() && !text.ends_with(' ') && text.chars().count() < MAX_CHARS {
                text.push(' ');
            }
        }
        KeyPress::Backspace => {
            text.pop();
        }
        KeyPress::Clear => text.clear(),
        KeyPress::Shift => state.shift = !state.shift,
        KeyPress::ToggleSymbols => {
            state.symbols = !state.symbols;
            state.shift = false;
        }
        KeyPress::Done => return true,
    }
    false
}

const KEY_HEIGHT: f32 = 60.0;
const LETTER_ROWS: [&str; 3] = ["qwertyuiop", "asdfghjkl", "zxcvbnm"];
const SYMBOL_ROWS: [&str; 3] = ["1234567890", "-/:;()&@\"", ".,?!'"];

fn key_style(emphasis: KeyEmphasis) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_theme: &Theme, status: button::Status| {
        let pressed = matches!(status, button::Status::Pressed);
        let (background, text_color) = match emphasis {
            KeyEmphasis::Letter => (
                if pressed {
                    Color::from_rgb8(110, 110, 116)
                } else {
                    Color::from_rgb8(72, 72, 76)
                },
                Color::WHITE,
            ),
            KeyEmphasis::Function => (
                if pressed {
                    Color::from_rgb8(72, 72, 76)
                } else {
                    theme::SURFACE_RAISED
                },
                Color::WHITE,
            ),
            KeyEmphasis::Active => (Color::WHITE, Color::from_rgb8(20, 20, 22)),
            KeyEmphasis::Confirm => (
                if pressed {
                    Color::from_rgb8(8, 110, 220)
                } else {
                    theme::SYSTEM_BLUE
                },
                Color::WHITE,
            ),
        };
        button::Style {
            background: Some(Background::Color(background)),
            text_color,
            border: Border {
                radius: radius::CONTROL.into(),
                ..Border::default()
            },
            shadow: iced::Shadow::default(),
        }
    }
}

#[derive(Debug, Clone, Copy)]
enum KeyEmphasis {
    Letter,
    Function,
    Active,
    Confirm,
}

fn key<'a>(
    label: String,
    portion: u16,
    emphasis: KeyEmphasis,
    press: KeyPress,
    access: UiAccessSettings,
) -> Element<'a, Message> {
    button(
        container(text(label).size(access.px(22.0)).font(theme::FONT_REGULAR))
            .width(Length::Fill)
            .height(Length::Fill)
            .center_x(Length::Fill)
            .center_y(Length::Fill),
    )
    .width(Length::FillPortion(portion))
    .height(Length::Fixed(KEY_HEIGHT))
    .padding(0)
    .style(key_style(emphasis))
    .on_press(Message::KeyboardKey(press))
    .into()
}

/// The keyboard panel, docked to the bottom of the screen.
pub fn view<'a>(
    state: KeyboardState,
    current_text: &'a str,
    placeholder: &'static str,
    access: UiAccessSettings,
) -> Element<'a, Message> {
    let rows = if state.symbols {
        SYMBOL_ROWS
    } else {
        LETTER_ROWS
    };
    let char_key = |c: char| {
        let shown = if state.shift && !state.symbols {
            c.to_uppercase().to_string()
        } else {
            c.to_string()
        };
        key(shown, 2, KeyEmphasis::Letter, KeyPress::Char(c), access)
    };

    // What is being typed, repeated above the keys in case the field itself is covered.
    let preview = row![
        text(if current_text.is_empty() {
            placeholder.to_string()
        } else {
            current_text.to_string()
        })
        .size(access.px(type_scale::HEADLINE))
        .color(if current_text.is_empty() {
            theme::TEXT_TERTIARY
        } else {
            theme::TEXT_PRIMARY
        })
        .width(Length::Fill),
        button(
            text("Clear")
                .size(access.px(type_scale::BODY))
                .font(theme::FONT_SEMIBOLD)
                .color(theme::SYSTEM_BLUE),
        )
        .padding([space::S, space::M])
        .style(theme::settings_nav_back_button)
        .on_press(Message::KeyboardKey(KeyPress::Clear)),
    ]
    .align_y(Alignment::Center)
    .padding(Padding {
        top: 0.0,
        right: space::XS,
        bottom: 0.0,
        left: space::M,
    });

    let mut first = row![].spacing(space::S);
    for c in rows[0].chars() {
        first = first.push(char_key(c));
    }

    // The second row is one key shorter, so it is inset by half a key on each side.
    let mut second = row![Space::with_width(Length::FillPortion(1))].spacing(space::S);
    for c in rows[1].chars() {
        second = second.push(char_key(c));
    }
    second = second.push(Space::with_width(Length::FillPortion(1)));

    let mut third = row![].spacing(space::S);
    third = third.push(if state.symbols {
        Space::with_width(Length::FillPortion(3)).into()
    } else {
        key(
            "Shift".to_string(),
            3,
            if state.shift {
                KeyEmphasis::Active
            } else {
                KeyEmphasis::Function
            },
            KeyPress::Shift,
            access,
        )
    });
    for c in rows[2].chars() {
        third = third.push(char_key(c));
    }
    third = third.push(key(
        "Delete".to_string(),
        3,
        KeyEmphasis::Function,
        KeyPress::Backspace,
        access,
    ));

    let bottom = row![
        key(
            if state.symbols { "ABC" } else { "123" }.to_string(),
            3,
            KeyEmphasis::Function,
            KeyPress::ToggleSymbols,
            access,
        ),
        key(
            "space".to_string(),
            12,
            KeyEmphasis::Letter,
            KeyPress::Space,
            access,
        ),
        key(
            "Done".to_string(),
            3,
            KeyEmphasis::Confirm,
            KeyPress::Done,
            access,
        ),
    ]
    .spacing(space::S);

    let panel = container(
        column![preview, first, second, third, bottom]
            .spacing(space::S)
            .max_width(1180),
    )
    .width(Length::Fill)
    .center_x(Length::Fill)
    .padding(Padding {
        top: space::M,
        right: space::XL,
        bottom: space::L,
        left: space::XL,
    })
    .style(|_theme| container::Style {
        background: Some(Background::Color(theme::SURFACE_ELEVATED)),
        border: Border {
            color: Color::from_rgba(1.0, 1.0, 1.0, 0.14),
            width: 1.0,
            radius: 0.0.into(),
        },
        ..container::Style::default()
    });

    // Swallow taps between the keys so they never reach the screen underneath.
    let panel = mouse_area(panel).on_press(Message::NoOp);

    container(panel)
        .width(Length::Fill)
        .height(Length::Fill)
        .align_y(Vertical::Bottom)
        .into()
}

#[cfg(test)]
mod tests {
    use super::{apply_key, KeyPress, KeyboardState};

    fn type_all(state: &mut KeyboardState, text: &mut String, keys: &[KeyPress]) -> bool {
        keys.iter().any(|key| apply_key(state, text, *key))
    }

    #[test]
    fn shift_capitalises_exactly_one_letter() {
        let mut state = KeyboardState::default();
        let mut text = String::new();
        type_all(
            &mut state,
            &mut text,
            &[
                KeyPress::Shift,
                KeyPress::Char('r'),
                KeyPress::Char('o'),
                KeyPress::Char('t'),
            ],
        );
        assert_eq!(text, "Rot");
        assert!(!state.shift);
    }

    #[test]
    fn space_never_leads_or_doubles_and_delete_removes_one_character() {
        let mut state = KeyboardState::default();
        let mut text = String::new();
        type_all(
            &mut state,
            &mut text,
            &[
                KeyPress::Space,
                KeyPress::Char('a'),
                KeyPress::Space,
                KeyPress::Space,
                KeyPress::Char('é'),
            ],
        );
        assert_eq!(text, "a é");

        apply_key(&mut state, &mut text, KeyPress::Backspace);
        assert_eq!(text, "a ", "delete removes a whole character, not a byte");

        apply_key(&mut state, &mut text, KeyPress::Clear);
        assert!(text.is_empty());
        // Deleting from an empty field is harmless.
        apply_key(&mut state, &mut text, KeyPress::Backspace);
        assert!(text.is_empty());
    }

    #[test]
    fn done_closes_and_length_is_capped() {
        let mut state = KeyboardState::default();
        let mut text = String::new();
        for _ in 0..200 {
            assert!(!apply_key(&mut state, &mut text, KeyPress::Char('x')));
        }
        assert_eq!(text.chars().count(), 60);
        assert!(apply_key(&mut state, &mut text, KeyPress::Done));
        assert_eq!(text.chars().count(), 60, "Done does not change the text");
    }

    #[test]
    fn switching_to_symbols_clears_a_pending_shift() {
        let mut state = KeyboardState::default();
        let mut text = String::new();
        type_all(
            &mut state,
            &mut text,
            &[
                KeyPress::Shift,
                KeyPress::ToggleSymbols,
                KeyPress::Char('7'),
            ],
        );
        assert!(state.symbols);
        assert_eq!(text, "7");
    }
}
