//! The pane for one integration: its header and state, then either the way to set it up or
//! what it is doing now that it is.

use homeview_core::accounts::IntegrationApp;
use homeview_core::setup::LinkStatus;
use homeview_i18n::tr;
use iced::widget::{column, container, row, text};
use iced::{Alignment, Element, Length};

use super::rows::{activity, card, dot, hairline, pill, ROW_INSET};
use super::status::AppStatus;
use super::{app_visuals, connected, setup_flow, Context};
use crate::app::Message;
use crate::theme::{self, space, type_scale, UiAccessSettings};
use crate::widgets::icon::app_squircle_badge;

/// Shown at the top of every integration pane while the sample home is on screen.
fn demo_note() -> &'static str {
    tr("Sample home. Start Homeview without --demo to connect your own devices.")
}

/// Draws the pane for `app`.
pub(crate) fn view<'a>(app: IntegrationApp, ctx: Context<'a>) -> Element<'a, Message> {
    let access = ctx.access;
    let account = ctx.accounts.get(app);
    let link = ctx.snapshot.link(app);
    let status = AppStatus::of(&link, account.is_some());
    let setup = ctx.setup.get(&app);
    let unreachable_because = match link {
        LinkStatus::Offline(reason) if account.is_some() => Some(reason),
        _ => None,
    };

    let mut top = column![].spacing(space::M).width(Length::Fill);
    if ctx.demo {
        top = top.push(
            container(
                text(demo_note())
                    .size(access.px(type_scale::CAPTION))
                    .color(theme::IOS_GRAY),
            )
            .padding([0.0, ROW_INSET]),
        );
    }
    top = top.push(header(app, status, unreachable_because, access));

    let mut pane = column![top].spacing(space::XL).width(Length::Fill);
    match account {
        Some(account) => {
            // An attempt can be under way while set up: WiZ looks for more lights.
            if let Some(progress) = setup_flow::progress(app, setup, access) {
                pane = pane.push(progress);
            }
            for section in connected::sections(app, account, status, ctx) {
                pane = pane.push(section);
            }
        }
        None => {
            for section in setup_flow::sections(app, setup, ctx.qr_sessions.get(&app), access) {
                pane = pane.push(section);
            }
        }
    }
    pane.into()
}

/// The card at the top of the pane: icon, name, what the integration is for, and its status.
/// When it cannot be reached, the reason is written underneath.
fn header<'a>(
    app: IntegrationApp,
    status: AppStatus,
    unreachable_because: Option<String>,
    access: UiAccessSettings,
) -> Element<'a, Message> {
    let (glyph, foreground, background) = app_visuals(app);
    let mark = match status {
        AppStatus::Connecting => activity(16.0, status.tint(), access),
        _ => dot(8.0, status.tint(), None),
    };

    let mut content = column![container(
        row![
            app_squircle_badge(glyph, 64.0, 34.0, foreground, background),
            column![
                text(app.title())
                    .size(access.px(type_scale::HEADLINE))
                    .font(theme::FONT_BOLD)
                    .color(theme::TEXT_PRIMARY),
                text(app.subtitle())
                    .size(access.px(type_scale::BODY))
                    .color(theme::IOS_GRAY),
            ]
            .spacing(space::XS)
            .width(Length::Fill),
            pill(mark, status.label(), status.tint(), access),
        ]
        .spacing(space::L)
        .align_y(Alignment::Center),
    )
    .padding([20.0, space::XL])]
    .width(Length::Fill);

    if let Some(reason) = unreachable_because {
        content = content.push(hairline(space::XL)).push(
            container(
                text(reason)
                    .size(access.px(type_scale::BODY))
                    .color(theme::TEXT_SECONDARY),
            )
            .padding([space::L, space::XL]),
        );
    }
    card(content, 0, access)
}
