//! Keys and tokens that let Homeview talk to the owner's devices and accounts.
//!
//! These are not passwords: a Hue application key issued by the bridge, and Spotify OAuth tokens
//! issued by Spotify. They are kept apart from the readable setup details so that file can be
//! shared or inspected freely.

use std::path::Path;

use anyhow::Context;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OAuthTokens {
    pub access_token: String,
    pub refresh_token: String,
    pub expires_at_unix: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Secrets {
    pub hue_app_key: Option<String>,
    /// Identifies the owner's own Spotify developer app. Public, but only useful with the tokens.
    pub spotify_client_id: Option<String>,
    pub spotify_tokens: Option<OAuthTokens>,
}

impl Secrets {
    pub const DEFAULT_PATH: &'static str = "config/secrets.json";

    /// Loads the file, or returns empty secrets when it is missing or unreadable.
    pub fn load(path: &Path) -> Self {
        if !path.exists() {
            return Self::default();
        }
        match std::fs::read_to_string(path)
            .with_context(|| format!("reading {}", path.display()))
            .and_then(|raw| serde_json::from_str::<Self>(&raw).context("parsing secrets JSON"))
        {
            Ok(secrets) => secrets,
            Err(err) => {
                tracing::warn!("Could not load {}: {:#}", path.display(), err);
                Self::default()
            }
        }
    }

    /// Writes the file so only the current user can read it (on Linux), without ever leaving a
    /// half-written file behind.
    pub fn save(&self, path: &Path) -> anyhow::Result<()> {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)?;
            }
        }
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_string_pretty(self)?)?;
        restrict_to_owner(&tmp);
        std::fs::rename(&tmp, path)?;
        Ok(())
    }
}

#[cfg(unix)]
fn restrict_to_owner(path: &Path) {
    use std::os::unix::fs::PermissionsExt;
    if let Err(err) = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)) {
        tracing::warn!("Could not restrict {}: {err}", path.display());
    }
}

#[cfg(not(unix))]
fn restrict_to_owner(_path: &Path) {}
