//! Whether an integration is working, as the sidebar and the header of its pane show it.

use homeview_core::accounts::IntegrationApp;
use homeview_core::setup::LinkStatus;
use homeview_i18n::{tr, trf};
use iced::Color;

use crate::theme;

/// The four things the owner can be told about an integration.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum AppStatus {
    NotSetUp,
    Connecting,
    Connected,
    NotReachable,
}

impl AppStatus {
    /// Combines what the hub last reported with whether setup details are saved.
    pub(super) fn of(link: &LinkStatus, has_account: bool) -> Self {
        match (has_account, link) {
            // Setup is in progress: the device is being contacted for the first time.
            (false, LinkStatus::Connecting) => Self::Connecting,
            (false, _) => Self::NotSetUp,
            (true, LinkStatus::Online) => Self::Connected,
            (true, LinkStatus::Offline(_)) => Self::NotReachable,
            // Saved details that the hub is trying now, or has not reported on yet.
            (true, LinkStatus::Connecting | LinkStatus::NotSetUp) => Self::Connecting,
        }
    }

    /// The words shown in the status pill.
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::NotSetUp => tr("Not Set Up"),
            Self::Connecting => tr("Connecting"),
            Self::Connected => tr("Connected"),
            Self::NotReachable => tr("Not Reachable"),
        }
    }

    /// The colour of the status dot and pill: grey, green or orange.
    pub(super) fn tint(self) -> Color {
        match self {
            Self::NotSetUp => theme::IOS_GRAY,
            Self::Connecting => theme::TEXT_SECONDARY,
            Self::Connected => theme::SYSTEM_GREEN,
            Self::NotReachable => theme::SYSTEM_ORANGE,
        }
    }
}

/// "2 of 5 set up": how many integrations have saved setup details.
pub(super) fn set_up_summary(set_up: usize) -> String {
    trf!(
        "{done} of {all} set up",
        done = set_up,
        all = IntegrationApp::ALL.len()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_follows_the_link_once_details_are_saved() {
        let offline = LinkStatus::Offline("The speaker did not answer.".into());
        assert_eq!(
            AppStatus::of(&LinkStatus::Online, true),
            AppStatus::Connected
        );
        assert_eq!(AppStatus::of(&offline, true), AppStatus::NotReachable);
        assert_eq!(
            AppStatus::of(&LinkStatus::Connecting, true),
            AppStatus::Connecting
        );
        assert_eq!(
            AppStatus::of(&LinkStatus::NotSetUp, true),
            AppStatus::Connecting,
            "saved but not reported on yet"
        );
    }

    #[test]
    fn nothing_saved_is_not_set_up_unless_setup_is_connecting() {
        let offline = LinkStatus::Offline("No answer.".into());
        assert_eq!(
            AppStatus::of(&LinkStatus::NotSetUp, false),
            AppStatus::NotSetUp
        );
        assert_eq!(
            AppStatus::of(&LinkStatus::Online, false),
            AppStatus::NotSetUp
        );
        assert_eq!(AppStatus::of(&offline, false), AppStatus::NotSetUp);
        assert_eq!(
            AppStatus::of(&LinkStatus::Connecting, false),
            AppStatus::Connecting
        );
    }

    #[test]
    fn each_status_has_its_own_label() {
        let all = [
            AppStatus::NotSetUp,
            AppStatus::Connecting,
            AppStatus::Connected,
            AppStatus::NotReachable,
        ];
        for (idx, status) in all.iter().enumerate() {
            for other in &all[idx + 1..] {
                assert_ne!(status.label(), other.label());
            }
        }
    }

    #[test]
    fn the_summary_counts_out_of_every_integration() {
        assert_eq!(set_up_summary(0), "0 of 5 set up");
        assert_eq!(set_up_summary(3), "3 of 5 set up");
    }
}
