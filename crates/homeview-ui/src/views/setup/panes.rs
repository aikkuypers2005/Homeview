//! The nine steps after Hello, one device family's own setup, and the question asked before
//! going on without Wi-Fi. The wording follows Apple's setup: a title that says what the step
//! is, one sentence that says why, and buttons that say what happens.

use homeview_core::accounts::{IntegrationApp, TempUnit, TextSize};
use homeview_core::setup::{LinkStatus, SetupState};
use homeview_i18n::{tr, trf, trn};
use iced::widget::canvas::{self, Canvas, Geometry, Path, Stroke};
use iced::widget::{button, column, container, row, text, Space};
use iced::{
    alignment, mouse, Alignment, Background, Border, Color, Element, Length, Point, Rectangle,
    Renderer, Theme,
};

use super::centred::centred;
use super::scaffold::{self, Step};
use super::Context;
use crate::app::{Message, Room, SetupMessage, SetupStep, SystemMessage, TimeZone};
use crate::theme::{self, space, type_scale, UiAccessSettings};
use crate::views::keyboard::KeyboardTarget;
use crate::views::settings_screen::rows::{
    action_row, activity, capsule_button, choice_row, framed, group, nav_row, note_row, row_label,
    row_value, section, toggle_row, value_row, ButtonRole, GroupRow,
};
use crate::views::settings_screen::{app_pane, app_visuals, wifi_pane};
use crate::widgets::glyphs::{glyph, Glyph};
use crate::widgets::icon::{app_squircle_badge, IconKind};

/// The device families, in the order "Add Your Devices" lists them: lights first, then
/// speakers and music, then cameras.
const DEVICE_ORDER: [IntegrationApp; 5] = [
    IntegrationApp::PhilipsHue,
    IntegrationApp::Wiz,
    IntegrationApp::Sonos,
    IntegrationApp::Spotify,
    IntegrationApp::Eufy,
];

fn setup(message: SetupMessage) -> Message {
    Message::Setup(message)
}

/// The title of each step, as it is drawn.
pub fn title(step: SetupStep) -> &'static str {
    match step {
        SetupStep::Hello => "hello",
        SetupStep::Language => tr("Select Your Language"),
        SetupStep::Appearance => tr("Appearance"),
        SetupStep::Wifi => tr("Choose a Wi-Fi Network"),
        SetupStep::Privacy => tr("Data & Privacy"),
        SetupStep::Location => tr("Where Is This Display?"),
        SetupStep::Name => tr("Name This Display"),
        SetupStep::Updates => tr("Keep Your Display Up to Date"),
        SetupStep::Devices => tr("Add Your Devices"),
        SetupStep::Welcome => tr("Welcome to Homeview"),
    }
}

