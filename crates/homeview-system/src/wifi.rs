//! Wi-Fi on the display.
//!
//! On the Raspberry Pi the network is managed by NetworkManager, which this module drives
//! through its command, `nmcli`. On other computers the connection is only shown. A sample
//! network stands in for both when the app runs with `--demo` and in tests.
//!
//! Passwords are handed to NetworkManager on its standard input. They are never put on a
//! command line (where other programs could read them), never logged, and never stored by
//! Homeview: NetworkManager keeps them.

use std::collections::BTreeMap;
use std::fmt;
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use homeview_i18n::{tr, trf};
use tokio::io::AsyncWriteExt;
use tokio::process::Command;

/// The name of the temporary network the display opens so a phone can set it up.
pub const SETUP_NETWORK_NAME: &str = "Homeview Setup";
/// The display's address on its own setup network (NetworkManager's fixed choice).
pub const SETUP_NETWORK_ADDRESS: &str = "10.42.0.1";
/// The shortest password a protected network can have.
pub const SHORTEST_PASSWORD: usize = 8;

/// A password. It does not print itself, so it cannot end up in a log by accident.
#[derive(Clone, PartialEq, Eq)]
pub struct Secret(String);

impl Secret {
    pub fn new(text: impl Into<String>) -> Self {
        Self(text.into())
    }

    /// The password itself, for handing to the network service.
    pub fn expose(&self) -> &str {
        &self.0
    }

    pub fn len(&self) -> usize {
        self.0.chars().count()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Secret(hidden)")
    }
}

/// A network in range.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Network {
    pub name: String,
    /// 0 to 100.
    pub signal: u8,
    /// Needs a password.
    pub secured: bool,
    /// The display is connected to it.
    pub in_use: bool,
}

/// Signal strength as one to three bars, as the Wi-Fi symbol shows it.
pub fn bars(signal: u8) -> u8 {
    match signal {
        0..=39 => 1,
        40..=69 => 2,
        _ => 3,
    }
}

/// What the Wi-Fi pane shows.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WifiStatus {
    /// False where Homeview can only show the connection, not change it.
    pub manageable: bool,
    /// The display has a Wi-Fi radio.
    pub has_radio: bool,
    /// The radio is switched on.
    pub enabled: bool,
    /// A cable is in and working.
    pub ethernet: bool,
    /// The display's address on the network it is connected to.
    pub address: Option<String>,
    /// Networks in range, the connected one first, then strongest first.
    pub networks: Vec<Network>,
}

impl WifiStatus {
    pub fn connected(&self) -> Option<&Network> {
        self.networks.iter().find(|network| network.in_use)
    }

    /// On some network, by cable or by Wi-Fi.
    pub fn online(&self) -> bool {
        self.ethernet || self.connected().is_some()
    }
}

/// Why something to do with Wi-Fi did not work, in words for the screen.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum WifiError {
    #[error("{}", tr("That password is not right for this network."))]
    WrongPassword,
    #[error(
        "{}",
        tr("A password for this kind of network has at least 8 characters.")
    )]
    PasswordTooShort,
    #[error("{}", tr("That network could not be found. It may be out of range."))]
    NotFound,
    #[error("{}", tr("This display has no Wi-Fi radio."))]
    NoRadio,
    #[error("{}", tr("Homeview is not allowed to change the network. Install deploy/50-homeview-network.rules on the Raspberry Pi."))]
    NotAllowed,
    #[error("{}", tr("The network did not answer in time. Try again."))]
    TimedOut,
    #[error("{}", tr("Wi-Fi is set up in this computer's own settings. Homeview changes it only on the Raspberry Pi."))]
    NotOnThisComputer,
    #[error("{}", tr("The network service is not running on this display."))]
    NoService,
    #[error("{}", trf!("The network could not be changed: {reason}", reason = .0))]
    Other(String),
}

/// The temporary network a phone joins to set the display up.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SetupNetwork {
    pub name: String,
    pub password: Secret,
    /// Where the phone finds the display once it has joined.
    pub address: String,
}

