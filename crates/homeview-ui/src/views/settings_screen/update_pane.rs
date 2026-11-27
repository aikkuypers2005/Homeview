//! Software Update: a Stable tab and an Experimental tab, and what the display is doing
//! about either.

use homeview_i18n::{date, decimal, tr, trf, DatePattern};
use homeview_system::service::UpdateStatus;
use homeview_system::update::{Channel, Progress, Release, UpdateOutcome};
use iced::widget::{column, container, row, text, Space};
use iced::{Alignment, Background, Border, Color, Element, Length};

use super::rows::{
    action_row, activity, capsule_button, card, choice_row, framed, group, note_row, section,
    toggle_row, value_row, ButtonRole, GroupRow,
};
use super::system_panes::pane;
use super::Context;
use crate::app::{Message, SystemMessage};
use crate::theme::{self, space, type_scale, UiAccessSettings};
use crate::widgets::logo::logo;

fn megabytes(bytes: u64) -> String {
    trf!("{size} MB", size = decimal(bytes as f64 / 1_000_000.0, 1))
}

/// How far a download has got, 0 to 1.
fn fraction(received: u64, total: u64) -> f32 {
    if total == 0 {
        0.0
    } else {
        (received as f32 / total as f32).clamp(0.0, 1.0)
    }
}

/// What the display says while it installs.
fn progress_words(version: &str, progress: Progress) -> String {
    match progress {
        Progress::Downloading { received, total } => trf!(
            "Downloading Homeview {version}: {received} of {total}",
            version = version,
            received = megabytes(received),
            total = megabytes(total)
        ),
        Progress::Verifying => trf!("Checking Homeview {version}\u{2026}", version = version),
        Progress::Installing => trf!("Installing Homeview {version}\u{2026}", version = version),
    }
}

/// When GitHub last answered, in words.
fn checked_words(status: &UpdateStatus) -> String {
    match status.last_checked {
        Some(at) => trf!(
            "Last checked {when}",
            when = date(DatePattern::DayMonthAtTime, at)
        ),
        None => tr("Not checked yet").to_string(),
    }
}

fn progress_bar<'a>(share: f32) -> Element<'a, Message> {
    let filled = (share.clamp(0.0, 1.0) * 1000.0).round() as u16;
    let bar = |portion: u16, color: Color| {
        container(Space::new(Length::Fill, Length::Fixed(6.0)))
            .width(Length::FillPortion(portion.max(1)))
            .style(move |_theme| container::Style {
                background: Some(Background::Color(color)),
                border: Border {
                    radius: 3.0.into(),
                    ..Border::default()
                },
                ..container::Style::default()
            })
    };
    row![
        bar(filled, theme::SYSTEM_BLUE),
        bar(
            1000 - filled.min(999),
            Color::from_rgba(1.0, 1.0, 1.0, 0.14)
        ),
    ]
    .into()
}

/// The card for one version: the logo, its name, size and notes, and the button.
fn release_card<'a>(
    release: &Release,
    button: Option<(&'static str, ButtonRole)>,
    warning: Option<&'static str>,
    access: UiAccessSettings,
) -> Element<'a, Message> {
    let size = release
        .asset
        .as_ref()
        .map(|asset| megabytes(asset.size))
        .unwrap_or_else(|| tr("No version for this device").to_string());
    let words = column![
        text(release.name.clone())
            .size(access.px(type_scale::HEADLINE))
            .font(theme::FONT_BOLD)
            .color(theme::TEXT_PRIMARY),
        text(trf!(
            "Version {version} \u{b7} {size}",
            version = release.version,
            size = size
        ))
        .size(access.px(type_scale::FOOTNOTE))
        .color(theme::IOS_GRAY),
    ]
    .spacing(space::XS)
    .width(Length::Fill);
    let mut body = column![row![logo(64.0), words]
        .spacing(space::M)
        .align_y(Alignment::Center)]
    .spacing(space::L);
    if let Some(warning) = warning {
        body = body.push(
            text(warning)
                .size(access.px(type_scale::BODY))
                .color(theme::SYSTEM_ORANGE),
        );
    }
    if !release.notes.is_empty() {
        body = body.push(
            text(release.notes.clone())
                .size(access.px(type_scale::BODY))
                .color(theme::TEXT_PRIMARY),
        );
    }
    if let Some((label, role)) = button {
        body = body.push(capsule_button(
            label,
            role,
            Message::System(SystemMessage::Install(release.version.to_string())),
            access,
        ));
    }
    card(body, space::XL, access)
}

