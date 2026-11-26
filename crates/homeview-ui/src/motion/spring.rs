//! Springs, described the way Apple describes them: how long, and how much bounce.
//!
//! A spring answers "where is it, and how fast, `t` seconds after it left". Because it knows
//! its speed, a move can be given a new destination at any moment and carries on from where
//! it is without a jerk. That is what makes transitions interruptible.

use std::f32::consts::TAU;

/// A damped spring.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Spring {
    /// Natural frequency in radians per second.
    omega: f32,
    /// 1 settles without overshoot; less than 1 bounces.
    damping: f32,
}

impl Spring {
    /// `duration` is roughly how long the move takes, in seconds. `bounce` is 0 for none and
    /// up to about 0.3 for a playful overshoot. Same meaning as SwiftUI's
    /// `Spring(duration:bounce:)`.
    pub const fn new(duration: f32, bounce: f32) -> Self {
        Self {
            omega: TAU / duration,
            damping: 1.0 - bounce,
        }
    }

    /// Position and speed `t` seconds after leaving `from` at speed `speed` towards `to`.
    pub fn at(&self, from: f32, speed: f32, to: f32, t: f32) -> (f32, f32) {
        let t = t.max(0.0);
        let offset = from - to;
        let w = self.omega;
        if self.damping >= 1.0 {
            // Critically damped: the fastest approach with no overshoot.
            let c = speed + w * offset;
            let decay = (-w * t).exp();
            let position = to + (offset + c * t) * decay;
            let velocity = (c - w * (offset + c * t)) * decay;
            (position, velocity)
        } else {
            let z = self.damping;
            let wd = w * (1.0 - z * z).sqrt();
            let b = (speed + z * w * offset) / wd;
            let decay = (-z * w * t).exp();
            let (sin, cos) = (wd * t).sin_cos();
            let position = to + decay * (offset * cos + b * sin);
            let velocity =
                decay * ((b * wd - z * w * offset) * cos - (offset * wd + z * w * b) * sin);
            (position, velocity)
        }
    }
}

/// How close to its destination, and how slow, a value must be to count as arrived.
const ARRIVED_DISTANCE: f32 = 0.0015;
const ARRIVED_SPEED: f32 = 0.02;

/// A number that moves towards a destination on a spring.
#[derive(Debug, Clone, Copy)]
pub struct Animated {
    spring: Spring,
    from: f32,
    speed: f32,
    to: f32,
    /// Clock time at which the current move started.
    started: f64,
    /// Set once the value has arrived, so it stays put exactly.
    arrived: bool,
}

impl Animated {
    /// A value resting at `value`.
    pub fn resting(value: f32, spring: Spring) -> Self {
        Self {
            spring,
            from: value,
            speed: 0.0,
            to: value,
            started: 0.0,
            arrived: true,
        }
    }

    pub fn destination(&self) -> f32 {
        self.to
    }

    /// Where the value is at clock time `now`.
    pub fn value(&self, now: f64) -> f32 {
        self.state(now).0
    }

    fn state(&self, now: f64) -> (f32, f32) {
        if self.arrived {
            return (self.to, 0.0);
        }
        self.spring
            .at(self.from, self.speed, self.to, (now - self.started) as f32)
    }

    /// Sends the value to `to`, carrying on from its current position and speed.
    pub fn go(&mut self, to: f32, spring: Spring, now: f64) {
        let (position, speed) = self.state(now);
        self.spring = spring;
        self.from = position;
        self.speed = speed;
        self.to = to;
        self.started = now;
        self.arrived = false;
    }

    /// As [`go`](Self::go), but starting at a given speed (for example a finger's).
    pub fn throw(&mut self, to: f32, speed: f32, spring: Spring, now: f64) {
        self.go(to, spring, now);
        self.speed = speed;
    }

    /// Moves the start of the current move `seconds` into the past, so it is already a
    /// little way along the first time it is looked at.
    pub fn head_start(&mut self, seconds: f64) {
        self.started -= seconds;
    }

    /// Puts the value at `value` at once.
    pub fn jump(&mut self, value: f32) {
        self.from = value;
        self.to = value;
        self.speed = 0.0;
        self.arrived = true;
    }

