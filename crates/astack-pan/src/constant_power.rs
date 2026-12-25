//! Constant power: the law for anything new. A sound keeps its loudness on its
//! way from one side to the other, because left² + right² stays the same. It is
//! scaled so that the middle changes nothing, as in Ableton Live; a side that
//! has it all gets 3 dB more.

use core::f64::consts::{FRAC_PI_4, SQRT_2};

use crate::Law;

/// The law as [`crate::StereoGain`] takes it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ConstantPower;

impl Law for ConstantPower {
    fn gains(pan: f64) -> (f64, f64) {
        gains(pan)
    }
}

/// A smoothed gain pair on this law.
pub type StereoGain = crate::StereoGain<ConstantPower>;

/// The gains (left, right) for `pan` from -1 (left) to 1 (right). Clamped; not
/// a number is the middle.
#[must_use]
pub fn gains(pan: f64) -> (f64, f64) {
    if pan == 0.0 || pan.is_nan() {
        return (1.0, 1.0);
    }
    let angle = (pan.clamp(-1.0, 1.0) + 1.0) * FRAC_PI_4;
    (SQRT_2 * angle.cos(), SQRT_2 * angle.sin())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::reaper;

    #[test]
    fn the_middle_changes_nothing() {
        assert_eq!(gains(0.0), (1.0, 1.0));
        assert_eq!(gains(-0.0), (1.0, 1.0));
        assert_eq!(gains(f64::NAN), (1.0, 1.0));
    }

    #[test]
    fn a_side_gets_three_decibels_more_and_the_other_nothing() {
        for (full, empty) in [gains(-1.0), {
            let (left, right) = gains(1.0);
            (right, left)
        }] {
            assert!((full - SQRT_2).abs() < 1e-12, "{full}");
            assert!(empty.abs() < 1e-12, "{empty}");
        }
        assert_eq!(gains(-7.0), gains(-1.0));
        assert_eq!(gains(7.0), gains(1.0));
    }

    #[test]
    fn the_power_stays_and_the_sides_mirror() {
        for step in 1..20 {
            let at = f64::from(step) / 20.0;
            let (left, right) = gains(at);
            assert!((left * left + right * right - 2.0).abs() < 1e-12, "{at}");
            assert!(left < 1.0 && right > 1.0, "{at}");
            let mirrored = gains(-at);
            assert!((mirrored.0 - right).abs() < 1e-12 && (mirrored.1 - left).abs() < 1e-12);
        }
    }

    #[test]
    fn a_mix_moves_over_from_reaper_and_sounds_the_same() {
        for (volume, pan) in [(0.8, -1.0), (0.5, 0.3), (1.2, 0.0), (0.7, 1.0)] {
            let old = reaper::StereoGain::new(48_000.0, volume, false, pan).tick();
            let moved = volume * reaper::to_constant_power(pan);
            let new = StereoGain::new(48_000.0, moved, false, pan).tick();
            assert!((old.0 - new.0).abs() < 1e-12 && (old.1 - new.1).abs() < 1e-12);
        }
        let mut gain = StereoGain::new(1000.0, 1.0, false, 0.0);
        gain.set(0.5, false, 1.0);
        for _ in 0..10 {
            gain.tick();
        }
        let (left, right) = gains(1.0);
        assert_eq!(gain.steady(), Some((0.5 * left, 0.5 * right)));
    }

    #[test]
    fn from_reaper_only_the_volume_has_to_change() {
        for step in -100..=100 {
            let at = f64::from(step) / 100.0;
            let volume = reaper::to_constant_power(at);
            assert!(
                volume <= 1.0 && volume * SQRT_2 > 1.0 - 1e-12,
                "{at}: {volume}"
            );
            let (want, got) = (reaper::gains(at), gains(at));
            assert!((got.0 * volume - want.0).abs() < 1e-12, "left at {at}");
            assert!((got.1 * volume - want.1).abs() < 1e-12, "right at {at}");
        }
        assert_eq!(reaper::to_constant_power(0.0), 1.0);
        assert_eq!(
            reaper::to_constant_power(5.0),
            reaper::to_constant_power(1.0)
        );
        assert_eq!(reaper::to_constant_power(f64::NAN), 1.0);
    }
}
