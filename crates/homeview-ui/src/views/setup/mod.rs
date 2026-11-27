//! The Setup Assistant on screen: the sideways push between its pages, and which page is which.

pub mod centred;
pub mod hello;
pub mod panes;
pub mod scaffold;

use homeview_core::weather::SavedLocation;
use iced::{Element, Size};

use crate::app::{Message, Page, SetupAssistant, SetupMessage, SetupStep};
use crate::motion::pager::pager;
use crate::views::settings_screen;

/// Everything the assistant's pages draw from.
#[derive(Clone, Copy)]
pub struct Context<'a> {
    pub setup: &'a SetupAssistant,
    /// What Settings draws from: the Wi-Fi rows and each device family's own setup are
    /// Settings' own, shown here as they are there.
    pub settings: settings_screen::Context<'a>,
    pub city_query: &'a str,
    pub city_results: &'a [SavedLocation],
    /// A city search has been sent and its answer has not arrived.
    pub city_searching: bool,
    /// On a network, by Wi-Fi or by cable.
    pub online: bool,
    /// Homeview sets the time zone here (on the Raspberry Pi). Elsewhere it is not mentioned.
    pub time_zone_here: bool,
    pub viewport: Size,
    /// A screenshot run: pages are shown at rest and Hello at one fixed moment.
    pub frozen: bool,
}

/// The assistant, filling the screen.
pub fn view(ctx: Context<'_>) -> Element<'_, Message> {
    let setup = ctx.setup;
    let leaving = setup.leaving.map(|page| page_view(page, ctx));
    pager(
        setup.page.key(),
        setup.direction,
        leaving,
        page_view(setup.page, ctx),
        ctx.settings.access.reduce_motion,
        ctx.frozen,
        Message::Setup(SetupMessage::Settled),
    )
}

fn page_view(page: Page, ctx: Context<'_>) -> Element<'_, Message> {
    let access = ctx.settings.access;
    match page {
        Page::Step(SetupStep::Hello) => hello::view(
            ctx.setup.hello_since,
            ctx.frozen.then_some(hello::PICTURED_AT),
            ctx.viewport,
            access,
        ),
        Page::Step(step) => panes::step(step, ctx),
        Page::Device(app) => panes::device(app, ctx),
    }
}
