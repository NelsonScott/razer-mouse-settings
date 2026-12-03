//! The DPI slider's curved scale: position p in 0..=1 maps to
//! dpi = 100 * 200^p, rounded to the nearest 50. So 100 is at the left end,
//! 20000 at the right, about 800 at 39 %, 1600 at 52 %, 3200 at 65 % and
//! 9000 at 85 %, which keeps the low range easy to set.

use crate::protocol::{DPI_MAX, DPI_MIN, DPI_STEP};

const RATIO: f64 = DPI_MAX as f64 / DPI_MIN as f64; // 200

/// Slider position (0..=1) to DPI, on the 50 step.
pub fn dpi_from_pos(p: f64) -> u16 {
    let p = if p.is_finite() {
        p.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let raw = f64::from(DPI_MIN) * RATIO.powf(p);
    let step = f64::from(DPI_STEP);
    ((raw / step).round() * step).clamp(f64::from(DPI_MIN), f64::from(DPI_MAX)) as u16
}

/// DPI to its exact slider position (0..=1). Values outside 100..=20000 sit
/// at the ends.
pub fn pos_from_dpi(dpi: u16) -> f64 {
    let d = f64::from(dpi.clamp(DPI_MIN, DPI_MAX));
    ((d / f64::from(DPI_MIN)).ln() / RATIO.ln()).clamp(0.0, 1.0)
}

/// One keyboard or wheel step from `current`: move `delta` along the curve,
/// but always by at least 50 DPI, so the low end never gets stuck on a value
/// that rounds back to itself.
pub fn step_dpi(current: u16, delta: f64) -> u16 {
    let target = dpi_from_pos(pos_from_dpi(current) + delta);
    let next = if delta > 0.0 {
        target.max(current.saturating_add(DPI_STEP))
    } else if delta < 0.0 {
        target.min(current.saturating_sub(DPI_STEP))
    } else {
        current
    };
    next.clamp(DPI_MIN, DPI_MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ends() {
        assert_eq!(dpi_from_pos(0.0), 100);
        assert_eq!(dpi_from_pos(1.0), 20000);
        assert_eq!(dpi_from_pos(-3.0), 100);
        assert_eq!(dpi_from_pos(7.0), 20000);
        assert_eq!(dpi_from_pos(f64::NAN), 100);
        assert_eq!(pos_from_dpi(100), 0.0);
        assert!((pos_from_dpi(20000) - 1.0).abs() < 1e-12);
        assert_eq!(pos_from_dpi(50), 0.0);
        assert_eq!(pos_from_dpi(30000), 1.0);
    }

    /// Rough marks along the curve.
    #[test]
    fn marks_along_the_curve() {
        for (p, want) in [(0.39, 800), (0.52, 1600), (0.65, 3200), (0.85, 9000)] {
            let got = dpi_from_pos(p);
            let off = (f64::from(got) - f64::from(want)).abs() / f64::from(want);
            assert!(off < 0.05, "{p} -> {got}, want about {want}");
        }
        let at = |d: u16| (pos_from_dpi(d) * 100.0).round();
        assert_eq!(
            (at(800), at(1600), at(3200), at(9000)),
            (39.0, 52.0, 65.0, 85.0)
        );
    }

    #[test]
    fn on_the_50_step_and_monotonic() {
        let mut last = 0;
        for i in 0..=10_000 {
            let d = dpi_from_pos(f64::from(i) / 10_000.0);
            assert_eq!(d % 50, 0, "{d}");
            assert!(d >= last);
            last = d;
        }
    }

    #[test]
    fn every_step_round_trips() {
        for d in (100..=20000).step_by(50) {
            assert_eq!(dpi_from_pos(pos_from_dpi(d)), d);
        }
    }

    #[test]
    fn steps_never_stick() {
        assert_eq!(step_dpi(100, 0.02), 150);
        assert_eq!(step_dpi(150, 0.02), 200);
        assert_eq!(step_dpi(100, -0.02), 100);
        assert_eq!(step_dpi(20000, 0.02), 20000);
        assert_eq!(
            step_dpi(20000, -0.02),
            dpi_from_pos(pos_from_dpi(20000) - 0.02)
        );
        // Up from 100 reaches 20000, strictly increasing, in a sane number of steps.
        let (mut d, mut n) = (100, 0);
        while d < 20000 {
            let next = step_dpi(d, 0.02);
            assert!(next > d);
            d = next;
            n += 1;
        }
        assert!(n <= 60, "{n} steps");
        // And back down.
        while d > 100 {
            let next = step_dpi(d, -0.02);
            assert!(next < d);
            d = next;
        }
        assert_eq!(step_dpi(3200, 0.0), 3200);
    }
}
