//! Restarting and switching off the display.

use std::process::Stdio;

use homeview_i18n::{tr, trf};
use tokio::process::Command;

/// What can be done to the device as a whole.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PowerAction {
    Restart,
    ShutDown,
}

/// Why the device could not be restarted or switched off, in words for the screen.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PowerError {
    #[error(
        "{}",
        tr("Restarting and shutting down work on the Raspberry Pi. This computer is left alone.")
    )]
    NotOnThisComputer,
    #[error("{}", tr("Homeview is not allowed to do that. Install deploy/50-homeview-power.rules on the Raspberry Pi."))]
    NotAllowed,
    #[error("{}", trf!("The system would not do that: {reason}", reason = .0))]
    Other(String),
}

/// True where [`run`] does something: on the Raspberry Pi.
pub fn available() -> bool {
    cfg!(target_os = "linux")
}

/// The command that carries out `action`.
fn command_for(action: PowerAction) -> [&'static str; 2] {
    match action {
        PowerAction::Restart => ["systemctl", "reboot"],
        PowerAction::ShutDown => ["systemctl", "poweroff"],
    }
}

/// Turns what the system printed when it refused into the reason to show.
fn explain(printed: &str) -> PowerError {
    let text = printed.to_lowercase();
    if text.contains("access denied")
        || text.contains("not authorized")
        || text.contains("authentication")
        || text.contains("permission")
    {
        PowerError::NotAllowed
    } else {
        PowerError::Other(
            printed
                .lines()
                .next()
                .unwrap_or_default()
                .trim()
                .to_string(),
        )
    }
}

/// Restarts or switches off the device. On success the system is already going down when
/// this returns.
pub async fn run(action: PowerAction) -> Result<(), PowerError> {
    if !available() {
        return Err(PowerError::NotOnThisComputer);
    }
    let [program, argument] = command_for(action);
    let output = Command::new(program)
        .arg(argument)
        .stdin(Stdio::null())
        .output()
        .await
        .map_err(|err| PowerError::Other(err.to_string()))?;
    if output.status.success() {
        Ok(())
    } else {
        Err(explain(&String::from_utf8_lossy(&output.stderr)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_action_has_its_command_and_refusals_are_explained() {
        assert_eq!(command_for(PowerAction::Restart), ["systemctl", "reboot"]);
        assert_eq!(
            command_for(PowerAction::ShutDown),
            ["systemctl", "poweroff"]
        );
        assert_eq!(
            explain("Failed to reboot system via logind: Access denied"),
            PowerError::NotAllowed
        );
        assert_eq!(
            explain("Failed to connect to bus: No such file\nmore"),
            PowerError::Other("Failed to connect to bus: No such file".to_string())
        );
    }

    #[cfg(not(target_os = "linux"))]
    #[tokio::test]
    async fn another_computer_is_never_switched_off() {
        assert_eq!(
            run(PowerAction::ShutDown).await,
            Err(PowerError::NotOnThisComputer)
        );
        assert_eq!(
            run(PowerAction::Restart).await,
            Err(PowerError::NotOnThisComputer)
        );
    }
}
