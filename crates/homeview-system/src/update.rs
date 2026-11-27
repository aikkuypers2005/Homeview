//! Software updates from GitHub Releases.
//!
//! There are two channels. A release whose version has a suffix (`0.3.0-beta.1`) is
//! Experimental; one without (`0.2.0`) is Stable. The display asks GitHub for the releases of
//! one repository, offers what is newer than the version it is running, and installs a
//! download only after its checksum and its signature have been checked.
//!
//! Installing keeps the running program as a spare. A small script that runs before the
//! program each time the service starts (`deploy/homeview-guard.sh`) puts the spare back if
//! the new one fails to stay up; this module leaves it the notes it needs and reads the ones
//! it leaves.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Duration;

use chrono::{NaiveDateTime, Timelike};
use homeview_i18n::{tr, trf};
use semver::Version;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// The file a release must carry for this kind of device, compressed with gzip. Its checksum
/// is in a file with `.sha256` added to the name, its signature in one with `.minisig` added.
pub const ASSET_NAME: &str = "homeview-aarch64.gz";
/// A Stable update is installed in the night only once it has been known for this long.
pub const NIGHT_INSTALL_AFTER: Duration = Duration::from_secs(24 * 60 * 60);
/// The night install waits until the screen has been left alone for this long.
pub const NIGHT_INSTALL_IDLE: Duration = Duration::from_secs(10 * 60);
/// The night install is tried for this many hours from the chosen hour, then left for the
/// next night.
pub const NIGHT_INSTALL_WINDOW_HOURS: u32 = 3;
/// Whether Stable updates install themselves when nobody has chosen either way. A later
/// version can change this without overriding anyone who did choose.
pub const AUTOMATIC_BY_DEFAULT: bool = false;

/// Why an update could not be checked for, fetched or installed, in words for the screen.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum UpdateError {
    #[error(
        "{}",
        tr("This copy of Homeview does not know where its updates come from.")
    )]
    NotSetUp,
    #[error(
        "{}",
        tr("GitHub could not be reached. Check the network and try again.")
    )]
    Unreachable,
    #[error(
        "{}",
        tr("GitHub has no public project by the name Homeview was given for its updates.")
    )]
    NoSuchProject,
    #[error(
        "{}",
        tr("GitHub is not answering this network for the moment. Try again in an hour.")
    )]
    AskedTooOften,
    #[error("{}", tr("GitHub answered in a way Homeview did not understand."))]
    BadAnswer,
    #[error("{}", tr("This release has no version for this kind of device."))]
    NoBuildForThisDevice,
    #[error("{}", tr("The download stopped before it was complete. Try again."))]
    DownloadIncomplete,
    #[error(
        "{}",
        tr("The download does not match its checksum, so it was not installed.")
    )]
    ChecksumMismatch,
    #[error("{}", tr("This copy of Homeview was built without a signing key, so it cannot check an update and will not install one."))]
    KeyNotSetUp,
    #[error("{}", tr("This release is not signed, so it was not installed."))]
    SignatureMissing,
    #[error(
        "{}",
        tr("This release is not signed with your key, so it was not installed.")
    )]
    SignatureWrong,
    #[error(
        "{}",
        tr("Updates are installed on the Raspberry Pi. This computer runs the version you build.")
    )]
    NotOnThisComputer,
    #[error("{}", trf!("The update could not be written to disk: {reason}", reason = .0))]
    Disk(String),
}

/// What GitHub's refusal means, from the number it answers with.
fn refusal(status: u16) -> UpdateError {
    match status {
        // A project that does not exist and one that is private look the same from outside.
        404 => UpdateError::NoSuchProject,
        // GitHub answers a limited number of questions an hour from one address.
        403 | 429 => UpdateError::AskedTooOften,
        _ => UpdateError::BadAnswer,
    }
}

/// Which of the two streams of releases a version belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Channel {
    Stable,
    Experimental,
}

/// The channel is decided by the version alone: a suffix means Experimental.
pub fn channel_of(version: &Version) -> Channel {
    if version.pre.is_empty() {
        Channel::Stable
    } else {
        Channel::Experimental
    }
}

/// The files of a release that this device installs from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Asset {
    pub url: String,
    pub size: u64,
    pub checksum_url: Option<String>,
    pub signature_url: Option<String>,
}

/// One published version.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Release {
    pub version: Version,
    pub channel: Channel,
    /// The title given to the release, or "Homeview 0.2.0" when it has none.
    pub name: String,
    /// What the publisher wrote about it.
    pub notes: String,
    /// When it was published, as GitHub gives it (`2026-11-26T12:00:00Z`).
    pub published: String,
    /// Absent when the release carries nothing for this kind of device.
    pub asset: Option<Asset>,
}

impl Release {
    /// True when everything needed to install it is there: the program, its checksum and
    /// its signature. A release is published a few minutes before its files are, and one
    /// without them is not worth telling anyone about.
    pub fn complete(&self) -> bool {
        self.asset
            .as_ref()
            .is_some_and(|asset| asset.checksum_url.is_some() && asset.signature_url.is_some())
    }
}

