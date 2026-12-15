//! ashd: an optional slow spin of the active focus-ring / border gradient.
//!
//! `NIRI_RING_SPIN=<seconds per turn>` (read once at start-up; unset, empty, `0` or not a
//! number: off) turns the angle of the *active* gradient around once per that many seconds,
//! so its colours travel along the edges of the focused window. Solid colours, inactive and
//! urgent rings are left alone. While a ring spins its tile counts as animating, so the output
//! redraws every frame: meant for a desktop, not for a laptop on battery.

use std::sync::OnceLock;
use std::time::Instant;

/// Seconds per full turn from the variable's value.
pub fn parse(value: &str) -> Option<f64> {
    let secs: f64 = value.trim().parse().ok()?;
    (secs.is_finite() && secs > 0.).then_some(secs)
}

fn period() -> Option<f64> {
    static PERIOD: OnceLock<Option<f64>> = OnceLock::new();
    *PERIOD.get_or_init(|| std::env::var("NIRI_RING_SPIN").ok().and_then(|v| parse(&v)))
}

/// The spin is switched on.
pub fn enabled() -> bool {
    period().is_some()
}

/// Turn of `elapsed` seconds into a spin of `period` seconds per turn, in degrees `0..360`.
pub fn offset_at(elapsed: f64, period: f64) -> f32 {
    ((elapsed / period).fract() * 360.) as f32
}

/// Degrees to add to the active gradient's angle now (0 when off).
pub fn angle_offset() -> f32 {
    let Some(period) = period() else { return 0. };
    static START: OnceLock<Instant> = OnceLock::new();
    offset_at(START.get_or_init(Instant::now).elapsed().as_secs_f64(), period)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_seconds_per_turn() {
        assert_eq!(parse("24"), Some(24.));
        assert_eq!(parse(" 7.5 "), Some(7.5));
        assert_eq!(parse("0"), None);
        assert_eq!(parse("-3"), None);
        assert_eq!(parse(""), None);
        assert_eq!(parse("yes"), None);
        assert_eq!(parse("inf"), None);
    }

    #[test]
    fn offset_wraps_once_per_period() {
        assert_eq!(offset_at(0., 20.), 0.);
        assert_eq!(offset_at(5., 20.), 90.);
        assert_eq!(offset_at(25., 20.), 90.);
    }
}
