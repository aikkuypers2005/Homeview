use async_trait::async_trait;
use homeview_core::models::{HvacMode, SensorReading};
use serde::{Deserialize, Serialize};

/// Pluggable trait for the external temperature & thermostat setpoint API.
/// Once your exact endpoint URL, auth headers, and JSON schema are ready, implement or configure
/// `RestExternalClimateApi` without touching any UI code.
#[async_trait]
pub trait ExternalClimateProvider: Send + Sync {
    async fn fetch_sensors(&self) -> anyhow::Result<Vec<SensorReading>>;
    async fn push_setpoint(&self, target_celsius: f32, mode: HvacMode) -> anyhow::Result<()>;
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SetpointUpdatePayload {
    pub target_celsius: f32,
    pub mode: HvacMode,
}

pub struct RestExternalClimateApi {
    endpoint_url: String,
    http: reqwest::Client,
}

impl RestExternalClimateApi {
    pub fn new(endpoint_url: impl Into<String>) -> Self {
        Self {
            endpoint_url: endpoint_url.into(),
            http: reqwest::Client::new(),
        }
    }
}

#[async_trait]
impl ExternalClimateProvider for RestExternalClimateApi {
    async fn fetch_sensors(&self) -> anyhow::Result<Vec<SensorReading>> {
        let readings = self
            .http
            .get(&self.endpoint_url)
            .send()
            .await?
            .error_for_status()?
            .json::<Vec<SensorReading>>()
            .await?;
        Ok(readings)
    }

    async fn push_setpoint(&self, target_celsius: f32, mode: HvacMode) -> anyhow::Result<()> {
        let body = SetpointUpdatePayload {
            target_celsius,
            mode,
        };
        self.http
            .post(format!(
                "{}/setpoint",
                self.endpoint_url.trim_end_matches('/')
            ))
            .json(&body)
            .send()
            .await?
            .error_for_status()?;
        Ok(())
    }
}
