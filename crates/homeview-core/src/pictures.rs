//! Scripted picture runs (`--smoke-test-dir`, `--filmstrip`).
//!
//! Those runs photograph the sample home, and the pictures are compared with earlier ones pixel
//! for pixel, so a change that alters a screen can be caught. That only works when two runs of
//! the same program give the same pictures, so everything a picture shows that would otherwise
//! come from the moment of the run (the time, a random pairing code, this computer's address)
//! is fixed here. Nothing here is used unless the run says it is a picture run.

use chrono::{Local, NaiveDate, NaiveDateTime};

/// The address shown for the display in picture runs, instead of this computer's own.
pub const LAN_IP: &str = "192.168.1.42";

/// The pairing code shown in picture runs, instead of a random one.
pub const PAIRING_CODE: &str = "246810";

/// The camera picture shown in picture runs: the simulated cameras draw this frame every time
/// instead of counting frames as time passes.
pub const CAMERA_FRAME: u64 = 10;

/// The day picture runs show, at the given time of day.
pub fn time_at(hour: u32, minute: u32) -> NaiveDateTime {
    NaiveDate::from_ymd_opt(2026, 11, 18)
        .and_then(|day| day.and_hms_opt(hour, minute, 0))
        .expect("a valid time of day")
}

/// The moment picture runs show: 18 November 2026, 14:10.
pub fn time() -> NaiveDateTime {
    time_at(14, 10)
}

/// Where a time shown on screen comes from.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum WallClock {
    /// The real local time, as the display always shows it.
    #[default]
    Real,
    /// The fixed moment of picture runs.
    Pictures,
}

impl WallClock {
    /// The fixed clock for a picture run, the real one otherwise.
    pub fn for_run(picture_run: bool) -> Self {
        if picture_run {
            Self::Pictures
        } else {
            Self::Real
        }
    }

    /// The local time to show.
    pub fn now(self) -> NaiveDateTime {
        match self {
            Self::Real => Local::now().naive_local(),
            Self::Pictures => time(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_run_always_shows_the_same_moment() {
        let clock = WallClock::for_run(true);
        assert_eq!(clock, WallClock::Pictures);
        assert_eq!(clock.now(), time());
        assert_eq!(clock.now(), clock.now());
        assert_eq!(
            time().format("%Y-%m-%d %H:%M:%S").to_string(),
            "2026-11-18 14:10:00"
        );
    }

    #[test]
    fn any_other_run_shows_the_real_time() {
        let clock = WallClock::for_run(false);
        assert_eq!(clock, WallClock::default());
        let before = Local::now().naive_local();
        let shown = clock.now();
        let after = Local::now().naive_local();
        assert!(
            before <= shown && shown <= after,
            "{before} {shown} {after}"
        );
    }

    #[test]
    fn the_fixed_code_and_address_look_like_real_ones() {
        assert_eq!(PAIRING_CODE.len(), 6);
        assert!(PAIRING_CODE.bytes().all(|byte| byte.is_ascii_digit()));
        assert!(LAN_IP.parse::<std::net::Ipv4Addr>().is_ok());
    }
}