#[derive(Deserialize)]
struct RawRelease {
    tag_name: String,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    body: Option<String>,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    published_at: Option<String>,
    #[serde(default)]
    assets: Vec<RawAsset>,
}

#[derive(Deserialize)]
struct RawAsset {
    name: String,
    #[serde(default)]
    size: u64,
    browser_download_url: String,
}

/// Reads GitHub's list of releases. Drafts, and tags that are not version numbers, are left
/// out.
pub fn parse_releases(json: &str) -> Result<Vec<Release>, UpdateError> {
    let raw: Vec<RawRelease> = serde_json::from_str(json).map_err(|_| UpdateError::BadAnswer)?;
    Ok(raw
        .into_iter()
        .filter(|release| !release.draft)
        .filter_map(|release| {
            let version = Version::parse(release.tag_name.trim_start_matches('v')).ok()?;
            let find = |name: String| {
                release
                    .assets
                    .iter()
                    .find(|asset| asset.name == name)
                    .map(|asset| (asset.browser_download_url.clone(), asset.size))
            };
            let asset = find(ASSET_NAME.to_string()).map(|(url, size)| Asset {
                url,
                size,
                checksum_url: find(format!("{ASSET_NAME}.sha256")).map(|(url, _)| url),
                signature_url: find(format!("{ASSET_NAME}.minisig")).map(|(url, _)| url),
            });
            Some(Release {
                channel: channel_of(&version),
                name: release
                    .name
                    .filter(|name| !name.trim().is_empty())
                    .unwrap_or_else(|| format!("Homeview {version}")),
                notes: release.body.unwrap_or_default().trim().to_string(),
                published: release.published_at.unwrap_or_default(),
                asset,
                version,
            })
        })
        .collect())
}

/// What there is to offer a display running one version.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Offers {
    /// The newest Stable version that is newer than the running one.
    pub stable: Option<Release>,
    /// The newest Experimental version that is newer than the running one.
    pub experimental: Option<Release>,
    /// For a display running an Experimental version with no newer Stable one yet: the
    /// newest Stable version, to go back to.
    pub back_to_stable: Option<Release>,
}

/// Sorts `releases` into what a display running `running` should be offered. Releases
/// whose files are not all there yet are left out.
pub fn offers(running: &Version, releases: &[Release]) -> Offers {
    let newest = |channel: Channel, newer_only: bool| {
        releases
            .iter()
            .filter(|release| release.complete())
            .filter(|release| release.channel == channel)
            .filter(|release| !newer_only || release.version > *running)
            .max_by(|a, b| a.version.cmp(&b.version))
            .cloned()
    };
    let stable = newest(Channel::Stable, true);
    let back_to_stable = if channel_of(running) == Channel::Experimental && stable.is_none() {
        newest(Channel::Stable, false)
    } else {
        None
    };
    Offers {
        stable,
        experimental: newest(Channel::Experimental, true),
        back_to_stable,
    }
}

/// Whether Stable updates may install themselves: chosen on, chosen off, or never chosen.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum AutomaticUpdates {
    /// Nobody has touched the switch: follow the default of the running version.
    #[default]
    NotChosen,
    On,
    Off,
}

impl AutomaticUpdates {
    pub fn enabled(self) -> bool {
        match self {
            Self::NotChosen => AUTOMATIC_BY_DEFAULT,
            Self::On => true,
            Self::Off => false,
        }
    }

    pub fn chosen(on: bool) -> Self {
        if on {
            Self::On
        } else {
            Self::Off
        }
    }
}

/// Whether a Stable update first seen at `first_seen` should be installed now, at `now`
/// (both local time), on a display that has been untouched for `idle`.
///
/// It must have been known for a day, the hour must be within the night window that starts
/// at `install_hour`, and nobody may be using the display.
pub fn night_install_due(
    first_seen: NaiveDateTime,
    now: NaiveDateTime,
    idle: Duration,
    install_hour: u32,
) -> bool {
    let known_for = (now - first_seen).to_std().unwrap_or(Duration::ZERO);
    let install_hour = install_hour % 24;
    // Hours since the window opened, allowing for a window that crosses midnight.
    let into_window = (now.hour() + 24 - install_hour) % 24;
    known_for >= NIGHT_INSTALL_AFTER
        && into_window < NIGHT_INSTALL_WINDOW_HOURS
        && idle >= NIGHT_INSTALL_IDLE
}

/// Where an install has got to.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Progress {
    Downloading { received: u64, total: u64 },
    Verifying,
    Installing,
}

/// Asks GitHub about one repository and fetches its releases.
#[derive(Debug, Clone)]
pub struct UpdateClient {
    http: reqwest::Client,
    api_base: String,
    repository: String,
}

impl UpdateClient {
    /// `repository` is "owner/name". `running` is sent along so GitHub knows who is asking.
    pub fn new(repository: &str, running: &Version) -> Self {
        Self::with_api_base("https://api.github.com", repository, running)
    }