/// What a phone's camera needs to join a network: the text of a Wi-Fi QR code.
pub fn qr_text(name: &str, password: Option<&Secret>) -> String {
    let escape = |text: &str| {
        let mut escaped = String::with_capacity(text.len());
        for c in text.chars() {
            if matches!(c, '\\' | ';' | ',' | ':' | '"') {
                escaped.push('\\');
            }
            escaped.push(c);
        }
        escaped
    };
    match password {
        Some(password) => format!(
            "WIFI:T:WPA;S:{};P:{};;",
            escape(name),
            escape(password.expose())
        ),
        None => format!("WIFI:T:nopass;S:{};;", escape(name)),
    }
}

// ---- Reading what nmcli says -----------------------------------------------------------------

/// Splits one line of nmcli's terse output into its fields. Fields are separated by colons;
/// a colon or backslash inside a field is written with a backslash before it.
pub fn split_terse(line: &str) -> Vec<String> {
    let mut fields = vec![String::new()];
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => {
                if let (Some(next), Some(field)) = (chars.next(), fields.last_mut()) {
                    field.push(next);
                }
            }
            ':' => fields.push(String::new()),
            _ => {
                if let Some(field) = fields.last_mut() {
                    field.push(c);
                }
            }
        }
    }
    fields
}

/// Reads `nmcli -t -f IN-USE,SIGNAL,SECURITY,SSID device wifi list`. A network with several
/// access points is listed once, at its strongest. Networks that hide their name are left
/// out. The connected network comes first, then the rest by strength.
pub fn parse_network_list(output: &str) -> Vec<Network> {
    let mut by_name: BTreeMap<String, Network> = BTreeMap::new();
    for line in output.lines() {
        let fields = split_terse(line);
        let [in_use, signal, security, name] = fields.as_slice() else {
            continue;
        };
        if name.is_empty() {
            continue;
        }
        let seen = Network {
            name: name.clone(),
            signal: signal.trim().parse::<u8>().unwrap_or(0).min(100),
            secured: !security.trim().is_empty() && security.trim() != "--",
            in_use: in_use.trim() == "*",
        };
        by_name
            .entry(name.clone())
            .and_modify(|known| {
                known.in_use |= seen.in_use;
                known.secured |= seen.secured;
                known.signal = known.signal.max(seen.signal);
            })
            .or_insert(seen);
    }
    let mut networks: Vec<Network> = by_name.into_values().collect();
    networks.sort_by(|a, b| {
        (b.in_use, b.signal, a.name.to_lowercase()).cmp(&(
            a.in_use,
            a.signal,
            b.name.to_lowercase(),
        ))
    });
    networks
}

/// What `nmcli -t -f DEVICE,TYPE,STATE,CONNECTION device status` says about the hardware:
/// the Wi-Fi device's name, if there is one, and whether a cable is connected.
pub fn parse_devices(output: &str) -> (Option<String>, bool) {
    let mut radio = None;
    let mut ethernet = false;
    for line in output.lines() {
        let fields = split_terse(line);
        let (Some(device), Some(kind), Some(state)) =
            (fields.first(), fields.get(1), fields.get(2))
        else {
            continue;
        };
        match kind.as_str() {
            "wifi" if radio.is_none() => radio = Some(device.clone()),
            "ethernet" if state.starts_with("connected") => ethernet = true,
            _ => {}
        }
    }
    (radio, ethernet)
}

/// The first address in `nmcli -t -f IP4.ADDRESS device show <device>` ("IP4.ADDRESS[1]:
/// 192.168.1.23/24"), without the part after the slash.
pub fn parse_address(output: &str) -> Option<String> {
    output.lines().find_map(|line| {
        let fields = split_terse(line);
        let address = fields.get(1)?.split('/').next()?.trim();
        (fields[0].starts_with("IP4.ADDRESS") && !address.is_empty()).then(|| address.to_string())
    })
}