pub(super) fn view<'a>(ctx: Context<'a>) -> Element<'a, Message> {
    let access = ctx.access;
    let sys = ctx.system;
    let status = &sys.updates;
    let mut sections = Vec::new();

    let tabs = [
        (Channel::Stable, tr("Stable")),
        (Channel::Experimental, tr("Experimental")),
    ]
    .into_iter()
    .map(|(tab, label)| {
        (
            label,
            sys.tab == tab,
            Message::System(SystemMessage::UpdateTab(tab)),
        )
    })
    .collect();
    // Nothing to choose between until the display knows where its updates come from.
    if status.set_up {
        sections.push(section(
            None,
            group(vec![choice_row(None, tabs, access)], access),
            None,
            access,
        ));
    }

    // How the last update ended, until it has been read.
    if let Some(outcome) = &status.outcome {
        let (heading, words) = match outcome {
            UpdateOutcome::Updated(version) => (
                tr("Updated"),
                trf!("Homeview was updated to {version}.", version = version),
            ),
            UpdateOutcome::RolledBack(version) => (
                tr("Update Removed"),
                trf!(
                    "Homeview {version} would not start, so the version before it was put back.",
                    version = version
                ),
            ),
        };
        sections.push(section(
            None,
            group(
                vec![
                    note_row(Some(heading), words, access),
                    action_row(
                        tr("OK"),
                        theme::SYSTEM_BLUE,
                        Some(Message::System(SystemMessage::OutcomeSeen)),
                        access,
                    ),
                ],
                access,
            ),
            None,
            access,
        ));
    }

    if !status.set_up {
        sections.push(section(
            None,
            group(
                vec![note_row(
                    Some(tr("Updates Are Not Set Up")),
                    tr(
                        "This copy of Homeview was built by hand and does not know where its \
                        updates come from. A version installed from a GitHub release does.",
                    ),
                    access,
                )],
                access,
            ),
            None,
            access,
        ));
        sections.push(running_section(status, access));
        return pane(sections);
    }

    if let Some((version, progress)) = &status.installing {
        let share = match *progress {
            Progress::Downloading { received, total } => fraction(received, total) * 0.9,
            Progress::Verifying => 0.93,
            Progress::Installing => 0.97,
        };
        sections.push(section(
            None,
            card(
                column![
                    text(progress_words(version, *progress))
                        .size(access.px(type_scale::BODY))
                        .color(theme::TEXT_PRIMARY),
                    progress_bar(share),
                    text(tr(
                        "Homeview restarts by itself when it is done. This takes a minute or two."
                    ))
                    .size(access.px(type_scale::FOOTNOTE))
                    .color(theme::IOS_GRAY),
                ]
                .spacing(space::M),
                space::XL,
                access,
            ),
            None,
            access,
        ));
        return pane(sections);
    }
    if status.restarting {
        sections.push(section(
            None,
            group(
                vec![GroupRow::Plain(framed(
                    row![
                        activity(20.0, theme::IOS_GRAY, access),
                        text(tr("Restarting into the new version\u{2026}"))
                            .size(access.px(type_scale::BODY))
                            .color(theme::TEXT_PRIMARY),
                    ]
                    .spacing(space::M)
                    .align_y(Alignment::Center),
                ))],
                access,
            ),
            None,
            access,
        ));
        return pane(sections);
    }

    if let Some(problem) = &status.problem {
        sections.push(section(
            None,
            group(
                vec![
                    note_row(Some(tr("That Did Not Work")), problem.clone(), access),
                    action_row(
                        tr("Try Again"),
                        theme::SYSTEM_BLUE,
                        Some(Message::System(SystemMessage::CheckForUpdates)),
                        access,
                    ),
                ],
                access,
            ),
            None,
            access,
        ));
    }

    let install = |label| status.can_install.then_some((label, ButtonRole::Primary));
    let not_here = (!status.can_install).then_some(tr(
        "Updates are installed on the Raspberry Pi. This computer runs the version you build.",
    ));
    match sys.tab {
        Channel::Stable => {
            sections.push(section(
                None,
                group(
                    vec![toggle_row(
                        tr("Automatic Updates"),
                        Some(tr(
                            "Installs a new Stable version at night, once it has been waiting \
                             for a day. The display always asks first.",
                        )),
                        sys.automatic.enabled(),
                        Message::System(SystemMessage::SetAutomaticUpdates(
                            !sys.automatic.enabled(),
                        )),
                        access,
                    )],
                    access,
                ),
                None,
                access,
            ));
            match &status.offers.stable {
                Some(release) => sections.push(section(
                    None,
                    release_card(release, install(tr("Update Now")), None, access),
                    not_here,
                    access,
                )),
                None => sections.push(up_to_date(status, access)),
            }
        }
        Channel::Experimental => {
            match &status.offers.experimental {
                Some(release) => sections.push(section(
                    None,
                    release_card(
                        release,
                        install(tr("Install")),
                        Some(tr(
                            "An experimental version may be unfinished and may not work \
                             properly. It is never installed by itself.",
                        )),
                        access,
                    ),
                    not_here,
                    access,
                )),
                None => sections.push(section(
                    None,
                    group(
                        vec![note_row(
                            Some(tr("No Experimental Version")),
                            tr("There is no experimental version newer than the one that is running."),
                            access,
                        )],
                        access,
                    ),
                    Some(tr(
                        "Experimental versions are published for trying things out before they \
                         are finished. They appear here and are only installed when you ask.",
                    )),
                    access,
                )),
            }
            if let Some(release) = &status.offers.back_to_stable {
                sections.push(section(
                    Some(tr("Go Back to Stable")),
                    release_card(
                        release,
                        status
                            .can_install
                            .then_some((tr("Go Back to Stable"), ButtonRole::Secondary)),
                        None,
                        access,
                    ),
                    Some(tr(
                        "Puts the newest Stable version back in place of the experimental one.",
                    )),
                    access,
                ));
            }
        }
    }

    sections.push(running_section(status, access));
    pane(sections)
}