    /// As [`new`](Self::new), asking a different server (tests use a stand-in).
    pub fn with_api_base(api_base: &str, repository: &str, running: &Version) -> Self {
        let http = reqwest::Client::builder()
            .user_agent(format!("Homeview/{running}"))
            .connect_timeout(Duration::from_secs(10))
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        Self {
            http,
            api_base: api_base.trim_end_matches('/').to_string(),
            repository: repository.trim().trim_matches('/').to_string(),
        }
    }

    /// The published releases, newest first as GitHub lists them.
    pub async fn releases(&self) -> Result<Vec<Release>, UpdateError> {
        if self.repository.is_empty() {
            return Err(UpdateError::NotSetUp);
        }
        let url = format!(
            "{}/repos/{}/releases?per_page=30",
            self.api_base, self.repository
        );
        let response = self
            .http
            .get(url)
            .header("Accept", "application/vnd.github+json")
            .timeout(Duration::from_secs(20))
            .send()
            .await
            .map_err(|_| UpdateError::Unreachable)?;
        if !response.status().is_success() {
            return Err(refusal(response.status().as_u16()));
        }
        let body = response
            .text()
            .await
            .map_err(|_| UpdateError::Unreachable)?;
        parse_releases(&body)
    }

    async fn fetch(
        &self,
        url: &str,
        mut progress: impl FnMut(u64),
    ) -> Result<Vec<u8>, UpdateError> {
        let mut response = self
            .http
            .get(url)
            .timeout(Duration::from_secs(15 * 60))
            .send()
            .await
            .map_err(|_| UpdateError::Unreachable)?;
        if !response.status().is_success() {
            return Err(UpdateError::BadAnswer);
        }
        let expected = response.content_length();
        let mut bytes = Vec::new();
        loop {
            match response.chunk().await {
                Ok(Some(chunk)) => {
                    bytes.extend_from_slice(&chunk);
                    progress(bytes.len() as u64);
                }
                Ok(None) => break,
                Err(_) => return Err(UpdateError::DownloadIncomplete),
            }
        }
        if expected.is_some_and(|expected| expected != bytes.len() as u64) {
            return Err(UpdateError::DownloadIncomplete);
        }
        Ok(bytes)
    }

    /// Downloads `release`, checks it, and unpacks the program into `into`. Nothing is
    /// written unless the checksum matches and the signature was made with `public_key`.
    pub async fn download(
        &self,
        release: &Release,
        public_key: &str,
        into: &Path,
        mut progress: impl FnMut(Progress),
    ) -> Result<(), UpdateError> {
        let asset = release
            .asset
            .as_ref()
            .ok_or(UpdateError::NoBuildForThisDevice)?;
        if public_key.trim().is_empty() {
            return Err(UpdateError::KeyNotSetUp);
        }
        let signature_url = asset
            .signature_url
            .as_ref()
            .ok_or(UpdateError::SignatureMissing)?;
        let checksum_url = asset
            .checksum_url
            .as_ref()
            .ok_or(UpdateError::ChecksumMismatch)?;

        let total = asset.size;
        let packed = self
            .fetch(&asset.url, |received| {
                progress(Progress::Downloading { received, total });
            })
            .await?;
        if total > 0 && packed.len() as u64 != total {
            return Err(UpdateError::DownloadIncomplete);
        }

        progress(Progress::Verifying);
        let checksum = self.fetch(checksum_url, |_| {}).await?;
        let signature = self.fetch(signature_url, |_| {}).await?;
        verify_checksum(&packed, &String::from_utf8_lossy(&checksum))?;
        verify_signature(&packed, &String::from_utf8_lossy(&signature), public_key)?;

        let mut program = Vec::new();
        flate2::read::GzDecoder::new(&packed[..])
            .read_to_end(&mut program)
            .map_err(|_| UpdateError::ChecksumMismatch)?;
        std::fs::write(into, program).map_err(|err| UpdateError::Disk(err.to_string()))
    }
}

/// Checks `bytes` against the contents of a `.sha256` file ("<hex>  name").
pub fn verify_checksum(bytes: &[u8], checksum_file: &str) -> Result<(), UpdateError> {
    let wanted = checksum_file
        .split_whitespace()
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    let actual: String = Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    if wanted.len() == 64 && wanted == actual {
        Ok(())
    } else {
        Err(UpdateError::ChecksumMismatch)
    }
}

/// The key itself out of what may be a whole key file: the last line that is neither empty
/// nor a comment (`untrusted comment: ...` as minisign writes them, or `# ...`). Empty when
/// there is none.
pub fn key_line(text: &str) -> &str {
    text.lines()
        .map(str::trim)
        .rfind(|line| {
            !line.is_empty() && !line.starts_with("untrusted comment") && !line.starts_with('#')
        })
        .unwrap_or_default()
}

/// `owner/name` out of a GitHub address such as `https://github.com/owner/name.git`.
pub fn repository_of(address: &str) -> Option<String> {
    let path = address.trim().split("github.com").nth(1)?;
    let mut parts = path
        .trim_start_matches([':', '/'])
        .trim_end_matches('/')
        .trim_end_matches(".git")
        .split('/');
    let (owner, name) = (parts.next()?, parts.next()?);
    (!owner.is_empty() && !name.is_empty() && parts.next().is_none())
        .then(|| format!("{owner}/{name}"))
}