/// One of the steps after Hello.
pub fn step(step: SetupStep, ctx: Context<'_>) -> Element<'_, Message> {
    let access = ctx.settings.access;
    let page = match step {
        SetupStep::Hello | SetupStep::Language => language(access),
        SetupStep::Appearance => appearance(ctx),
        SetupStep::Wifi => wifi(ctx),
        SetupStep::Privacy => privacy(access),
        SetupStep::Location => location(ctx),
        SetupStep::Name => name(ctx),
        SetupStep::Updates => updates(ctx),
        SetupStep::Devices => devices(ctx),
        SetupStep::Welcome => welcome(ctx),
    };
    scaffold::screen(page, access)
}

fn continue_button(on_press: Option<Message>) -> (&'static str, Option<Message>) {
    (tr("Continue"), on_press)
}

fn language<'a>(access: UiAccessSettings) -> Step<'a> {
    // Each language under its own name, so it can be found by someone who reads no other.
    let rows = homeview_i18n::languages()
        .iter()
        .map(|language| {
            nav_row(
                language.name,
                "",
                setup(SetupMessage::ChooseLanguage(language.code)),
                access,
            )
        })
        .collect();
    let mut page = Step::new(title(SetupStep::Language)).body(group(rows, access));
    page.back = true;
    page
}

fn appearance(ctx: Context<'_>) -> Step<'_> {
    let access = ctx.settings.access;
    let chosen = access.text_size;
    let tiles = [
        (TextSize::Default, tr("Default")),
        (TextSize::Medium, tr("Medium")),
        (TextSize::Large, tr("Large")),
    ]
    .into_iter()
    .fold(row![].spacing(space::L), |tiles, (size, label)| {
        tiles.push(size_tile(size, label, size == chosen, access))
    });
    let (label, on_press) = continue_button(Some(setup(SetupMessage::Continue)));
    Step::new(title(SetupStep::Appearance))
        .symbol(
            text("Aa")
                .size(scaffold::SYMBOL_SIZE)
                .font(theme::FONT_BOLD)
                .color(theme::SYSTEM_BLUE),
        )
        .sentence(tr(
            "Choose how large text should be. You can change this later in Settings.",
        ))
        .body(container(tiles).center_x(Length::Fill))
        .primary(label, on_press)
}

/// One text size: a small picture of a Home Screen tile drawn at that size, its name, and a
/// round mark that is filled when it is the one chosen.
fn size_tile<'a>(
    size: TextSize,
    label: &'static str,
    chosen: bool,
    access: UiAccessSettings,
) -> Element<'a, Message> {
    let scaled = |base: f32| (base * size.scale()).round();
    let preview = container(
        column![
            text("14:10")
                .size(scaled(34.0))
                .font(theme::FONT_LIGHT)
                .color(theme::TEXT_PRIMARY),
            text(tr("Living Room"))
                .size(scaled(type_scale::BODY))
                .font(theme::FONT_SEMIBOLD)
                .color(theme::TEXT_PRIMARY),
            text(tr("3 lights on"))
                .size(scaled(type_scale::FOOTNOTE))
                .color(theme::IOS_GRAY),
        ]
        .spacing(space::XS),
    )
    .padding(space::L)
    .width(Length::Fixed(176.0))
    .height(Length::Fixed(150.0))
    .style(move |_theme: &Theme| container::Style {
        background: Some(Background::Color(theme::SURFACE_ELEVATED)),
        border: Border {
            color: if chosen {
                theme::SYSTEM_BLUE
            } else {
                Color::from_rgba(1.0, 1.0, 1.0, 0.10)
            },
            width: if chosen { 3.0 } else { 1.0 },
            radius: 18.0.into(),
        },
        ..container::Style::default()
    });
    let mark: Element<'a, Message> = if chosen {
        container(glyph(Glyph::Tick, 14.0, Color::WHITE))
            .width(Length::Fixed(26.0))
            .height(Length::Fixed(26.0))
            .center_x(Length::Fixed(26.0))
            .center_y(Length::Fixed(26.0))
            .style(|_theme: &Theme| container::Style {
                background: Some(Background::Color(theme::SYSTEM_BLUE)),
                border: Border {
                    radius: 13.0.into(),
                    ..Border::default()
                },
                ..container::Style::default()
            })
            .into()
    } else {
        container(Space::new(Length::Fixed(22.0), Length::Fixed(22.0)))
            .padding(0)
            .style(|_theme: &Theme| container::Style {
                border: Border {
                    color: Color::from_rgb(0.40, 0.40, 0.43),
                    width: 2.0,
                    radius: 13.0.into(),
                },
                ..container::Style::default()
            })
            .into()
    };
    button(
        column![
            preview,
            text(label)
                .size(access.px(type_scale::BODY))
                .color(theme::TEXT_PRIMARY),
            container(mark)
                .height(Length::Fixed(26.0))
                .center_y(Length::Fixed(26.0)),
        ]
        .spacing(space::M)
        .align_x(Alignment::Center),
    )
    .padding(0)
    .style(|_theme: &Theme, _status| button::Style::default())
    .on_press(setup(SetupMessage::ChooseTextSize(size)))
    .into()
}

