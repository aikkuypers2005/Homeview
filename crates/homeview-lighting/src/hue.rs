use anyhow::Context;
use serde::{Deserialize, Serialize};

/// Converts Correlated Color Temperature in Kelvin (2000K..=6500K) to Hue CLIP v2 Mirek (153..=500).
pub fn kelvin_to_mirek(kelvin: u16) -> u16 {
    let clamped = kelvin.clamp(2000, 6500) as u32;
    (1_000_000 / clamped).clamp(153, 500) as u16
}

/// Converts sRGB `[u8; 3]` to CIE 1931 `(x, y)` color gamut coordinates used by Philips Hue CLIP v2.
pub fn rgb_to_cie_xy(rgb: [u8; 3]) -> (f32, f32) {
    let linearize = |c: u8| -> f32 {
        let v = c as f32 / 255.0;
        if v > 0.04045 {
            ((v + 0.055) / 1.055).powf(2.4)
        } else {
            v / 12.92
        }
    };

    let r = linearize(rgb[0]);
    let g = linearize(rgb[1]);
    let b = linearize(rgb[2]);

    // Wide RGB D65 conversion matrix recommended by Signify / Hue documentation
    let x = r * 0.664_511 + g * 0.154_324 + b * 0.162_028;
    let y = r * 0.283_881 + g * 0.668_433 + b * 0.047_685;
    let z = r * 0.000_088 + g * 0.072_310 + b * 0.986_039;

    let sum = x + y + z;
    if sum <= f32::EPSILON {
        (0.3127, 0.3290) // D65 neutral white fallback
    } else {
        ((x / sum).clamp(0.0, 1.0), (y / sum).clamp(0.0, 1.0))
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct HueLightPut {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub on: Option<HueOnState>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dimming: Option<HueDimmingState>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color_temperature: Option<HueColorTempState>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<HueColorXyState>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HueOnState {
    pub on: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HueDimmingState {
    pub brightness: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HueColorTempState {
    pub mirek: u16,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HueColorXyState {
    pub xy: HueXyPoint,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HueXyPoint {
    pub x: f32,
    pub y: f32,
}

pub struct HueBridgeClient {
    bridge_ip: String,
    app_key: String,
    http: reqwest::Client,
}

impl HueBridgeClient {
    pub fn new(bridge_ip: impl Into<String>, app_key: impl Into<String>) -> anyhow::Result<Self> {
        let http = reqwest::Client::builder()
            .danger_accept_invalid_certs(true)
            .build()
            .context("failed building Hue HTTPS client")?;
        Ok(Self {
            bridge_ip: bridge_ip.into(),
            app_key: app_key.into(),
            http,
        })
    }

    pub async fn put_light(&self, light_id: &str, body: &HueLightPut) -> anyhow::Result<()> {
        let url = format!(
            "https://{}/clip/v2/resource/light/{}",
            self.bridge_ip, light_id
        );
        self.http
            .put(url)
            .header("hue-application-key", &self.app_key)
            .json(body)
            .send()
            .await?
            .error_for_status()?;
        Ok(())
    }
}