/// Checks that `signature_file` (a minisign signature) was made over `bytes` with the
/// private half of `public_key`.
pub fn verify_signature(
    bytes: &[u8],
    signature_file: &str,
    public_key: &str,
) -> Result<(), UpdateError> {
    let key = minisign_verify::PublicKey::from_base64(key_line(public_key))
        .map_err(|_| UpdateError::KeyNotSetUp)?;
    let signature = minisign_verify::Signature::decode(signature_file)
        .map_err(|_| UpdateError::SignatureWrong)?;
    key.verify(bytes, &signature, false)
        .map_err(|_| UpdateError::SignatureWrong)
}

// ---- Putting a new program in place --------------------------------------------------------

/// The files involved in swapping the program. All sit beside the program itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstallPaths {
    /// The program that is running.
    pub program: PathBuf,
    /// Where a download is unpacked before it is checked into place.
    pub incoming: PathBuf,
    /// The version that was running before the last update: the spare.
    pub previous: PathBuf,
    /// Present from an install until the new version has stayed up: "from to".
    pub pending: PathBuf,
    /// How many times the service has started since the install; kept by the guard script.
    pub attempts: PathBuf,
    /// Left by the guard script when it has put the spare back: the version it removed.
    pub rolled_back: PathBuf,
}

impl InstallPaths {
    /// The paths for a program at `program`.
    pub fn beside(program: &Path) -> Self {
        let folder = program.parent().unwrap_or(Path::new("."));
        let with = |suffix: &str| {
            let mut name = program.file_name().unwrap_or_default().to_os_string();
            name.push(suffix);
            folder.join(name)
        };
        Self {
            program: program.to_path_buf(),
            incoming: with(".new"),
            previous: with(".previous"),
            pending: folder.join("update-pending"),
            attempts: folder.join("update-attempts"),
            rolled_back: folder.join("update-rolled-back"),
        }
    }
}

/// Whether this build can replace itself: only the Raspberry Pi build does.
pub fn can_install_here() -> bool {
    cfg!(all(target_os = "linux", target_arch = "aarch64"))
}

/// Puts the unpacked download at `paths.incoming` in place of the running program, keeping
/// the running one as the spare. The caller then exits so the service starts the new one.
pub fn install(paths: &InstallPaths, from: &Version, to: &Version) -> Result<(), UpdateError> {
    let disk = |err: std::io::Error| UpdateError::Disk(err.to_string());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&paths.incoming, std::fs::Permissions::from_mode(0o755))
            .map_err(disk)?;
    }
    let _ = std::fs::remove_file(&paths.previous);
    std::fs::rename(&paths.program, &paths.previous).map_err(disk)?;
    if let Err(err) = std::fs::rename(&paths.incoming, &paths.program) {
        // Put the running program back rather than leave the display with none.
        let _ = std::fs::rename(&paths.previous, &paths.program);
        return Err(disk(err));
    }
    let _ = std::fs::remove_file(&paths.attempts);
    let _ = std::fs::remove_file(&paths.rolled_back);
    std::fs::write(&paths.pending, format!("{from} {to}\n")).map_err(disk)
}

/// How the last update ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdateOutcome {
    /// The new version has stayed up.
    Updated(String),
    /// The new version would not stay up; the spare was put back.
    RolledBack(String),
}

/// Call when the program has been up long enough to count as working. If an update was
/// waiting to be confirmed, confirms it and says which version it was.
pub fn confirm_healthy(paths: &InstallPaths) -> Option<UpdateOutcome> {
    let note = std::fs::read_to_string(&paths.pending).ok()?;
    let _ = std::fs::remove_file(&paths.pending);
    let _ = std::fs::remove_file(&paths.attempts);
    let to = note.split_whitespace().nth(1)?.to_string();
    Some(UpdateOutcome::Updated(to))
}