/// Turns what nmcli printed when it failed into the reason to show.
pub fn explain_failure(printed: &str) -> WifiError {
    let text = printed.to_lowercase();
    let has = |needle: &str| text.contains(needle);
    if has("secrets were required") || has("psk") || has("wrong password") || has("invalid key") {
        WifiError::WrongPassword
    } else if has("no network with ssid") || has("not found") && has("ssid") {
        WifiError::NotFound
    } else if has("not authorized") || has("insufficient privileges") || has("permission") {
        WifiError::NotAllowed
    } else if has("no wi-fi device") || has("no wifi device") {
        WifiError::NoRadio
    } else if has("timeout") || has("timed out") {
        WifiError::TimedOut
    } else if has("networkmanager is not running") {
        WifiError::NoService
    } else {
        // The first line only: the rest is advice meant for a terminal.
        let line = printed.lines().next().unwrap_or_default().trim();
        WifiError::Other(line.trim_start_matches("Error:").trim().to_string())
    }
}

/// Reads Windows' `netsh wlan show interfaces` for the connected network: its name and
/// signal. The words on each line change with the language of Windows; "SSID" and the
/// percent sign do not.
pub fn parse_windows_connection(output: &str) -> Option<Network> {
    let value_of = |line: &str| {
        line.split_once(':')
            .map(|(_, value)| value.trim().to_string())
    };
    let name = output
        .lines()
        .find(|line| line.trim_start().starts_with("SSID"))
        .and_then(value_of)
        .filter(|name| !name.is_empty())?;
    let signal = output
        .lines()
        .filter_map(value_of)
        .find_map(|value| value.strip_suffix('%')?.trim().parse::<u8>().ok())
        .unwrap_or(0);
    Some(Network {
        name,
        signal: signal.min(100),
        secured: true,
        in_use: true,
    })
}

// ---- The network itself ----------------------------------------------------------------------

/// A pretend set of networks, for `--demo` and tests.
#[derive(Debug, Clone)]
pub struct SampleNetworks {
    pub enabled: bool,
    /// Each network, with its password if it has one.
    pub in_range: Vec<(Network, Option<String>)>,
    pub setup_network_open: bool,
}

impl Default for SampleNetworks {
    fn default() -> Self {
        let network = |name: &str, signal, password: Option<&str>, in_use| {
            (
                Network {
                    name: name.to_string(),
                    signal,
                    secured: password.is_some(),
                    in_use,
                },
                password.map(str::to_string),
            )
        };
        Self {
            enabled: true,
            in_range: vec![
                network("Kuypers Home", 88, Some("sample-password"), true),
                network("Kuypers Guests", 71, Some("welcome-in"), false),
                network("Ziggo7741", 46, Some("neighbours-only"), false),
                network("Cafe Hoek Free WiFi", 28, None, false),
            ],
            setup_network_open: false,
        }
    }
}

/// How this display's Wi-Fi is reached.
#[derive(Debug, Clone)]
pub enum Wifi {
    /// The Raspberry Pi: NetworkManager, through `nmcli`.
    NetworkManager,
    /// Another computer: shown, not changed.
    ReadOnly,
    /// A pretend network.
    Sample(Arc<Mutex<SampleNetworks>>),
}

impl Wifi {
    /// The right one for where the app is running. `sample` is true for `--demo`.
    pub fn for_this_device(sample: bool) -> Self {
        if sample {
            Self::Sample(Arc::new(Mutex::new(SampleNetworks::default())))
        } else if cfg!(target_os = "linux") {
            Self::NetworkManager
        } else {
            Self::ReadOnly
        }
    }

