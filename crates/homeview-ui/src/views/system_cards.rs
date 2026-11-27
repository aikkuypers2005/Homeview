//! Cards for Wi-Fi, power and software updates: typing a network's password, a network's
//! details, the QR codes for setting Wi-Fi up from a phone, "Restart?", and "A new version
//! is ready".

use homeview_i18n::{tr, trf};
use homeview_system::power::PowerAction;
use homeview_system::wifi::{self, SHORTEST_PASSWORD};
use iced::widget::{column, container, image, mouse_area, row, text, text_input, Space};
use iced::{Alignment, Background, Border, Color, Element, Length};

use crate::app::{Message, SystemMessage, SystemUi};
use crate::theme::{self, space, type_scale, UiAccessSettings};
use crate::views::keyboard::{masked, KeyboardTarget};
use crate::views::modal_sheet_frame;
use crate::views::sonos_modal::{Capsule, CapsuleLook};
use crate::widgets::spinner::spinner;

const CARD_WIDTH: f32 = 620.0;
const BUTTON_HEIGHT: f32 = 54.0;
/// Side of a QR code on the phone card.
const QR_SIDE: f32 = 300.0;

fn title<'a>(words: impl Into<String>, access: UiAccessSettings) -> Element<'a, Message> {
    text(words.into())
        .size(access.px(type_scale::TITLE - 4.0))
        .font(theme::FONT_BOLD)
        .color(theme::TEXT_PRIMARY)
        .width(Length::Fill)
        .align_x(Alignment::Center)
        .into()
}

fn words<'a>(
    body: impl Into<String>,
    color: Color,
    access: UiAccessSettings,
) -> Element<'a, Message> {
    text(body.into())
        .size(access.px(type_scale::BODY))
        .color(color)
        .width(Length::Fill)
        .align_x(Alignment::Center)
        .into()
}

/// One of the buttons along the bottom of a card. `on_press` absent greys it out.
fn button<'a>(
    label: &'a str,
    look: CapsuleLook,
    on_press: Option<Message>,
    access: UiAccessSettings,
) -> Element<'a, Message> {
    Capsule {
        look,
        width: Length::Fill,
        height: BUTTON_HEIGHT,
        ..Capsule::new(label)
    }
    .view(on_press, access)
}

fn system(message: SystemMessage) -> Message {
    Message::System(message)
}

/// A field for typing into. With the on-screen keyboard it is a tap target that raises the
/// keyboard and shows `shown`; with a real keyboard it is an ordinary field.
fn field<'a>(
    placeholder: &str,
    value: &str,
    shown: String,
    target: KeyboardTarget,
    secret: bool,
    on_input: fn(String) -> Message,
    access: UiAccessSettings,
) -> Element<'a, Message> {
    let size = access.px(type_scale::BODY + 2.0);
    if access.keyboard.enabled {
        let typing = access.keyboard.is_typing_into(target);
        let shown = if typing { format!("{shown}|") } else { shown };
        mouse_area(
            text_input(placeholder, &shown)
                .padding([14.0, 16.0])
                .size(size)
                .style(theme::settings_search_input),
        )
        .on_press(Message::OpenKeyboard(target))
        .into()
    } else {
        text_input(placeholder, value)
            .on_input(on_input)
            .secure(secret)
            .padding([14.0, 16.0])
            .size(size)
            .style(theme::settings_search_input)
            .into()
    }
}

