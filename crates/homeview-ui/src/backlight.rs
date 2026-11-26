use std::path::PathBuf;
use std::time::{Duration, Instant};

pub struct BacklightController {
    sysfs_path: PathBuf,
    idle_timeout_secs: u64,
    active_brightness: u8,
    last_activity: Instant,
    is_dimmed: bool,
}

impl BacklightController {
    pub fn new(sysfs_path: impl Into<PathBuf>, idle_dim_seconds: u64) -> Self {
        Self {
            sysfs_path: sysfs_path.into(),
            idle_timeout_secs: idle_dim_seconds,
            active_brightness: 230,
            last_activity: Instant::now(),
            is_dimmed: false,
        }
    }

    pub fn record_activity(&mut self) {
        self.last_activity = Instant::now();
        if self.is_dimmed {
            self.is_dimmed = false;
            self.write_brightness(self.active_brightness);
        }
    }

    pub fn wake_immediately(&mut self) {
        self.record_activity();
    }

    pub fn set_brightness_percent(&mut self, percent: u8) {
        let clamped = percent.clamp(10, 100);
        self.active_brightness = ((clamped as u16 * 255) / 100) as u8;
        self.is_dimmed = false;
        self.last_activity = Instant::now();
        self.write_brightness(self.active_brightness);
    }

    pub fn set_idle_timeout_secs(&mut self, secs: u64) {
        self.idle_timeout_secs = secs;
        self.last_activity = Instant::now();
        if secs == 0 && self.is_dimmed {
            self.is_dimmed = false;
            self.write_brightness(self.active_brightness);
        }
    }

    pub fn poll_idle(&mut self) -> bool {
        if self.idle_timeout_secs > 0
            && !self.is_dimmed
            && self.last_activity.elapsed() >= Duration::from_secs(self.idle_timeout_secs.max(15))
        {
            self.is_dimmed = true;
            self.write_brightness(24);
        }
        self.is_dimmed
    }

    /// True when a backlight device is present and can actually be driven.
    pub fn has_hardware(&self) -> bool {
        cfg!(target_os = "linux") && self.sysfs_path.exists()
    }

    pub fn is_dimmed(&self) -> bool {
        self.is_dimmed
    }

    /// How long the screen has gone without a touch.
    pub fn idle_for(&self) -> std::time::Duration {
        self.last_activity.elapsed()
    }

    fn write_brightness(&self, value: u8) {
        #[cfg(target_os = "linux")]
        {
            if self.sysfs_path.exists() {
                if let Err(err) = std::fs::write(&self.sysfs_path, value.to_string()) {
                    tracing::debug!(
                        "Could not write backlight value {} to {}: {}",
                        value,
                        self.sysfs_path.display(),
                        err
                    );
                }
            }
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = (&self.sysfs_path, value);
        }
    }
}