    /// The radio, the cable, and the networks in range. `look_again` asks the radio for a
    /// fresh look, which takes a few seconds.
    pub async fn status(&self, look_again: bool) -> Result<WifiStatus, WifiError> {
        match self {
            Self::Sample(sample) => {
                let sample = sample.lock().map_err(|_| WifiError::NoService)?;
                let mut networks: Vec<Network> = if sample.enabled && !sample.setup_network_open {
                    sample
                        .in_range
                        .iter()
                        .map(|(network, _)| network.clone())
                        .collect()
                } else {
                    Vec::new()
                };
                networks.sort_by(|a, b| (b.in_use, b.signal).cmp(&(a.in_use, a.signal)));
                let connected = networks.iter().any(|network| network.in_use);
                Ok(WifiStatus {
                    manageable: true,
                    has_radio: true,
                    enabled: sample.enabled,
                    ethernet: false,
                    address: connected.then(|| "192.168.1.42".to_string()),
                    networks,
                })
            }
            Self::ReadOnly => {
                let networks = if cfg!(target_os = "windows") {
                    run("netsh", &["wlan", "show", "interfaces"], None, 10)
                        .await
                        .ok()
                        .and_then(|output| parse_windows_connection(&output))
                        .into_iter()
                        .collect()
                } else {
                    Vec::new()
                };
                Ok(WifiStatus {
                    manageable: false,
                    has_radio: true,
                    enabled: true,
                    networks,
                    ..WifiStatus::default()
                })
            }
            Self::NetworkManager => {
                let devices = nmcli(
                    &[
                        "-t",
                        "-f",
                        "DEVICE,TYPE,STATE,CONNECTION",
                        "device",
                        "status",
                    ],
                    None,
                    10,
                )
                .await?;
                let (radio, ethernet) = parse_devices(&devices);
                let Some(radio) = radio else {
                    return Ok(WifiStatus {
                        manageable: true,
                        ethernet,
                        ..WifiStatus::default()
                    });
                };
                let enabled = nmcli(&["-t", "-f", "WIFI", "radio"], None, 10)
                    .await?
                    .trim()
                    .eq_ignore_ascii_case("enabled");
                let networks = if enabled {
                    let rescan = if look_again { "yes" } else { "auto" };
                    let list = nmcli(
                        &[
                            "-t",
                            "-f",
                            "IN-USE,SIGNAL,SECURITY,SSID",
                            "device",
                            "wifi",
                            "list",
                            "--rescan",
                            rescan,
                        ],
                        None,
                        25,
                    )
                    .await?;
                    parse_network_list(&list)
                } else {
                    Vec::new()
                };
                let address = nmcli(
                    &["-t", "-f", "IP4.ADDRESS", "device", "show", radio.as_str()],
                    None,
                    10,
                )
                .await
                .ok()
                .and_then(|output| parse_address(&output));
                Ok(WifiStatus {
                    manageable: true,
                    has_radio: true,
                    enabled,
                    ethernet,
                    address,
                    networks,
                })
            }
        }
    }

    /// Joins `name`. `hidden` is for a network that does not announce its name.
    pub async fn join(
        &self,
        name: &str,
        password: Option<&Secret>,
        hidden: bool,
    ) -> Result<(), WifiError> {
        if password.is_some_and(|password| password.len() < SHORTEST_PASSWORD) {
            return Err(WifiError::PasswordTooShort);
        }
        match self {
            Self::ReadOnly => Err(WifiError::NotOnThisComputer),
            Self::Sample(sample) => {
                let mut sample = sample.lock().map_err(|_| WifiError::NoService)?;
                let Some(index) = sample
                    .in_range
                    .iter()
                    .position(|(network, _)| network.name == name)
                else {
                    return Err(WifiError::NotFound);
                };
                let wanted = sample.in_range[index].1.clone();
                if wanted.as_deref() != password.map(Secret::expose) {
                    return Err(WifiError::WrongPassword);
                }
                sample.setup_network_open = false;
                for (position, (network, _)) in sample.in_range.iter_mut().enumerate() {
                    network.in_use = position == index;
                }
                Ok(())
            }
            Self::NetworkManager => {
                let mut arguments = vec!["--ask", "device", "wifi", "connect", name];
                if hidden {
                    arguments.extend(["hidden", "yes"]);
                }
                // The password goes in on standard input, in answer to nmcli's question.
                let typed = password.map(|password| format!("{}\n", password.expose()));
                nmcli(&arguments, typed.as_deref(), 60).await.map(|_| ())
            }
        }
    }

