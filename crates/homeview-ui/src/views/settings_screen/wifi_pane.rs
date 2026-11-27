//! The Wi-Fi pane: the switch, the connected network, the networks in range, and setting up
//! from a phone.

use homeview_i18n::tr;
use homeview_system::wifi::{bars, Network};
use iced::widget::{row, text, Space};
use iced::{Alignment, Element, Length};

use super::rows::{
    action_row, activity, framed, group, nav_row, note_row, row_label, section, toggle_row,
    value_row, GroupRow,
};
use super::system_panes::{has_network, pane};
use super::Context;
use crate::app::{Message, SystemMessage};
use crate::theme::{self, space, type_scale};
use crate::widgets::glyphs::{glyph, Glyph};

/// One network: a tick if it is the connected one, its name, a spinner while it is being
/// joined, a padlock if it needs a password, its signal, and (connected) the "more" mark.
pub(crate) fn network_row<'a>(network: &Network, joining: bool, ctx: Context<'a>) -> GroupRow<'a> {
    let access = ctx.access;
    let leading: Element<'a, Message> = if network.in_use {
        glyph(Glyph::Tick, 18.0, theme::SYSTEM_BLUE)
    } else {
        Space::with_width(Length::Fixed(18.0)).into()
    };
    let mut marks = row![].spacing(space::M).align_y(Alignment::Center);
    if joining {
        marks = marks.push(activity(18.0, theme::IOS_GRAY, access));
    }
    if network.secured {
        marks = marks.push(glyph(Glyph::Padlock, 16.0, theme::IOS_GRAY));
    }
    marks = marks.push(glyph(
        Glyph::Signal(bars(network.signal)),
        20.0,
        theme::TEXT_PRIMARY,
    ));
    if network.in_use {
        marks = marks.push(glyph(Glyph::Info, 22.0, theme::SYSTEM_BLUE));
    }
    GroupRow::Tappable(
        framed(
            row![
                leading,
                row_label(network.name.clone(), access).width(Length::Fill),
                marks,
            ]
            .spacing(space::M)
            .align_y(Alignment::Center),
        ),
        Message::System(SystemMessage::WifiChoose(network.name.clone())),
    )
}

pub(super) fn view<'a>(ctx: Context<'a>) -> Element<'a, Message> {
    let access = ctx.access;
    let sys = ctx.system;
    let wifi = &sys.wifi;
    let is_joining = |network: &Network| sys.joining.as_deref() == Some(network.name.as_str());
    let mut sections = Vec::new();

    if !wifi.manageable {
        // A computer other than the Raspberry Pi: show, do not change.
        let mut rows =
            vec![note_row(
            None,
            tr("Wi-Fi is set up in this computer's own settings. On the Raspberry Pi, this is \
                where you choose the network."),
            access,
        )];
        if let Some(network) = wifi.connected() {
            rows.push(value_row(tr("Connected to"), network.name.clone(), access));
        }
        sections.push(section(None, group(rows, access), None, access));
    } else {
        sections.push(section(
            None,
            group(
                vec![toggle_row(
                    tr("Wi-Fi"),
                    None,
                    wifi.enabled,
                    Message::System(SystemMessage::WifiSetEnabled(!wifi.enabled)),
                    access,
                )],
                access,
            ),
            (!wifi.has_radio).then_some(tr("This display has no Wi-Fi radio.")),
            access,
        ));

        if let Some(problem) = &sys.wifi_problem {
            sections.push(section(
                None,
                group(
                    vec![note_row(
                        Some(tr("That Did Not Work")),
                        problem.clone(),
                        access,
                    )],
                    access,
                ),
                None,
                access,
            ));
        }

        let mut connected = Vec::new();
        if let Some(network) = wifi.connected() {
            connected.push(network_row(network, false, ctx));
        }
        if wifi.ethernet {
            connected.push(value_row(tr("Ethernet"), tr("Connected"), access));
        }
        if !connected.is_empty() {
            sections.push(section(None, group(connected, access), None, access));
        }

        let radio_on = wifi.enabled && wifi.has_radio;
        if radio_on {
            let mut others: Vec<GroupRow<'a>> = wifi
                .networks
                .iter()
                .filter(|network| !network.in_use)
                .map(|network| network_row(network, is_joining(network), ctx))
                .collect();
            if wifi.networks.is_empty() {
                others.push(GroupRow::Plain(framed(
                    row![
                        activity(18.0, theme::IOS_GRAY, access),
                        text(tr("Looking for networks\u{2026}"))
                            .size(access.px(type_scale::BODY))
                            .color(theme::IOS_GRAY),
                    ]
                    .spacing(space::M)
                    .align_y(Alignment::Center),
                )));
            }
            others.push(action_row(
                tr("Other\u{2026}"),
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
        }

        // The phone page chooses among the networks the radio can see, so it needs the radio.
        if radio_on {
            sections.push(section(
                None,
                group(
                    vec![nav_row(
                        tr("Set Up from Your Phone"),
                        "",
                        Message::System(SystemMessage::WifiPhoneSetup),
                        access,
                    )],
                    access,
                ),
                Some(tr(
                    "Shows a QR code for your phone's camera. It opens a page where you choose \
                     the network and type its password. If the display has no network yet, it \
                     opens a small one of its own for your phone to join first.",
                )),
                access,
            ));
        }
    }

    let lan_ip = ctx.prefs.lan_ip.as_str();
    sections.push(section(
        Some(tr("This Display")),
        group(
            vec![value_row(
                tr("Address"),
                if has_network(lan_ip) {
                    lan_ip
                } else {
                    tr("Not on a network")
                },
                access,
            )],
            access,
        ),
        None,
        access,
    ));
    pane(sections)
}
