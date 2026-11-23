pub mod chime;
pub mod sonos;
pub mod spotify;

#[cfg(test)]
mod test_http;

#[cfg(test)]
mod tests {
    use super::chime::synthesize_homepod_chime_pcm;
    use super::sonos::{build_set_volume_soap, parse_current_volume_xml};

    #[test]
    fn sonos_soap_volume_roundtrip_parses_cleanly() {
        let req = build_set_volume_soap(64);
        assert!(req.contains("<DesiredVolume>64</DesiredVolume>"));

        let sample_resp = r#"<s:Envelope><s:Body><u:GetVolumeResponse><CurrentVolume>42</CurrentVolume></u:GetVolumeResponse></s:Body></s:Envelope>"#;
        assert_eq!(parse_current_volume_xml(sample_resp), Some(42));
    }

    #[test]
    fn synthesized_chime_has_non_clipping_waveform() {
        let pcm = synthesize_homepod_chime_pcm(48_000);
        assert!(pcm.len() > 96_000);
        let peak = pcm.iter().fold(0.0_f32, |acc, &x| acc.max(x.abs()));
        assert!(
            peak > 0.2 && peak <= 0.90,
            "peak={peak} should be audible without clipping"
        );
    }
}