fn wifi(ctx: Context<'_>) -> Step<'_> {
    let access = ctx.settings.access;
    let sys = ctx.settings.system;
    let wifi = &sys.wifi;
    let mut sections: Vec<Element<'_, Message>> = Vec::new();

    if !wifi.manageable {
        // A computer other than the Raspberry Pi: it is shown, not changed.
        let mut rows = vec![note_row(
            None,
            tr("Wi-Fi is set up in this computer's own settings. On the Raspberry Pi, this is where you choose the network."),
            access,
        )];
        rows.push(value_row(
            tr("Connected to"),
            match wifi.connected() {
                Some(network) => network.name.clone(),
                None if ctx.online => tr("A network").to_string(),
                None => tr("Not Connected").to_string(),
            },
            access,
        ));
        sections.push(group(rows, access));
    } else {
        if let Some(problem) = &sys.wifi_problem {
            sections.push(group(
                vec![note_row(
                    Some(tr("That Did Not Work")),
                    problem.clone(),
                    access,
                )],
                access,
            ));
        }
        let joining = |network: &homeview_system::wifi::Network| {
            sys.joining.as_deref() == Some(&network.name)
        };
        if let Some(network) = wifi.connected() {
            sections.push(group(
                vec![wifi_pane::network_row(network, false, ctx.settings)],
                access,
            ));
        }
        let mut others: Vec<GroupRow<'_>> = wifi
            .networks
            .iter()
            .filter(|network| !network.in_use)
            .map(|network| wifi_pane::network_row(network, joining(network), ctx.settings))
            .collect();
        if wifi.networks.is_empty() {
            others.push(GroupRow::Plain(framed(
                row![
                    activity(18.0, theme::IOS_GRAY, access),
                    text(tr("Looking for networks…"))
                        .size(access.px(type_scale::BODY))
                        .color(theme::IOS_GRAY),
                ]
                .spacing(space::M)
                .align_y(Alignment::Center),
            )));
        }
        others.push(action_row(
            tr("Other…"),
            theme::SYSTEM_BLUE,
            Some(Message::System(SystemMessage::WifiOther)),
            access,
        ));
        sections.push(section(
            Some(tr("Networks")),
            group(others, access),
            None,
            access,
        ));
        sections.push(group(
            vec![nav_row(
                tr("Set Up from Your Phone"),
                "",
                Message::System(SystemMessage::WifiPhoneSetup),
                access,
            )],
            access,
        ));
    }

    let (label, on_press) = continue_button(ctx.online.then(|| setup(SetupMessage::Continue)));
    let mut page = Step::new(title(SetupStep::Wifi))
        .symbol(scaffold::symbol(IconKind::Wifi))
        .sentence(tr(
            "Homeview uses it for the weather, your devices and updates.",
        ))
        .body(column(sections).spacing(space::XL))
        .primary(label, on_press);
    if !ctx.online {
        page = page.secondary(
            tr("Continue Without Wi-Fi"),
            setup(SetupMessage::AskSkipWifi),
        );
    }
    page
}

/// "Continue Without Wi-Fi?", asked before going on without a network.
pub fn skip_wifi_card<'a>(access: UiAccessSettings) -> Element<'a, Message> {
    let body = column![
        centred(
            tr("Continue Without Wi-Fi?"),
            access.px(type_scale::HEADLINE + 2.0),
            theme::FONT_BOLD,
            theme::TEXT_PRIMARY,
        ),
        centred(
            tr("Without a network, Homeview cannot show the weather, reach your lights and speakers or look for updates. You can choose a network later in Settings."),
            access.px(type_scale::BODY),
            theme::FONT_REGULAR,
            theme::TEXT_SECONDARY,
        ),
        row![
            capsule_button(
                tr("Choose a Network"),
                ButtonRole::Secondary,
                Message::CloseModal,
                access
            ),
            capsule_button(
                tr("Continue Without Wi-Fi"),
                ButtonRole::Primary,
                setup(SetupMessage::SkipWifi),
                access,
            ),
        ]
        .spacing(space::M),
    ]
    .spacing(space::L)
    .align_x(Alignment::Center);
    crate::views::modal_sheet_frame(body.into(), 560.0, access)
}

fn privacy<'a>(access: UiAccessSettings) -> Step<'a> {
    let talks_to = group(
        vec![
            value_row(tr("Your devices"), tr("On your own network"), access),
            value_row("Open-Meteo", tr("The weather for your city"), access),
            value_row("GitHub", tr("New versions of Homeview"), access),
        ],
        access,
    );
    let (label, on_press) = continue_button(Some(setup(SetupMessage::Continue)));
    Step::new(title(SetupStep::Privacy))
        .symbol(
            Canvas::new(Shield)
                .width(Length::Fixed(scaffold::SYMBOL_SIZE))
                .height(Length::Fixed(scaffold::SYMBOL_SIZE)),
        )
        .sentence(tr(
            "What Homeview knows about your home stays on this display. It talks to your own devices, to Open-Meteo for the weather and to GitHub to look for updates. There is no account, and nothing is collected.",
        ))
        .body(section(
            Some(tr("What Homeview Talks To")),
            talks_to,
            None,
            access,
        ))
        .primary(label, on_press)
}

fn city_typed(query: String) -> Message {
    setup(SetupMessage::CitySearch(query))
}

fn location(ctx: Context<'_>) -> Step<'_> {
    let access = ctx.settings.access;
    let prefs = ctx.settings.prefs;
    let field = crate::views::search_field(
        tr("Search for a city"),
        ctx.city_query,
        KeyboardTarget::SetupCity,
        access.keyboard,
        city_typed,
        access.px(type_scale::BODY + 1.0),
        [space::M, space::L],
        Length::Fill,
        theme::settings_search_input,
    );
    let mut parts = column![field].spacing(space::XL).width(Length::Fill);

    if !ctx.city_query.trim().is_empty() {
        let rows: Vec<GroupRow<'_>> = if ctx.city_results.is_empty() {
            vec![GroupRow::Plain(framed(
                text(if ctx.city_searching {
                    tr("Searching…")
                } else {
                    tr("No results")
                })
                .size(access.px(type_scale::BODY))
                .color(theme::IOS_GRAY),
            ))]
        } else {
            ctx.city_results
                .iter()
                .map(|city| {
                    GroupRow::Tappable(
                        framed(
                            row![
                                row_label(city.name.clone(), access),
                                row_value(city.region_or_country.clone(), theme::IOS_GRAY, access),
                            ]
                            .spacing(space::L),
                        ),
                        setup(SetupMessage::ChooseCity(city.clone())),
                    )
                })
                .collect()
        };
        parts = parts.push(group(rows, access));
    } else if let Some(city) = &ctx.setup.city {
        let mut rows = vec![value_row(
            city.name.clone(),
            city.region_or_country.clone(),
            access,
        )];
        if ctx.time_zone_here {
            if let Some(zone) = &city.time_zone {
                rows.push(time_zone_row(zone, ctx.setup.time_zone.as_ref(), access));
            }
        }
        let celsius = prefs.temp_unit == TempUnit::Celsius;
        rows.push(choice_row(
            Some(tr("Temperature")),
            vec![
                ("°C", celsius, Message::SetTempUnit(TempUnit::Celsius)),
                ("°F", !celsius, Message::SetTempUnit(TempUnit::Fahrenheit)),
            ],
            access,
        ));
        let toggle_clock = |wanted: bool| {
            if prefs.use_24h_time == wanted {
                Message::NoOp
            } else {
                Message::ToggleUse24hTime
            }
        };
        rows.push(choice_row(
            Some(tr("Clock")),
            vec![
                (tr("24-Hour"), prefs.use_24h_time, toggle_clock(true)),
                (tr("12-Hour"), !prefs.use_24h_time, toggle_clock(false)),
            ],
            access,
        ));
        parts = parts.push(group(rows, access));
    }

    let sentence = if ctx.time_zone_here {
        tr("Homeview uses your city for the weather, the time zone and how temperatures are shown.")
    } else {
        tr("Homeview uses your city for the weather and how temperatures are shown.")
    };
    let (label, on_press) = continue_button(
        ctx.setup
            .city
            .is_some()
            .then(|| setup(SetupMessage::Continue)),
    );
    Step::new(title(SetupStep::Location))
        .symbol(scaffold::symbol(IconKind::LocationArrow))
        .sentence(sentence)
        .body(parts)
        .primary(label, on_press)
        .secondary(tr("Set Up Later in Settings"), setup(SetupMessage::Later))
}

/// The city's time zone, and whether the display has taken it on yet.
fn time_zone_row<'a>(
    zone: &str,
    state: Option<&TimeZone>,
    access: UiAccessSettings,
) -> GroupRow<'a> {
    let mark: Element<'a, Message> = match state {
        Some(TimeZone::Setting(_)) => activity(16.0, theme::IOS_GRAY, access),
        Some(TimeZone::Set(_)) => glyph(Glyph::Tick, 16.0, theme::SYSTEM_GREEN),
        _ => Space::new(Length::Shrink, Length::Shrink).into(),
    };
    let readable = zone.replace('_', " ");
    let label = column![row![
        row_label(tr("Time Zone"), access),
        row_value(readable, theme::IOS_GRAY, access),
        mark,
    ]
    .spacing(space::M)
    .align_y(Alignment::Center)];
    let label = match state {
        Some(TimeZone::Failed(reason)) => label.push(
            text(reason.clone())
                .size(access.px(type_scale::FOOTNOTE))
                .color(theme::SYSTEM_ORANGE),
        ),
        _ => label,
    };
    GroupRow::Plain(framed(label.spacing(space::XS)))
}

