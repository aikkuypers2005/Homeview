//! Types shared by the setup screens, the phone setup page and the device hub.

use std::collections::HashMap;

use tokio::sync::oneshot;

use crate::accounts::IntegrationApp;

/// Whether an integration is working right now. Shown as the status dot in Settings.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum LinkStatus {
    #[default]
    NotSetUp,
    Connecting,
    Online,
    /// Set up, but not reachable. The text says why in plain words.
    Offline(String),
}

impl LinkStatus {
    pub fn is_online(&self) -> bool {
        matches!(self, Self::Online)
    }
}

/// Something discovery found on the network that the owner can choose.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FoundDevice {
    /// Stable identifier (bridge id, speaker UUID, bulb MAC).
    pub id: String,
    pub name: String,
    /// IP address, or address and port.
    pub address: String,
    /// Model or other secondary text.
    pub detail: String,
}

/// Where a setup flow has got to. One per integration, shown in its Settings pane.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum SetupState {
    #[default]
    Idle,
    Searching,
    /// Search finished; the owner picks one of these.
    Found(Vec<FoundDevice>),
    NothingFound,
    /// Philips Hue: waiting for the round button on the bridge to be pressed.
    WaitingForLinkButton {
        bridge_name: String,
        seconds_left: u32,
    },
    Connecting(String),
    Failed(String),
}

impl SetupState {
    pub fn is_busy(&self) -> bool {
        matches!(
            self,
            Self::Searching | Self::WaitingForLinkButton { .. } | Self::Connecting(_)
        )
    }
}

/// A form submitted on the phone setup page, handed to the device hub to act on.
pub struct PortalRequest {
    pub app: IntegrationApp,
    pub fields: HashMap<String, String>,
    pub reply: oneshot::Sender<PortalReply>,
}

/// What the phone setup page shows after a form is submitted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PortalReply {
    /// Finished. The pairing code is used up.
    Done { heading: String, detail: String },
    /// Could not do it. The form is shown again with this message.
    Failed { message: String },
    /// Spotify only: show the sign-in link and the paste box, with a message if the last
    /// attempt to finish did not work.
    SpotifyLogin {
        authorize_url: String,
        error: Option<String>,
    },
}
