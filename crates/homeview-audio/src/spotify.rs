use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SpotifyPlayContextRequest {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub context_uri: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub uris: Option<Vec<String>>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SpotifyDevicesResponse {
    pub devices: Vec<SpotifyConnectDevice>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SpotifyConnectDevice {
    pub id: Option<String>,
    pub name: String,
    pub is_active: bool,
    pub volume_percent: Option<u8>,
}

pub struct SpotifyConnectClient {
    http: reqwest::Client,
}

impl SpotifyConnectClient {
    pub fn new() -> Self {
        Self {
            http: reqwest::Client::new(),
        }
    }

    /// Transfers or starts playback of a Spotify playlist/track URI directly on the Sonos Connect device.
    pub async fn play_on_device(
        &self,
        access_token: &str,
        device_id: &str,
        uri: &str,
    ) -> anyhow::Result<()> {
        let body = if uri.contains(":track:") {
            SpotifyPlayContextRequest {
                context_uri: None,
                uris: Some(vec![uri.to_string()]),
            }
        } else {
            SpotifyPlayContextRequest {
                context_uri: Some(uri.to_string()),
                uris: None,
            }
        };

        let url = format!("https://api.spotify.com/v1/me/player/play?device_id={device_id}");
        self.http
            .put(url)
            .bearer_auth(access_token)
            .json(&body)
            .send()
            .await?
            .error_for_status()?;
        Ok(())
    }
}

impl Default for SpotifyConnectClient {
    fn default() -> Self {
        Self::new()
    }
}