fn room_typed(name: String) -> Message {
    setup(SetupMessage::RoomTyped(name))
}

fn name(ctx: Context<'_>) -> Step<'_> {
    let access = ctx.settings.access;
    let chosen = ctx.setup.room;
    let rows = Room::ALL
        .into_iter()
        .map(|room| {
            let tick: Element<'_, Message> = if chosen == Some(room) {
                glyph(Glyph::Tick, 18.0, theme::SYSTEM_BLUE)
            } else {
                Space::with_width(Length::Fixed(18.0)).into()
            };
            GroupRow::Tappable(
                framed(
                    row![row_label(room.name(), access).width(Length::Fill), tick]
                        .spacing(space::M)
                        .align_y(Alignment::Center),
                ),
                setup(SetupMessage::ChooseRoom(room)),
            )
        })
        .collect();
    let mut parts = column![group(rows, access)]
        .spacing(space::L)
        .width(Length::Fill);
    if chosen == Some(Room::Other) {
        parts = parts.push(crate::views::search_field(
            tr("Room Name"),
            &ctx.setup.typed_room,
            KeyboardTarget::SetupRoom,
            access.keyboard,
            room_typed,
            access.px(type_scale::BODY + 1.0),
            [space::M, space::L],
            Length::Fill,
            theme::settings_search_input,
        ));
    }
    if ctx.setup.has_room() {
        parts = parts.push(
            text(trf!(
                "This display will be called {name}.",
                name = ctx.settings.prefs.device_name
            ))
            .size(access.px(type_scale::FOOTNOTE))
            .color(theme::IOS_GRAY)
            .width(Length::Fill)
            .align_x(alignment::Horizontal::Center),
        );
    }
    let (label, on_press) =
        continue_button(ctx.setup.has_room().then(|| setup(SetupMessage::Continue)));
    Step::new(title(SetupStep::Name))
        .symbol(scaffold::symbol(IconKind::Tv))
        .sentence(tr("Choose the room it is in."))
        .body(parts)
        .primary(label, on_press)
}

