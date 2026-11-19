use anyhow::Context;

/// Port used by Sonos ZonePlayers for local UPnP SOAP control.
pub const SONOS_UPNP_PORT: u16 = 1400;

pub fn build_set_volume_soap(volume: u8) -> String {
    let clamped = volume.min(100);
    format!(
        r#"<?xml version="1.0" encoding="utf-8"?>
<s:Envelope xmlns:s="http://schemas.xmlsoap.org/soap/envelope/" s:encodingStyle="http://schemas.xmlsoap.org/soap/encoding/">
  <s:Body>
    <u:SetVolume xmlns:u="urn:schemas-upnp-org:service:RenderingControl:1">
      <InstanceID>0</InstanceID>
      <Channel>Master</Channel>
      <DesiredVolume>{clamped}</DesiredVolume>
    </u:SetVolume>
  </s:Body>
</s:Envelope>"#
    )
}

pub fn build_get_volume_soap() -> &'static str {
    r#"<?xml version="1.0" encoding="utf-8"?>
<s:Envelope xmlns:s="http://schemas.xmlsoap.org/soap/envelope/" s:encodingStyle="http://schemas.xmlsoap.org/soap/encoding/">
  <s:Body>
    <u:GetVolume xmlns:u="urn:schemas-upnp-org:service:RenderingControl:1">
      <InstanceID>0</InstanceID>
      <Channel>Master</Channel>
    </u:GetVolume>
  </s:Body>
</s:Envelope>"#
}

pub fn build_av_transport_soap(action: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="utf-8"?>
<s:Envelope xmlns:s="http://schemas.xmlsoap.org/soap/envelope/" s:encodingStyle="http://schemas.xmlsoap.org/soap/encoding/">
  <s:Body>
    <u:{action} xmlns:u="urn:schemas-upnp-org:service:AVTransport:1">
      <InstanceID>0</InstanceID>
      <Speed>1</Speed>
    </u:{action}>
  </s:Body>
</s:Envelope>"#
    )
}

pub fn parse_current_volume_xml(xml: &str) -> Option<u8> {
    let start_tag = "<CurrentVolume>";
    let end_tag = "</CurrentVolume>";
    let start = xml.find(start_tag)? + start_tag.len();
    let end = xml[start..].find(end_tag)? + start;
    xml[start..end]
        .trim()
        .parse::<u8>()
        .ok()
        .map(|v| v.min(100))
}

pub struct SonosLocalClient {
    speaker_ip: String,
    http: reqwest::Client,
}

impl SonosLocalClient {
    pub fn new(speaker_ip: impl Into<String>) -> Self {
        Self {
            speaker_ip: speaker_ip.into(),
            http: reqwest::Client::new(),
        }
    }

    pub async fn set_volume(&self, volume: u8) -> anyhow::Result<()> {
        let url = format!(
            "http://{}:{}/MediaRenderer/RenderingControl/Control",
            self.speaker_ip, SONOS_UPNP_PORT
        );
        self.http
            .post(url)
            .header("Content-Type", "text/xml; charset=\"utf-8\"")
            .header(
                "SOAPACTION",
                "\"urn:schemas-upnp-org:service:RenderingControl:1#SetVolume\"",
            )
            .body(build_set_volume_soap(volume))
            .send()
            .await
            .context("Sonos SetVolume SOAP request failed")?
            .error_for_status()?;
        Ok(())
    }

    pub async fn get_volume(&self) -> anyhow::Result<u8> {
        let url = format!(
            "http://{}:{}/MediaRenderer/RenderingControl/Control",
            self.speaker_ip, SONOS_UPNP_PORT
        );
        let text = self
            .http
            .post(url)
            .header("Content-Type", "text/xml; charset=\"utf-8\"")
            .header(
                "SOAPACTION",
                "\"urn:schemas-upnp-org:service:RenderingControl:1#GetVolume\"",
            )
            .body(build_get_volume_soap())
            .send()
            .await?
            .error_for_status()?
            .text()
            .await?;

        parse_current_volume_xml(&text).context("missing <CurrentVolume> in Sonos SOAP response")
    }

    pub async fn transport_action(&self, action: &str) -> anyhow::Result<()> {
        let url = format!(
            "http://{}:{}/MediaRenderer/AVTransport/Control",
            self.speaker_ip, SONOS_UPNP_PORT
        );
        self.http
            .post(url)
            .header("Content-Type", "text/xml; charset=\"utf-8\"")
            .header(
                "SOAPACTION",
                format!("\"urn:schemas-upnp-org:service:AVTransport:1#{action}\""),
            )
            .body(build_av_transport_soap(action))
            .send()
            .await?
            .error_for_status()?;
        Ok(())
    }
}
