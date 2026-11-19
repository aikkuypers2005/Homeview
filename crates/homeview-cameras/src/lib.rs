pub mod eufy_ws;

#[cfg(test)]
mod tests {
    use super::eufy_ws::is_doorbell_ring_payload;

    #[test]
    fn detects_eufy_doorbell_ring_events() {
        let sample = r#"{
            "type": "event",
            "event": {
                "source": "device",
                "event": "rings",
                "serialNumber": "T8210N0023",
                "state": true
            }
        }"#;
        assert_eq!(
            is_doorbell_ring_payload(sample).as_deref(),
            Some("T8210N0023")
        );

        let motion_only = r#"{
            "type": "event",
            "event": {
                "source": "device",
                "event": "motion detected",
                "serialNumber": "T8210N0023",
                "state": true
            }
        }"#;
        assert!(is_doorbell_ring_payload(motion_only).is_none());
    }
}