/// Call at start. If the guard script put the spare back since the last run, says which
/// version it removed, once.
pub fn rolled_back(paths: &InstallPaths) -> Option<UpdateOutcome> {
    let note = std::fs::read_to_string(&paths.rolled_back).ok()?;
    let _ = std::fs::remove_file(&paths.rolled_back);
    Some(UpdateOutcome::RolledBack(note.trim().to_string()))
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::io::Write;
    use std::sync::Arc;

    use chrono::NaiveDate;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    use super::*;

    fn version(text: &str) -> Version {
        Version::parse(text).unwrap()
    }

    fn release(text: &str) -> Release {
        let version = version(text);
        Release {
            channel: channel_of(&version),
            name: format!("Homeview {version}"),
            notes: String::new(),
            published: String::new(),
            asset: Some(Asset {
                url: "https://x/a".to_string(),
                size: 1,
                checksum_url: Some("https://x/a.sha".to_string()),
                signature_url: Some("https://x/a.sig".to_string()),
            }),
            version,
        }
    }

    // ---- Reading GitHub's answer and sorting it into channels ----

    const ANSWER: &str = r#"[
        {"tag_name": "v0.3.0-beta.2", "name": "", "body": "Trying the new sky.", "draft": false,
         "prerelease": true, "published_at": "2026-12-02T10:00:00Z",
         "assets": [{"name": "homeview-aarch64.gz", "size": 42, "browser_download_url": "https://x/a.gz"},
                    {"name": "homeview-aarch64.gz.sha256", "size": 90, "browser_download_url": "https://x/a.sha"},
                    {"name": "homeview-aarch64.gz.minisig", "size": 300, "browser_download_url": "https://x/a.sig"}]},
        {"tag_name": "v0.2.0", "name": "Lights everywhere", "body": "  All lights on one card.\n", "draft": false,
         "prerelease": false, "published_at": "2026-12-01T10:00:00Z", "assets": []},
        {"tag_name": "v0.9.0", "draft": true, "assets": []},
        {"tag_name": "nightly", "draft": false, "assets": []},
        {"tag_name": "v0.1.0", "draft": false, "assets": []}
    ]"#;

    #[test]
    fn releases_are_read_and_sorted_into_channels_by_their_version() {
        let releases = parse_releases(ANSWER).unwrap();
        // The draft and the tag that is not a version are left out.
        let versions: Vec<String> = releases.iter().map(|r| r.version.to_string()).collect();
        assert_eq!(versions, ["0.3.0-beta.2", "0.2.0", "0.1.0"]);

        let beta = &releases[0];
        assert_eq!(beta.channel, Channel::Experimental);
        assert_eq!(
            beta.name, "Homeview 0.3.0-beta.2",
            "an empty title gets a plain one"
        );
        let asset = beta.asset.as_ref().unwrap();
        assert_eq!((asset.url.as_str(), asset.size), ("https://x/a.gz", 42));
        assert_eq!(asset.checksum_url.as_deref(), Some("https://x/a.sha"));
        assert_eq!(asset.signature_url.as_deref(), Some("https://x/a.sig"));

        let stable = &releases[1];
        assert_eq!(stable.channel, Channel::Stable);
        assert_eq!(stable.name, "Lights everywhere");
        assert_eq!(stable.notes, "All lights on one card.");
        assert_eq!(
            stable.asset, None,
            "nothing for this device in that release"
        );

        assert_eq!(
            parse_releases("{\"message\": \"Not Found\"}"),
            Err(UpdateError::BadAnswer)
        );
        assert_eq!(parse_releases("<html>"), Err(UpdateError::BadAnswer));
    }

    #[test]
    fn each_channel_offers_only_its_own_newer_versions() {
        let releases = [
            release("0.1.0"),
            release("0.2.0"),
            release("0.2.1"),
            release("0.3.0-beta.1"),
            release("0.3.0-beta.2"),
        ];

        // On an old Stable version: the newest Stable, and separately the newest Experimental.
        let on_old = offers(&version("0.1.0"), &releases);
        assert_eq!(on_old.stable.unwrap().version, version("0.2.1"));
        assert_eq!(
            on_old.experimental.unwrap().version,
            version("0.3.0-beta.2")
        );
        assert_eq!(on_old.back_to_stable, None);

        // Up to date on Stable: nothing to install there; Experimental is still on its tab.
        let current = offers(&version("0.2.1"), &releases);
        assert_eq!(current.stable, None);
        assert_eq!(
            current.experimental.unwrap().version,
            version("0.3.0-beta.2")
        );

        // Running an Experimental version: no Stable is newer, so the way back is offered.
        let on_beta = offers(&version("0.3.0-beta.2"), &releases);
        assert_eq!(on_beta.stable, None);
        assert_eq!(on_beta.experimental, None);
        assert_eq!(on_beta.back_to_stable.unwrap().version, version("0.2.1"));

        // Once the finished 0.3.0 is out it is simply the next Stable update.
        let mut later = releases.to_vec();
        later.push(release("0.3.0"));
        let finished = offers(&version("0.3.0-beta.2"), &later);
        assert_eq!(finished.stable.unwrap().version, version("0.3.0"));
        assert_eq!(finished.back_to_stable, None);
    }

    #[test]
    fn a_release_whose_files_are_still_on_their_way_is_not_offered() {
        let complete = release("0.2.0");
        // Published, with nothing uploaded yet.
        let mut empty = release("0.3.0");
        empty.asset = None;
        // The program is there; its signature is not.
        let mut unsigned = release("0.4.0");
        unsigned.asset.as_mut().unwrap().signature_url = None;
        let mut unchecked = release("0.5.0");
        unchecked.asset.as_mut().unwrap().checksum_url = None;
        assert!(complete.complete());
        assert!(!empty.complete() && !unsigned.complete() && !unchecked.complete());

        let found = offers(&version("0.1.0"), &[complete, empty, unsigned, unchecked]);
        assert_eq!(found.stable.unwrap().version, version("0.2.0"));
    }

    #[test]
    fn the_key_and_the_repository_are_found_in_what_they_are_written_in() {
        assert_eq!(key_line("RWabc"), "RWabc");
        assert_eq!(
            key_line("untrusted comment: minisign public key\nRWabc\n"),
            "RWabc"
        );
        assert_eq!(key_line("# what this file is\n#\n  RWabc  \n\n"), "RWabc");
        assert_eq!(key_line("# nothing here yet\n"), "");
        assert_eq!(key_line(""), "");

        for address in [
            "https://github.com/someone/homeview",
            "https://github.com/someone/homeview/",
            "https://github.com/someone/homeview.git",
            "git@github.com:someone/homeview.git",
            " http://www.github.com/someone/homeview ",
        ] {
            assert_eq!(
                repository_of(address).as_deref(),
                Some("someone/homeview"),
                "{address}"
            );
        }
        for address in [
            "",
            "https://github.com/",
            "https://github.com/someone",
            "https://example.com/someone/homeview",
            "https://github.com/someone/homeview/releases",
        ] {
            assert_eq!(repository_of(address), None, "{address}");
        }
    }

    // ---- When the night install happens ----

    fn at(day: u32, hour: u32, minute: u32) -> NaiveDateTime {
        NaiveDate::from_ymd_opt(2026, 12, day)
            .unwrap()
            .and_hms_opt(hour, minute, 0)
            .unwrap()
    }

    #[test]
    fn the_night_install_waits_a_day_for_the_small_hours_and_for_an_idle_screen() {
        let seen = at(1, 15, 0);
        let idle = Duration::from_secs(30 * 60);

        // The first night is too soon: it has not been known for a day.
        assert!(!night_install_due(seen, at(2, 2, 0), idle, 2));
        // A day has passed, but it is the afternoon.
        assert!(!night_install_due(seen, at(2, 15, 30), idle, 2));
        // The second night, at the hour: now.
        assert!(night_install_due(seen, at(3, 2, 0), idle, 2));
        assert!(night_install_due(seen, at(3, 4, 59), idle, 2));
        // Someone is using the display: wait.
        assert!(!night_install_due(
            seen,
            at(3, 2, 30),
            Duration::from_secs(60),
            2
        ));
        // Five o'clock: left for the next night.
        assert!(!night_install_due(seen, at(3, 5, 0), idle, 2));
        assert!(night_install_due(seen, at(4, 2, 10), idle, 2));
        // A window that crosses midnight works too.
        assert!(night_install_due(seen, at(3, 0, 30), idle, 23));
        assert!(!night_install_due(seen, at(3, 2, 30), idle, 23));
    }

    #[test]
    fn an_untouched_switch_follows_the_default_and_a_choice_is_kept() {
        assert_eq!(AutomaticUpdates::default(), AutomaticUpdates::NotChosen);
        assert_eq!(AutomaticUpdates::NotChosen.enabled(), AUTOMATIC_BY_DEFAULT);
        assert!(AutomaticUpdates::chosen(true).enabled());
        assert!(!AutomaticUpdates::chosen(false).enabled());
    }

    // ---- A stand-in for GitHub ----

    #[derive(Clone)]
    enum Reply {
        Body(Vec<u8>),
        Status(u16),
        /// Promises the whole body, sends only its first half, and hangs up.
        CutShort(Vec<u8>),
    }

    /// Serves `routes` on this computer and returns the address to ask.
    async fn stand_in(routes: HashMap<String, Reply>) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        let routes = Arc::new(routes);
        tokio::spawn(async move {
            while let Ok((mut socket, _)) = listener.accept().await {
                let routes = Arc::clone(&routes);
                tokio::spawn(async move {
                    let mut request = Vec::new();
                    let mut buffer = [0_u8; 1024];
                    while !request.windows(4).any(|window| window == b"\r\n\r\n") {
                        match socket.read(&mut buffer).await {
                            Ok(0) | Err(_) => return,
                            Ok(read) => request.extend_from_slice(&buffer[..read]),
                        }
                    }
                    let text = String::from_utf8_lossy(&request).to_string();
                    let path = text.split_whitespace().nth(1).unwrap_or("/");
                    let path = path.split('?').next().unwrap_or("/");
                    let (status, body, promised) = match routes.get(path) {
                        Some(Reply::Body(body)) => ("200 OK", body.clone(), body.len()),
                        Some(Reply::CutShort(body)) => {
                            ("200 OK", body[..body.len() / 2].to_vec(), body.len())
                        }
                        Some(Reply::Status(500)) => ("500 Internal Server Error", Vec::new(), 0),
                        _ => ("404 Not Found", Vec::new(), 0),
                    };
                    let head = format!(
                        "HTTP/1.1 {status}\r\nContent-Length: {promised}\r\nConnection: close\r\n\r\n"
                    );
                    let _ = socket.write_all(head.as_bytes()).await;
                    let _ = socket.write_all(&body).await;
                    let _ = socket.shutdown().await;
                });
            }
        });
        address
    }

    fn client(address: &str) -> UpdateClient {
        UpdateClient::with_api_base(address, "someone/homeview", &version("0.1.0"))
    }

    #[tokio::test]
    async fn asking_for_releases_copes_with_every_kind_of_answer() {
        let good = stand_in(HashMap::from([(
            "/repos/someone/homeview/releases".to_string(),
            Reply::Body(ANSWER.as_bytes().to_vec()),
        )]))
        .await;
        assert_eq!(client(&good).releases().await.unwrap().len(), 3);

        // The repository does not exist (or is private).
        assert_eq!(
            UpdateClient::with_api_base(&good, "someone/else", &version("0.1.0"))
                .releases()
                .await,
            Err(UpdateError::NoSuchProject)
        );

        let broken = stand_in(HashMap::from([(
            "/repos/someone/homeview/releases".to_string(),
            Reply::Status(500),
        )]))
        .await;
        assert_eq!(
            client(&broken).releases().await,
            Err(UpdateError::BadAnswer)
        );

        // Nothing is listening there at all.
        assert_eq!(
            client("http://127.0.0.1:9").releases().await,
            Err(UpdateError::Unreachable)
        );

        // No repository has been named.
        assert_eq!(
            UpdateClient::with_api_base(&good, "  ", &version("0.1.0"))
                .releases()
                .await,
            Err(UpdateError::NotSetUp)
        );
    }

    /// A program, packed, with its checksum and a signature made with a fresh key.
    struct Signed {
        program: Vec<u8>,
        packed: Vec<u8>,
        checksum: String,
        signature: String,
        public_key: String,
    }

    fn signed(program: &[u8]) -> Signed {
        let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        encoder.write_all(program).unwrap();
        let packed = encoder.finish().unwrap();
        let checksum: String = Sha256::digest(&packed)
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        let minisign::KeyPair { pk, sk } =
            minisign::KeyPair::generate_unencrypted_keypair().unwrap();
        let signature = minisign::sign(None, &sk, std::io::Cursor::new(&packed), None, None)
            .unwrap()
            .into_string();
        Signed {
            program: program.to_vec(),
            checksum: format!("{checksum}  {ASSET_NAME}\n"),
            packed,
            signature,
            public_key: pk.to_base64(),
        }
    }

    fn temp_folder(name: &str) -> PathBuf {
        let folder = std::env::temp_dir().join(format!(
            "homeview-update-test-{name}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        folder
    }

    /// A release whose three files are served by a stand-in as given.
    async fn served(
        packed: Reply,
        size: u64,
        checksum: &str,
        signature: Option<&str>,
    ) -> (UpdateClient, Release) {
        let mut routes = HashMap::from([
            ("/a.gz".to_string(), packed),
            (
                "/a.sha".to_string(),
                Reply::Body(checksum.as_bytes().to_vec()),
            ),
        ]);
        if let Some(signature) = signature {
            routes.insert(
                "/a.sig".to_string(),
                Reply::Body(signature.as_bytes().to_vec()),
            );
        }
        let address = stand_in(routes).await;
        let mut release = release("0.2.0");
        release.asset = Some(Asset {
            url: format!("{address}/a.gz"),
            size,
            checksum_url: Some(format!("{address}/a.sha")),
            signature_url: signature.map(|_| format!("{address}/a.sig")),
        });
        (client(&address), release)
    }

    #[tokio::test]
    async fn a_good_download_is_unpacked_and_reports_its_progress() {
        let files = signed(b"the new program, pretending");
        let folder = temp_folder("good");
        let into = folder.join("homeview.new");
        let (client, release) = served(
            Reply::Body(files.packed.clone()),
            files.packed.len() as u64,
            &files.checksum,
            Some(&files.signature),
        )
        .await;

        let mut steps = Vec::new();
        client
            .download(&release, &files.public_key, &into, |step| steps.push(step))
            .await
            .unwrap();

        assert_eq!(std::fs::read(&into).unwrap(), files.program);
        let total = files.packed.len() as u64;
        assert!(steps.contains(&Progress::Downloading {
            received: total,
            total
        }));
        assert_eq!(steps.last(), Some(&Progress::Verifying));
        let _ = std::fs::remove_dir_all(folder);
    }

    #[tokio::test]
    async fn nothing_is_written_when_anything_about_a_download_is_wrong() {
        let files = signed(b"the new program, pretending");
        let other = signed(b"the new program, pretending");
        let folder = temp_folder("faults");
        let into = folder.join("homeview.new");
        let size = files.packed.len() as u64;
        let whole = || Reply::Body(files.packed.clone());

        let attempt = |packed: Reply, checksum: String, signature: Option<String>, key: String| {
            let into = into.clone();
            async move {
                let (client, release) = served(packed, size, &checksum, signature.as_deref()).await;
                client.download(&release, &key, &into, |_| {}).await
            }
        };
        let (sum, sig, key) = (
            files.checksum.clone(),
            files.signature.clone(),
            files.public_key.clone(),
        );

        // Cut off half-way.
        assert_eq!(
            attempt(
                Reply::CutShort(files.packed.clone()),
                sum.clone(),
                Some(sig.clone()),
                key.clone()
            )
            .await,
            Err(UpdateError::DownloadIncomplete)
        );
        // The checksum belongs to something else.
        let wrong_sum = format!("{}  {ASSET_NAME}\n", "0".repeat(64));
        assert_eq!(
            attempt(whole(), wrong_sum, Some(sig.clone()), key.clone()).await,
            Err(UpdateError::ChecksumMismatch)
        );
        // Signed, but with somebody else's key.
        assert_eq!(
            attempt(
                whole(),
                sum.clone(),
                Some(other.signature.clone()),
                key.clone()
            )
            .await,
            Err(UpdateError::SignatureWrong)
        );
        assert_eq!(
            attempt(
                whole(),
                sum.clone(),
                Some(sig.clone()),
                other.public_key.clone()
            )
            .await,
            Err(UpdateError::SignatureWrong)
        );
        // Not signed at all.
        assert_eq!(
            attempt(whole(), sum.clone(), None, key.clone()).await,
            Err(UpdateError::SignatureMissing)
        );
        // The display has no key to check against.
        assert_eq!(
            attempt(whole(), sum.clone(), Some(sig.clone()), String::new()).await,
            Err(UpdateError::KeyNotSetUp)
        );
        // The release has nothing for this device.
        let mut nothing_here = release("0.2.0");
        nothing_here.asset = None;
        assert_eq!(
            client("http://127.0.0.1:9")
                .download(&nothing_here, &key, &into, |_| {})
                .await,
            Err(UpdateError::NoBuildForThisDevice)
        );

        assert!(!into.exists(), "none of those may leave a file behind");
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn a_key_can_be_given_bare_or_as_the_file_minisign_writes() {
        let files = signed(b"anything");
        let as_file = format!(
            "untrusted comment: minisign public key\n{}\n",
            files.public_key
        );
        assert_eq!(
            verify_signature(&files.packed, &files.signature, &as_file),
            Ok(())
        );
        assert_eq!(
            verify_signature(b"something else", &files.signature, &files.public_key),
            Err(UpdateError::SignatureWrong)
        );
        assert_eq!(
            verify_signature(&files.packed, &files.signature, "not a key"),
            Err(UpdateError::KeyNotSetUp)
        );
    }

    // ---- Swapping the program ----

    #[test]
    fn installing_keeps_a_spare_and_is_confirmed_once_the_new_version_stays_up() {
        let folder = temp_folder("install");
        let paths = InstallPaths::beside(&folder.join("homeview"));
        assert_eq!(paths.incoming, folder.join("homeview.new"));
        assert_eq!(paths.previous, folder.join("homeview.previous"));

        std::fs::write(&paths.program, "old").unwrap();
        std::fs::write(&paths.incoming, "new").unwrap();
        std::fs::write(&paths.attempts, "2").unwrap();

        install(&paths, &version("0.1.0"), &version("0.2.0")).unwrap();
        assert_eq!(std::fs::read_to_string(&paths.program).unwrap(), "new");
        assert_eq!(std::fs::read_to_string(&paths.previous).unwrap(), "old");
        assert_eq!(
            std::fs::read_to_string(&paths.pending).unwrap(),
            "0.1.0 0.2.0\n"
        );
        assert!(!paths.incoming.exists() && !paths.attempts.exists());

        // Up for a minute: the update is confirmed, once.
        assert_eq!(
            confirm_healthy(&paths),
            Some(UpdateOutcome::Updated("0.2.0".into()))
        );
        assert_eq!(confirm_healthy(&paths), None);
        assert!(!paths.pending.exists());
        // The spare stays, for going back by hand.
        assert!(paths.previous.exists());
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn a_roll_back_by_the_guard_is_reported_once() {
        let folder = temp_folder("rollback");
        let paths = InstallPaths::beside(&folder.join("homeview"));
        assert_eq!(rolled_back(&paths), None);
        // What the guard script leaves after putting the spare back.
        std::fs::write(&paths.rolled_back, "0.2.0\n").unwrap();
        assert_eq!(
            rolled_back(&paths),
            Some(UpdateOutcome::RolledBack("0.2.0".into()))
        );
        assert_eq!(rolled_back(&paths), None);
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn a_failed_swap_leaves_the_running_program_where_it_was() {
        let folder = temp_folder("failed-swap");
        let paths = InstallPaths::beside(&folder.join("homeview"));
        std::fs::write(&paths.program, "old").unwrap();
        // There is no download to put in place.
        assert!(matches!(
            install(&paths, &version("0.1.0"), &version("0.2.0")),
            Err(UpdateError::Disk(_))
        ));
        assert_eq!(std::fs::read_to_string(&paths.program).unwrap(), "old");
        assert!(!paths.pending.exists());
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn errors_read_as_sentences() {
        assert_eq!(refusal(404), UpdateError::NoSuchProject);
        assert_eq!(refusal(403), UpdateError::AskedTooOften);
        assert_eq!(refusal(429), UpdateError::AskedTooOften);
        assert_eq!(refusal(500), UpdateError::BadAnswer);
        for error in [
            UpdateError::NotSetUp,
            UpdateError::Unreachable,
            UpdateError::NoSuchProject,
            UpdateError::AskedTooOften,
            UpdateError::BadAnswer,
            UpdateError::KeyNotSetUp,
            UpdateError::ChecksumMismatch,
            UpdateError::SignatureWrong,
            UpdateError::NotOnThisComputer,
        ] {
            let text = error.to_string();
            assert!(text.ends_with('.') && text.len() > 30, "{text}");
        }
    }
}