    /// True while the value is still on its way. Call once per frame; when the value has come
    /// close enough it is snapped to its destination.
    pub fn is_moving(&mut self, now: f64) -> bool {
        if self.arrived {
            return false;
        }
        let (position, speed) = self.state(now);
        if (position - self.to).abs() < ARRIVED_DISTANCE && speed.abs() < ARRIVED_SPEED {
            self.arrived = true;
        }
        !self.arrived
    }

    /// True once the value is within `distance` of its destination and slower than `speed`.
    /// For values measured in pixels, where the limits of [`is_moving`](Self::is_moving) are
    /// far too fine.
    pub fn has_settled(&self, now: f64, distance: f32, speed: f32) -> bool {
        let (position, velocity) = self.state(now);
        self.arrived || ((position - self.to).abs() < distance && velocity.abs() < speed)
    }

    /// True when the value is at rest at its destination.
    pub fn at_rest(&self) -> bool {
        self.arrived
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SMOOTH: Spring = Spring::new(0.5, 0.0);
    const BOUNCY: Spring = Spring::new(0.5, 0.3);

    #[test]
    fn a_smooth_spring_starts_at_once_and_never_overshoots() {
        // Worked by hand from x(t) = 1 - (1 + wt) e^(-wt) with w = 2π / 0.5.
        for (t, expected) in [
            (0.0, 0.0),
            (0.05, 0.131),
            (0.1, 0.358),
            (0.2, 0.715),
            (0.5, 0.986),
        ] {
            let (x, _) = SMOOTH.at(0.0, 0.0, 1.0, t);
            assert!((x - expected).abs() < 0.004, "t={t}: {x} vs {expected}");
        }
        let mut last = 0.0;
        for step in 0..200 {
            let (x, v) = SMOOTH.at(0.0, 0.0, 1.0, step as f32 * 0.01);
            assert!(
                x >= last - 1e-6 && x <= 1.0 + 1e-5,
                "overshoot or reversal at step {step}"
            );
            assert!(v >= -1e-4);
            last = x;
        }
    }

    #[test]
    fn a_bouncy_spring_overshoots_a_little_then_settles() {
        let peak = (0..200)
            .map(|step| BOUNCY.at(0.0, 0.0, 1.0, step as f32 * 0.005).0)
            .fold(0.0_f32, f32::max);
        assert!(peak > 1.02 && peak < 1.2, "peak {peak}");
        let (x, v) = BOUNCY.at(0.0, 0.0, 1.0, 2.0);
        assert!((x - 1.0).abs() < 0.001 && v.abs() < 0.01);
    }

    #[test]
    fn speed_matches_the_slope_of_position() {
        for spring in [SMOOTH, BOUNCY] {
            for t in [0.03_f32, 0.12, 0.3] {
                let h = 0.0005;
                let slope = (spring.at(0.2, 1.5, 1.0, t + h).0 - spring.at(0.2, 1.5, 1.0, t - h).0)
                    / (2.0 * h);
                let (_, v) = spring.at(0.2, 1.5, 1.0, t);
                assert!(
                    (slope - v).abs() < 0.02,
                    "t={t}: slope {slope} vs speed {v}"
                );
            }
        }
    }

    #[test]
    fn redirecting_mid_move_keeps_position_and_speed() {
        let mut value = Animated::resting(0.0, SMOOTH);
        value.go(1.0, SMOOTH, 10.0);
        let (before, speed_before) = value.state(10.12);
        assert!(before > 0.3 && speed_before > 0.0);

        // Turned around mid-flight: no jump, and it is still moving forwards for an instant.
        value.go(0.0, SMOOTH, 10.12);
        let (after, speed_after) = value.state(10.12);
        assert!((after - before).abs() < 1e-5);
        assert!((speed_after - speed_before).abs() < 1e-4);
        assert!(value.value(10.14) > before - 0.02);
        assert!(value.value(11.5) < 0.01);
    }

    #[test]
    fn a_value_reports_arrival_once_and_then_stays_exact() {
        let mut value = Animated::resting(0.0, SMOOTH);
        assert!(!value.is_moving(0.0));
        value.go(1.0, SMOOTH, 0.0);
        assert!(value.is_moving(0.1));
        assert!(!value.is_moving(3.0));
        assert_eq!(value.value(3.0), 1.0);
        assert!(value.at_rest());
    }
}