    /// Forgets `name`, so the display no longer joins it by itself.
    pub async fn forget(&self, name: &str) -> Result<(), WifiError> {
        match self {
            Self::ReadOnly => Err(WifiError::NotOnThisComputer),
            Self::Sample(sample) => {
                let mut sample = sample.lock().map_err(|_| WifiError::NoService)?;
                for (network, _) in &mut sample.in_range {
                    if network.name == name {
                        network.in_use = false;
                    }
                }
                Ok(())
            }
            Self::NetworkManager => nmcli(&["connection", "delete", "id", name], None, 15)
                .await
                .map(|_| ()),
        }
    }

    /// Switches the radio on or off.
    pub async fn set_enabled(&self, on: bool) -> Result<(), WifiError> {
        match self {
            Self::ReadOnly => Err(WifiError::NotOnThisComputer),
            Self::Sample(sample) => {
                let mut sample = sample.lock().map_err(|_| WifiError::NoService)?;
                sample.enabled = on;
                if !on {
                    for (network, _) in &mut sample.in_range {
                        network.in_use = false;
                    }
                }
                Ok(())
            }
            Self::NetworkManager => {
                nmcli(&["radio", "wifi", if on { "on" } else { "off" }], None, 15)
                    .await
                    .map(|_| ())
            }
        }
    }

    /// Opens the temporary network a phone joins to set the display up, with a password
    /// made up for the occasion.
    pub async fn open_setup_network(&self) -> Result<SetupNetwork, WifiError> {
        let network = SetupNetwork {
            name: SETUP_NETWORK_NAME.to_string(),
            password: Secret::new(made_up_password()),
            address: SETUP_NETWORK_ADDRESS.to_string(),
        };
        match self {
            Self::ReadOnly => Err(WifiError::NotOnThisComputer),
            Self::Sample(sample) => {
                let mut sample = sample.lock().map_err(|_| WifiError::NoService)?;
                sample.setup_network_open = true;
                for (network, _) in &mut sample.in_range {
                    network.in_use = false;
                }
                Ok(network)
            }
            Self::NetworkManager => {
                // nmcli has no way to take a hotspot's password on standard input. This one
                // is made up for a network that lasts minutes and is shown on the screen
                // anyway, so passing it as an argument gives nothing away.
                nmcli(
                    &[
                        "device",
                        "wifi",
                        "hotspot",
                        "con-name",
                        "homeview-setup",
                        "ssid",
                        SETUP_NETWORK_NAME,
                        "password",
                        network.password.expose(),
                    ],
                    None,
                    30,
                )
                .await?;
                Ok(network)
            }
        }
    }

    /// Closes the setup network again.
    pub async fn close_setup_network(&self) -> Result<(), WifiError> {
        match self {
            Self::ReadOnly => Err(WifiError::NotOnThisComputer),
            Self::Sample(sample) => {
                sample
                    .lock()
                    .map_err(|_| WifiError::NoService)?
                    .setup_network_open = false;
                Ok(())
            }
            Self::NetworkManager => {
                let _ = nmcli(&["connection", "down", "homeview-setup"], None, 15).await;
                nmcli(&["connection", "delete", "id", "homeview-setup"], None, 15)
                    .await
                    .map(|_| ())
            }
        }
    }
}

/// Eight digits, different every time. Digits only, so it can be typed if the QR code
/// cannot be scanned.
fn made_up_password() -> String {
    made_up_digits(SHORTEST_PASSWORD)
}

/// `count` digits (at most 18) that cannot be guessed from the last ones.
pub(crate) fn made_up_digits(count: usize) -> String {
    use std::hash::{BuildHasher, Hasher};
    let mut hasher = std::collections::hash_map::RandomState::new().build_hasher();
    hasher.write_u128(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos()),
    );
    let count = count.clamp(1, 18);
    let number = hasher.finish() % 10_u64.pow(count as u32);
    format!("{number:0count$}")
}

