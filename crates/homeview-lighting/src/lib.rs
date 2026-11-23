//! Real lighting drivers for Homeview: Philips Hue (through a Hue Bridge) and WiZ bulbs.

pub mod hue;
pub mod wiz;

#[cfg(test)]
mod tests {
    use super::hue::{kelvin_to_mirek, rgb_to_cie_xy};
    use super::wiz::{encode_set_pilot, WizSetPilotParams};

    #[test]
    fn wiz_set_pilot_omits_none_fields() {
        let bytes = encode_set_pilot(WizSetPilotParams {
            state: Some(true),
            dimming: Some(75),
            ..Default::default()
        })
        .expect("serialize wiz");
        let s = String::from_utf8(bytes).unwrap();
        assert_eq!(
            s,
            r#"{"method":"setPilot","params":{"state":true,"dimming":75}}"#
        );
    }

    #[test]
    fn hue_mirek_and_xy_bounds_are_valid() {
        assert_eq!(kelvin_to_mirek(2000), 500);
        assert_eq!(kelvin_to_mirek(6500), 153);

        let (x, y) = rgb_to_cie_xy([255, 120, 40]);
        assert!((0.0..=1.0).contains(&x));
        assert!((0.0..=1.0).contains(&y));
        assert!(x > 0.45, "warm orange should lie toward red/amber CIE x");
    }
}