/// Typing the password of a network, or the name and password of one that hides its name.
pub fn wifi_password<'a>(sys: &'a SystemUi, access: UiAccessSettings) -> Element<'a, Message> {
    let entry = &sys.entry;
    let joining = sys.joining.is_some();
    let heading = match &entry.network {
        Some(name) => trf!("Enter the password for \u{201c}{name}\u{201d}", name = name),
        None => tr("Other Network").to_string(),
    };

    let mut body = column![title(heading, access)].spacing(space::L);
    if entry.network.is_none() {
        body = body.push(field(
            tr("Network Name"),
            &entry.name,
            entry.name.clone(),
            KeyboardTarget::WifiName,
            false,
            |name| system(SystemMessage::WifiNameTyped(name)),
            access,
        ));
    }
    body = body.push(
        row![
            container(field(
                tr("Password"),
                &entry.password,
                masked(&entry.password, entry.shown, entry.reveal_last()),
                KeyboardTarget::WifiPassword,
                !entry.shown,
                |password| system(SystemMessage::WifiPasswordTyped(password)),
                access,
            ))
            .width(Length::Fill),
            Capsule {
                height: BUTTON_HEIGHT - 4.0,
                ..Capsule::new(if entry.shown { tr("Hide") } else { tr("Show") })
            }
            .view(Some(system(SystemMessage::WifiTogglePasswordShown)), access),
        ]
        .spacing(space::M)
        .align_y(Alignment::Center),
    );

    if joining {
        body = body.push(
            row![
                spinner(22.0, theme::TEXT_SECONDARY, !access.reduce_motion),
                text(tr("Joining\u{2026}"))
                    .size(access.px(type_scale::BODY))
                    .color(theme::TEXT_SECONDARY),
            ]
            .spacing(space::M)
            .align_y(Alignment::Center),
        );
    } else if let Some(problem) = &sys.wifi_problem {
        body = body.push(words(problem.clone(), theme::SYSTEM_ORANGE, access));
    }

    // A protected network's password has at least eight characters; an empty one is allowed
    // only for a hidden network, which may be open.
    let typed = entry.password.chars().count();
    let named = entry.network.is_some() || !entry.name.trim().is_empty();
    let ready = named
        && !joining
        && (typed >= SHORTEST_PASSWORD || (typed == 0 && entry.network.is_none()));
    body = body.push(
        row![
            button(
                tr("Cancel"),
                CapsuleLook::Quiet,
                Some(Message::CloseModal),
                access
            ),
            button(
                tr("Join"),
                CapsuleLook::Primary(theme::SYSTEM_BLUE),
                ready.then(|| system(SystemMessage::WifiJoin)),
                access,
            ),
        ]
        .spacing(space::M),
    );
    modal_sheet_frame(body.into(), CARD_WIDTH + 80.0, access)
}

fn fact<'a>(label: &'a str, value: String, access: UiAccessSettings) -> Element<'a, Message> {
    row![
        text(label)
            .size(access.px(type_scale::BODY))
            .color(theme::TEXT_PRIMARY)
            .width(Length::Fill),
        text(value)
            .size(access.px(type_scale::BODY))
            .color(theme::IOS_GRAY),
    ]
    .padding([space::M, 0.0])
    .into()
}

/// What is known about the connected network, and the button to forget it.
pub fn wifi_details<'a>(
    sys: &'a SystemUi,
    name: &'a str,
    access: UiAccessSettings,
) -> Element<'a, Message> {
    let network = sys
        .wifi
        .networks
        .iter()
        .find(|network| network.name == name);
    let strength = match network.map(|network| wifi::bars(network.signal)) {
        Some(3) => tr("Strong"),
        Some(2) => tr("Good"),
        Some(_) => tr("Weak"),
        None => tr("Out of range"),
    };
    let mut facts = column![fact(tr("Signal"), strength.to_string(), access)];
    if let Some(network) = network {
        facts = facts.push(fact(
            tr("Security"),
            if network.secured {
                tr("Password")
            } else {
                tr("None")
            }
            .to_string(),
            access,
        ));
    }
    if let Some(address) = &sys.wifi.address {
        facts = facts.push(fact(tr("Address"), address.clone(), access));
    }

    let mut body = column![title(name, access), facts].spacing(space::L);
    if sys.wifi.manageable {
        body = body.push(button(
            tr("Forget This Network"),
            CapsuleLook::Primary(theme::SYSTEM_RED),
            Some(system(SystemMessage::WifiForget(name.to_string()))),
            access,
        ));
    }
    body = body.push(button(
        tr("Done"),
        CapsuleLook::Quiet,
        Some(Message::CloseModal),
        access,
    ));
    modal_sheet_frame(body.into(), CARD_WIDTH - 80.0, access)
}