/// The address other devices on the network reach this one at, if it is on a network.
pub fn local_address() -> Option<String> {
    // No data is sent: connecting a UDP socket only makes the system pick the route.
    let socket = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    socket.connect("192.0.2.1:9").ok()?;
    let address = socket.local_addr().ok()?.ip();
    (!address.is_loopback() && !address.is_unspecified()).then(|| address.to_string())
}

async fn nmcli(arguments: &[&str], typed: Option<&str>, seconds: u64) -> Result<String, WifiError> {
    run("nmcli", arguments, typed, seconds).await
}

/// Runs a command, typing `typed` into it if given, and returns what it printed. A failure
/// is turned into its reason; what was typed is never part of it.
async fn run(
    program: &str,
    arguments: &[&str],
    typed: Option<&str>,
    seconds: u64,
) -> Result<String, WifiError> {
    let mut child = Command::new(program)
        .args(arguments)
        .stdin(if typed.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(|_| WifiError::NoService)?;
    if let (Some(typed), Some(mut stdin)) = (typed, child.stdin.take()) {
        let _ = stdin.write_all(typed.as_bytes()).await;
        let _ = stdin.shutdown().await;
    }
    let output = tokio::time::timeout(Duration::from_secs(seconds), child.wait_with_output())
        .await
        .map_err(|_| WifiError::TimedOut)?
        .map_err(|_| WifiError::NoService)?;
    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).to_string())
    } else {
        let printed = format!(
            "{}\n{}",
            String::from_utf8_lossy(&output.stderr),
            String::from_utf8_lossy(&output.stdout)
        );
        Err(explain_failure(printed.trim()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_password_never_prints_itself() {
        let password = Secret::new("correct horse battery");
        assert_eq!(format!("{password:?}"), "Secret(hidden)");
        let network = SetupNetwork {
            name: "x".into(),
            password,
            address: "y".into(),
        };
        assert!(!format!("{network:?}").contains("horse"));
        // Nor does a reason for failure repeat what was typed.
        for error in [WifiError::WrongPassword, WifiError::PasswordTooShort] {
            assert!(!error.to_string().contains("horse"));
        }
    }

    #[test]
    fn terse_lines_split_on_colons_but_not_escaped_ones() {
        assert_eq!(split_terse("*:78:WPA2:Home"), ["*", "78", "WPA2", "Home"]);
        assert_eq!(
            split_terse(" :40::Cafe\\: Free"),
            [" ", "40", "", "Cafe: Free"]
        );
        assert_eq!(split_terse("a\\\\b:c"), ["a\\b", "c"]);
        assert_eq!(split_terse(""), [""]);
    }

    /// What `nmcli -t -f IN-USE,SIGNAL,SECURITY,SSID device wifi list` prints.
    const LIST: &str = "\
 :62:WPA2:Kuypers Guests
*:81:WPA2:Kuypers Home
 :74:WPA2:Kuypers Home
 :33::Cafe\\: Free WiFi \u{2615}
 :55:WPA1 WPA2:
 :12:WPA3:Verweg
 :44:--:Open By Dashes
garbage";

    #[test]
    fn the_network_list_is_read_merged_and_ordered() {
        let networks = parse_network_list(LIST);
        let names: Vec<&str> = networks.iter().map(|n| n.name.as_str()).collect();
        // Connected first, then by strength. The hidden network and the garbage are gone,
        // and the two access points of one network count once, at the stronger signal.
        assert_eq!(
            names,
            [
                "Kuypers Home",
                "Kuypers Guests",
                "Open By Dashes",
                "Cafe: Free WiFi \u{2615}",
                "Verweg"
            ]
        );
        assert!(networks[0].in_use && networks[0].signal == 81 && networks[0].secured);
        assert!(!networks[1].in_use);
        assert!(!networks[2].secured && !networks[3].secured);
        assert!(networks[4].secured);
        assert!(parse_network_list("").is_empty());
    }

    #[test]
    fn devices_and_addresses_are_read() {
        let devices =
            "wlan0:wifi:connected:Kuypers Home\neth0:ethernet:unavailable:\nlo:loopback:unmanaged:";
        assert_eq!(parse_devices(devices), (Some("wlan0".to_string()), false));
        let wired = "eth0:ethernet:connected:Wired connection 1\nlo:loopback:unmanaged:";
        assert_eq!(parse_devices(wired), (None, true));

        assert_eq!(
            parse_address("IP4.ADDRESS[1]:192.168.1.23/24\nIP4.ADDRESS[2]:10.0.0.2/8"),
            Some("192.168.1.23".to_string())
        );
        assert_eq!(parse_address(""), None);
    }

    #[test]
    fn failures_are_explained_in_words() {
        let cases = [
            ("Error: Connection activation failed: (7) Secrets were required, but not provided.", WifiError::WrongPassword),
            ("Error: 802-11-wireless-security.psk: property is invalid", WifiError::WrongPassword),
            ("Error: No network with SSID 'Nowhere' found.", WifiError::NotFound),
            ("Error: Failed to add/activate new connection: Not authorized to control networking.", WifiError::NotAllowed),
            ("Error: No Wi-Fi device found.", WifiError::NoRadio),
            ("Error: Timeout 90 sec expired.", WifiError::TimedOut),
            ("Error: NetworkManager is not running.", WifiError::NoService),
            ("Error: something new\nTry 'nmcli --help'.", WifiError::Other("something new".to_string())),
        ];
        for (printed, expected) in &cases {
            assert_eq!(&explain_failure(printed), expected, "{printed}");
        }
        for (_, error) in cases {
            assert!(error.to_string().ends_with('.') || matches!(error, WifiError::Other(_)));
        }
    }

    #[test]
    fn the_connection_on_windows_is_read_whatever_the_language() {
        let english = "    Name                   : Wi-Fi\n    State                  : connected\n    SSID                   : Kuypers Home\n    BSSID                  : aa:bb:cc:dd:ee:ff\n    Signal                 : 87%\n";
        let dutch = "    Naam                   : Wi-Fi\n    Status                 : verbonden\n    SSID                   : Kuypers Home\n    BSSID                  : aa:bb:cc:dd:ee:ff\n    Signaal                : 64%\n";
        for (text, signal) in [(english, 87), (dutch, 64)] {
            let network = parse_windows_connection(text).unwrap();
            assert_eq!(
                (network.name.as_str(), network.signal),
                ("Kuypers Home", signal)
            );
        }
        assert_eq!(parse_windows_connection("    State : disconnected\n"), None);
    }

    #[test]
    fn a_qr_code_for_a_network_escapes_awkward_characters() {
        assert_eq!(
            qr_text("Homeview Setup", Some(&Secret::new("12345678"))),
            "WIFI:T:WPA;S:Homeview Setup;P:12345678;;"
        );
        assert_eq!(
            qr_text("Cafe; \"Free\"", Some(&Secret::new("a:b\\c,d"))),
            "WIFI:T:WPA;S:Cafe\\; \\\"Free\\\";P:a\\:b\\\\c\\,d;;"
        );
        assert_eq!(qr_text("Open", None), "WIFI:T:nopass;S:Open;;");
    }

    #[test]
    fn signal_is_shown_as_one_to_three_bars() {
        assert_eq!(
            [bars(0), bars(39), bars(40), bars(69), bars(70), bars(100)],
            [1, 1, 2, 2, 3, 3]
        );
    }

    #[test]
    fn made_up_passwords_are_long_enough_and_differ() {
        let first = made_up_password();
        assert_eq!(first.len(), SHORTEST_PASSWORD);
        assert!(first.chars().all(|c| c.is_ascii_digit()));
        assert!((0..20).any(|_| made_up_password() != first));
    }

    fn sample() -> Wifi {
        Wifi::for_this_device(true)
    }

    #[tokio::test]
    async fn joining_checks_the_password_and_moves_the_connection() {
        let wifi = sample();
        let before = wifi.status(false).await.unwrap();
        assert_eq!(before.connected().unwrap().name, "Kuypers Home");
        assert!(before.online() && before.manageable);

        // Too short to be a password at all: refused before anything is tried.
        assert_eq!(
            wifi.join("Kuypers Guests", Some(&Secret::new("short")), false)
                .await,
            Err(WifiError::PasswordTooShort)
        );
        assert_eq!(
            wifi.join("Kuypers Guests", Some(&Secret::new("not-the-one")), false)
                .await,
            Err(WifiError::WrongPassword)
        );
        // A failed attempt leaves the display where it was.
        assert_eq!(
            wifi.status(false).await.unwrap().connected().unwrap().name,
            "Kuypers Home"
        );

        wifi.join("Kuypers Guests", Some(&Secret::new("welcome-in")), false)
            .await
            .unwrap();
        let after = wifi.status(false).await.unwrap();
        assert_eq!(after.connected().unwrap().name, "Kuypers Guests");
        assert_eq!(
            after.networks[0].name, "Kuypers Guests",
            "the connected one is listed first"
        );

        // An open network needs no password; one that is not there cannot be joined.
        wifi.join("Cafe Hoek Free WiFi", None, false).await.unwrap();
        assert_eq!(
            wifi.join("Vanished", Some(&Secret::new("whatever-it-was")), false)
                .await,
            Err(WifiError::NotFound)
        );
    }

    #[tokio::test]
    async fn forgetting_and_switching_off_disconnect() {
        let wifi = sample();
        wifi.forget("Kuypers Home").await.unwrap();
        let forgotten = wifi.status(false).await.unwrap();
        assert_eq!(forgotten.connected(), None);
        assert!(!forgotten.online() && forgotten.address.is_none());
        assert_eq!(forgotten.networks.len(), 4, "it is still in range");

        wifi.set_enabled(false).await.unwrap();
        let off = wifi.status(false).await.unwrap();
        assert!(!off.enabled && off.networks.is_empty());
        wifi.set_enabled(true).await.unwrap();
        assert_eq!(wifi.status(false).await.unwrap().networks.len(), 4);
    }

    #[tokio::test]
    async fn the_setup_network_takes_the_radio_until_the_display_joins_something() {
        let wifi = sample();
        let setup = wifi.open_setup_network().await.unwrap();
        assert_eq!(setup.name, SETUP_NETWORK_NAME);
        assert_eq!(setup.password.len(), SHORTEST_PASSWORD);
        // While it is open the display is on no other network.
        assert!(!wifi.status(false).await.unwrap().online());

        // The phone sends a wrong password: the display stays in setup.
        assert_eq!(
            wifi.join("Kuypers Home", Some(&Secret::new("wrong-wrong")), false)
                .await,
            Err(WifiError::WrongPassword)
        );
        assert!(!wifi.status(false).await.unwrap().online());

        // The right one: the setup network closes and the display is online.
        wifi.join("Kuypers Home", Some(&Secret::new("sample-password")), false)
            .await
            .unwrap();
        assert_eq!(
            wifi.status(false).await.unwrap().connected().unwrap().name,
            "Kuypers Home"
        );

        // Opening and closing it without joining anything leaves the display offline.
        wifi.open_setup_network().await.unwrap();
        wifi.close_setup_network().await.unwrap();
        let closed = wifi.status(false).await.unwrap();
        assert!(!closed.online() && closed.networks.len() == 4);
    }

    #[tokio::test]
    async fn another_computer_is_shown_but_never_changed() {
        let wifi = Wifi::ReadOnly;
        for result in [
            wifi.join("Any", None, false).await,
            wifi.forget("Any").await,
            wifi.set_enabled(false).await,
            wifi.close_setup_network().await,
        ] {
            assert_eq!(result, Err(WifiError::NotOnThisComputer));
        }
        assert!(matches!(
            wifi.open_setup_network().await,
            Err(WifiError::NotOnThisComputer)
        ));
    }
}