fn up_to_date<'a>(status: &UpdateStatus, access: UiAccessSettings) -> Element<'a, Message> {
    let line: Element<'a, Message> = if status.checking {
        row![
            activity(18.0, theme::IOS_GRAY, access),
            text(tr("Checking for an update\u{2026}"))
                .size(access.px(type_scale::BODY))
                .color(theme::IOS_GRAY),
        ]
        .spacing(space::M)
        .align_y(Alignment::Center)
        .into()
    } else {
        text(tr("Homeview is up to date."))
            .size(access.px(type_scale::BODY))
            .color(theme::IOS_GRAY)
            .into()
    };
    section(
        None,
        card(
            column![
                logo(84.0),
                text(format!("Homeview {}", status.running))
                    .size(access.px(type_scale::HEADLINE))
                    .font(theme::FONT_BOLD)
                    .color(theme::TEXT_PRIMARY),
                line,
            ]
            .spacing(space::M)
            .width(Length::Fill)
            .align_x(Alignment::Center),
            space::XXL,
            access,
        ),
        None,
        access,
    )
}

/// The running version, when GitHub was last asked, and the button to ask again.
fn running_section<'a>(status: &UpdateStatus, access: UiAccessSettings) -> Element<'a, Message> {
    let mut rows = vec![value_row(
        tr("This Display Runs"),
        status.running.clone(),
        access,
    )];
    if status.set_up {
        rows.push(value_row("GitHub", checked_words(status), access));
        rows.push(action_row(
            tr("Check Now"),
            theme::SYSTEM_BLUE,
            (!status.checking).then_some(Message::System(SystemMessage::CheckForUpdates)),
            access,
        ));
    }
    section(None, group(rows, access), None, access)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progress_is_said_in_words_and_sizes() {
        assert_eq!(megabytes(11_800_000), "11.8 MB");
        assert_eq!(
            progress_words(
                "0.2.0",
                Progress::Downloading {
                    received: 5_900_000,
                    total: 11_800_000
                }
            ),
            "Downloading Homeview 0.2.0: 5.9 MB of 11.8 MB"
        );
        assert_eq!(fraction(5, 10), 0.5);
        assert_eq!(
            fraction(5, 0),
            0.0,
            "an unknown size shows no progress, not an error"
        );
        assert_eq!(fraction(20, 10), 1.0);
    }
}