fn updates(ctx: Context<'_>) -> Step<'_> {
    let access = ctx.settings.access;
    let on = ctx.settings.system.automatic.enabled();
    let (label, on_press) = continue_button(Some(setup(SetupMessage::Continue)));
    Step::new(title(SetupStep::Updates))
        .symbol(scaffold::symbol(IconKind::Gear))
        .sentence(tr(
            "Homeview tells you when a new version is ready. It can also install new versions by itself at night. That is off unless you switch it on.",
        ))
        .body(group(
            vec![toggle_row(
                tr("Automatic Updates"),
                None,
                on,
                Message::System(SystemMessage::SetAutomaticUpdates(!on)),
                access,
            )],
            access,
        ))
        .primary(label, on_press)
}

/// What a device family's row says about it.
fn device_status(app: IntegrationApp, ctx: Context<'_>) -> (String, bool, bool) {
    let connected = ctx.settings.accounts.is_connected(app)
        && !matches!(ctx.settings.snapshot.link(app), LinkStatus::NotSetUp);
    if connected {
        return (tr("Connected").to_string(), false, true);
    }
    match ctx.settings.setup.get(&app) {
        Some(SetupState::Searching) => (tr("Searching…").to_string(), true, false),
        Some(SetupState::Found(found)) => {
            let n = found.len();
            let words = match app {
                IntegrationApp::PhilipsHue => trn!(n, "{n} bridge found", "{n} bridges found"),
                IntegrationApp::Sonos => trn!(n, "{n} speaker found", "{n} speakers found"),
                IntegrationApp::Wiz => trn!(n, "{n} light found", "{n} lights found"),
                IntegrationApp::Spotify | IntegrationApp::Eufy => {
                    trn!(n, "{n} device found", "{n} devices found")
                }
            };
            (words, false, false)
        }
        Some(SetupState::NothingFound) => (tr("Nothing found").to_string(), false, false),
        Some(SetupState::WaitingForLinkButton { .. }) => (
            tr("Press the button on the bridge").to_string(),
            false,
            false,
        ),
        Some(SetupState::Connecting(_)) => (tr("Connecting…").to_string(), true, false),
        Some(SetupState::Failed(_)) => (tr("Did not work").to_string(), false, false),
        Some(SetupState::Idle) | None => (tr("Not Set Up").to_string(), false, false),
    }
}

fn devices(ctx: Context<'_>) -> Step<'_> {
    let access = ctx.settings.access;
    let rows = DEVICE_ORDER
        .into_iter()
        .map(|app| {
            let (glyph_kind, foreground, background) = app_visuals(app);
            let (status, busy, connected) = device_status(app, ctx);
            let mut end = row![].spacing(space::M).align_y(Alignment::Center);
            if busy {
                end = end.push(activity(16.0, theme::IOS_GRAY, access));
            }
            end = end.push(
                text(status)
                    .size(access.px(type_scale::BODY))
                    .color(theme::IOS_GRAY),
            );
            end = end.push(if connected {
                glyph(Glyph::Tick, 18.0, theme::SYSTEM_BLUE)
            } else {
                crate::views::settings_screen::rows::chevron()
            });
            GroupRow::Tappable(
                framed(
                    row![
                        app_squircle_badge(glyph_kind, 36.0, 20.0, foreground, background),
                        row_label(app.title(), access).width(Length::Fill),
                        end,
                    ]
                    .spacing(space::M)
                    .align_y(Alignment::Center),
                ),
                setup(SetupMessage::OpenDevice(app)),
            )
        })
        .collect();
    let (label, on_press) = continue_button(Some(setup(SetupMessage::Continue)));
    Step::new(title(SetupStep::Devices))
        .symbol(scaffold::symbol(IconKind::Lightbulb))
        .sentence(tr(
            "Homeview is looking for lights and speakers on your network. Set up the ones you use now; the rest can wait.",
        ))
        .body(group(rows, access))
        .primary(label, on_press)
        .secondary(tr("Set Up Later in Settings"), setup(SetupMessage::Later))
}

/// One device family's own setup, exactly as Settings shows it, with Back to the list.
pub fn device(app: IntegrationApp, ctx: Context<'_>) -> Element<'_, Message> {
    let access = ctx.settings.access;
    let mut page = Step::new(app.title());
    page.title = None;
    page.width = scaffold::WIDE_COLUMN_WIDTH;
    let page = page
        .body(app_pane::view(app, ctx.settings))
        .primary(tr("Done"), Some(setup(SetupMessage::Back)));
    scaffold::screen(page, access)
}

fn welcome(ctx: Context<'_>) -> Step<'_> {
    let mut page = Step::new(title(SetupStep::Welcome))
        .symbol(crate::widgets::logo::logo(132.0))
        .sentence(trf!(
            "{name} is ready.",
            name = ctx.settings.prefs.device_name
        ))
        .primary(tr("Get Started"), Some(setup(SetupMessage::GetStarted)));
    page.centred = true;
    page
}

/// A shield with a tick in it, for Data & Privacy.
struct Shield;

impl canvas::Program<Message> for Shield {
    type State = crate::widgets::cached::Cached<()>;

    fn draw(
        &self,
        state: &Self::State,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        vec![state.draw(renderer, bounds.size(), (), |frame| {
            let s = bounds.width.min(bounds.height) / 72.0;
            let p = |x: f32, y: f32| Point::new(x * s, y * s);
            let shield = Path::new(|b| {
                b.move_to(p(36.0, 4.0));
                b.bezier_curve_to(p(45.0, 10.0), p(55.0, 12.0), p(64.0, 12.5));
                b.line_to(p(64.0, 34.0));
                b.bezier_curve_to(p(64.0, 51.0), p(52.0, 62.0), p(36.0, 69.0));
                b.bezier_curve_to(p(20.0, 62.0), p(8.0, 51.0), p(8.0, 34.0));
                b.line_to(p(8.0, 12.5));
                b.bezier_curve_to(p(17.0, 12.0), p(27.0, 10.0), p(36.0, 4.0));
                b.close();
            });
            frame.fill(&shield, theme::SYSTEM_BLUE);
            let tick = Path::new(|b| {
                b.move_to(p(24.0, 36.0));
                b.line_to(p(32.5, 44.5));
                b.line_to(p(49.0, 27.0));
            });
            frame.stroke(
                &tick,
                Stroke::default()
                    .with_color(Color::BLACK)
                    .with_width(5.5 * s)
                    .with_line_cap(canvas::LineCap::Round)
                    .with_line_join(canvas::LineJoin::Round),
            );
        })]
    }
}