/// A QR code on white, with what it is for above and what to type instead below.
fn qr_step<'a>(
    heading: String,
    code: Option<&'a image::Handle>,
    typed_instead: String,
    access: UiAccessSettings,
) -> Element<'a, Message> {
    let picture: Element<'a, Message> = match code {
        Some(code) => image(code.clone())
            .width(Length::Fixed(QR_SIDE - 28.0))
            .height(Length::Fixed(QR_SIDE - 28.0))
            .into(),
        None => container(spinner(
            36.0,
            Color::from_rgb(0.4, 0.4, 0.42),
            !access.reduce_motion,
        ))
        .center(Length::Fixed(QR_SIDE - 28.0))
        .into(),
    };
    column![
        text(heading)
            .size(access.px(type_scale::HEADLINE - 2.0))
            .font(theme::FONT_SEMIBOLD)
            .color(theme::TEXT_PRIMARY),
        container(picture)
            .padding(14)
            .style(|_theme| container::Style {
                background: Some(Background::Color(Color::WHITE)),
                border: Border {
                    radius: 18.0.into(),
                    ..Border::default()
                },
                ..container::Style::default()
            }),
        text(typed_instead)
            .size(access.px(type_scale::FOOTNOTE))
            .color(theme::TEXT_SECONDARY),
    ]
    .spacing(space::M)
    .align_x(Alignment::Center)
    .into()
}

/// The QR codes for giving the display its network from a phone. With no network at all
/// there are two: one to join the display's own setup network, one to open the page.
pub fn wifi_phone<'a>(sys: &'a SystemUi, access: UiAccessSettings) -> Element<'a, Message> {
    let page = qr_step(
        if sys.setup_network.is_some() {
            tr("2  Then open the page").to_string()
        } else {
            tr("Scan to open the page").to_string()
        },
        sys.page_qr.as_ref(),
        // The whole address, code and all, for a phone whose camera will not read it.
        sys.page_address
            .clone()
            .unwrap_or_else(|| tr("Opening the page\u{2026}").to_string()),
        access,
    );
    let (codes, width, explanation): (Element<'a, Message>, f32, &str) = match &sys.setup_network {
        Some(network) => (
            row![
                qr_step(
                    trf!("1  Join \u{201c}{name}\u{201d}", name = network.name),
                    sys.join_qr.as_ref(),
                    trf!("Password {password}", password = network.password.expose()),
                    access,
                ),
                Space::with_width(Length::Fixed(space::XXL)),
                page,
            ]
            .into(),
            820.0,
            tr(
                "The display has opened a small network of its own for a few minutes. Point your \
                phone's camera at the first code to join it, then at the second.",
            ),
        ),
        None => (
            page,
            CARD_WIDTH,
            tr(
                "Point your phone's camera at the code. Your phone must be on the same network as \
                the display.",
            ),
        ),
    };

    let mut body = column![
        title(tr("Set Up from Your Phone"), access),
        words(explanation, theme::TEXT_SECONDARY, access),
        container(codes).center_x(Length::Fill),
    ]
    .spacing(space::L);
    if let Some(name) = &sys.joining {
        body = body.push(
            container(
                row![
                    spinner(22.0, theme::TEXT_SECONDARY, !access.reduce_motion),
                    text(trf!("Joining \u{201c}{name}\u{201d}\u{2026}", name = name))
                        .size(access.px(type_scale::BODY))
                        .color(theme::TEXT_SECONDARY),
                ]
                .spacing(space::M)
                .align_y(Alignment::Center),
            )
            .center_x(Length::Fill),
        );
    } else if let Some(problem) = &sys.wifi_problem {
        body = body.push(words(problem.clone(), theme::SYSTEM_ORANGE, access));
    }
    body = body.push(button(
        tr("Done"),
        CapsuleLook::Quiet,
        Some(Message::CloseModal),
        access,
    ));
    modal_sheet_frame(body.into(), width, access)
}

/// "Restart?" or "Shut Down?", asked before either is done.
pub fn confirm_power<'a>(action: PowerAction, access: UiAccessSettings) -> Element<'a, Message> {
    // Each sentence fits on a line of its own, so each is centred.
    let (heading, explanation, confirm): (_, Vec<&str>, _) = match action {
        PowerAction::Restart => (
            tr("Restart the Display?"),
            vec![tr(
                "The screen goes dark for about a minute,\nthen comes back by itself.",
            )],
            tr("Restart"),
        ),
        PowerAction::ShutDown => (
            tr("Shut Down the Display?"),
            vec![
                tr("The display switches off."),
                tr("To start it again, unplug it and plug it back in."),
            ],
            tr("Shut Down"),
        ),
    };
    let explanation = column(
        explanation
            .into_iter()
            .map(|line| words(line, theme::TEXT_SECONDARY, access)),
    )
    .spacing(space::XS);
    let body = column![
        title(heading, access),
        explanation,
        row![
            button(
                tr("Cancel"),
                CapsuleLook::Quiet,
                Some(Message::CloseModal),
                access
            ),
            button(
                confirm,
                CapsuleLook::Primary(theme::SYSTEM_RED),
                Some(system(SystemMessage::ConfirmPower(action))),
                access,
            ),
        ]
        .spacing(space::M),
    ]
    .spacing(space::L);
    modal_sheet_frame(body.into(), CARD_WIDTH - 60.0, access)
}

/// "Erase This Display?", asked before Erase All Content and Settings.
pub fn confirm_erase<'a>(access: UiAccessSettings) -> Element<'a, Message> {
    let body = column![
        title(tr("Erase This Display?"), access),
        crate::views::setup::centred::centred(
            tr("Every device is signed out and every setting goes back to how it was when the display was new. The Wi-Fi network is kept. Setup then starts again."),
            access.px(type_scale::BODY),
            theme::FONT_REGULAR,
            theme::TEXT_SECONDARY,
        ),
        row![
            button(
                tr("Cancel"),
                CapsuleLook::Quiet,
                Some(Message::CloseModal),
                access
            ),
            button(
                tr("Erase"),
                CapsuleLook::Primary(theme::SYSTEM_RED),
                Some(Message::EraseAllContent),
                access,
            ),
        ]
        .spacing(space::M),
    ]
    .spacing(space::L);
    modal_sheet_frame(body.into(), CARD_WIDTH - 60.0, access)
}

/// "A new version is ready": asked once for each new Stable version.
pub fn update_prompt<'a>(
    sys: &'a SystemUi,
    access: UiAccessSettings,
) -> Option<Element<'a, Message>> {
    let release = sys.updates.offers.stable.as_ref()?;
    let version = release.version.to_string();
    // The first lines of the notes are enough here; the rest is in Settings.
    let notes: String = release.notes.lines().take(3).collect::<Vec<_>>().join("\n");
    let later = if sys.automatic.enabled() {
        tr("Later installs it by itself in the night, once a day has passed.")
    } else {
        tr("Later leaves it waiting in Settings.")
    };

    let mut body = column![
        container(crate::widgets::logo::logo(84.0)).center_x(Length::Fill),
        title(
            trf!("Homeview {version} Is Ready", version = version),
            access
        ),
    ]
    .spacing(space::L);
    if !notes.is_empty() {
        body = body.push(words(notes, theme::TEXT_PRIMARY, access));
    }
    body = body.push(words(later, theme::TEXT_SECONDARY, access));
    body = body.push(
        row![
            button(
                tr("Later"),
                CapsuleLook::Quiet,
                Some(system(SystemMessage::UpdateLater)),
                access
            ),
            button(
                if sys.updates.can_install {
                    tr("Update Now")
                } else {
                    tr("Details")
                },
                CapsuleLook::Primary(theme::SYSTEM_BLUE),
                Some(if sys.updates.can_install {
                    system(SystemMessage::Install(version))
                } else {
                    Message::OpenSettingsPane(
                        crate::views::settings_screen::SettingsPane::SoftwareUpdate,
                    )
                }),
                access,
            ),
        ]
        .spacing(space::M),
    );
    Some(modal_sheet_frame(body.into(), CARD_WIDTH, access))
}
