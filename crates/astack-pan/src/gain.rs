//! What is made of the gains of the law.

use astack_core::ramp::{GAIN_MS, MUTE_MS, Ramp, samples};

use crate::constant_power::gains;

fn at(vol: f64, pan: f64) -> (f64, f64) {
    let (l, r) = gains(pan);
    (vol * l, vol * r)
}

/// A mono destination (measured): (gL·L + gR·R)/2 on
/// its channel 1, where (gL, gR) are the send's gains; channel 2 stays silent.
pub fn mono_downmix(l: f64, r: f64, gl: f64, gr: f64) -> f64 {
    (gl * l + gr * r) * 0.5
}

/// A smoothed gain pair: v·gains(p) ramps over 10 ms, mute over 5 ms.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StereoGain {
    l: Ramp,
    r: Ramp,
    on: Ramp,
}

impl StereoGain {
    /// Rests at these values; a volume that is not finite is silence.
    pub fn new(sample_rate: f64, vol: f64, muted: bool, pan: f64) -> Self {
        let vol = if vol.is_finite() { vol } else { 0.0 };
        let (gl, gr) = at(vol, pan);
        let len = samples(GAIN_MS, sample_rate);
        Self {
            l: Ramp::new(gl, len),
            r: Ramp::new(gr, len),
            on: Ramp::new(if muted { 0.0 } else { 1.0 }, samples(MUTE_MS, sample_rate)),
        }
    }

    /// New targets. With a volume that is not finite only the mute is taken.
    pub fn set(&mut self, vol: f64, muted: bool, pan: f64) {
        if vol.is_finite() {
            let (gl, gr) = at(vol, pan);
            self.l.set(gl);
            self.r.set(gr);
        }
        self.on.set(if muted { 0.0 } else { 1.0 });
    }

    /// The gains [`StereoGain::tick`] returns while no ramp moves (a
    /// fast path for steady gains); `None` while one does.
    pub fn steady(&self) -> Option<(f64, f64)> {
        if self.l.is_moving() || self.r.is_moving() || self.on.is_moving() {
            return None;
        }
        let on = self.on.value();
        Some((self.l.value() * on, self.r.value() * on))
    }

    /// Gains for the next sample.
    pub fn tick(&mut self) -> (f64, f64) {
        let on = self.on.tick();
        (self.l.tick() * on, self.r.tick() * on)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::f64::consts::SQRT_2;

    #[test]
    fn steady_is_none_while_moving_and_equals_tick_at_rest() {
        let mut g = StereoGain::new(96_000.0, 0.5, false, 0.25);
        let rest = g.steady().unwrap();
        assert_eq!(g.tick(), rest);
        let (l, r) = gains(0.25);
        assert_eq!(rest, (0.5 * l, 0.5 * r));
        g.set(0.8, false, -0.5);
        for _ in 0..959 {
            assert!(g.steady().is_none());
            g.tick();
        }
        assert!(g.steady().is_none());
        let last = g.tick();
        assert_eq!(g.steady(), Some(last));
        assert_eq!(g.tick(), last);
        // Muting ramps over 5 ms and then rests at zero.
        g.set(0.8, true, -0.5);
        for _ in 0..480 {
            assert!(g.steady().is_none());
            g.tick();
        }
        assert_eq!(g.steady(), Some((0.0, 0.0)));
        // A pan-only change moves the channel ramps.
        let mut p = StereoGain::new(96_000.0, 1.0, false, 0.0);
        p.set(1.0, false, 0.5);
        assert!(p.steady().is_none());
        // One channel that moves alone is not steady either.
        let still = StereoGain::new(96_000.0, 0.5, false, 0.0);
        assert_eq!(still.steady(), Some((0.5, 0.5)));
        let (mut left, mut right) = (still, still);
        left.l.set(0.8);
        right.r.set(0.8);
        assert!(left.steady().is_none() && right.steady().is_none());
    }

    #[test]
    fn a_volume_that_is_no_number_never_reaches_the_sound() {
        for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            assert_eq!(StereoGain::new(1000.0, bad, false, 0.0).tick(), (0.0, 0.0));
            let mut g = StereoGain::new(1000.0, 0.5, false, -1.0);
            g.set(bad, false, 1.0);
            assert_eq!(
                g.steady(),
                Some((0.5 * SQRT_2, 0.0)),
                "{bad}: the gains stay"
            );
            g.set(bad, true, 1.0);
            for _ in 0..5 {
                g.tick();
            }
            assert_eq!(g.steady(), Some((0.0, 0.0)), "{bad}: mute still works");
        }
    }

    #[test]
    fn mono_downmix_is_half_the_panned_sum() {
        assert_eq!(mono_downmix(0.5, 0.25, 1.0, 2.0), 0.5);
        assert_eq!(mono_downmix(1.0, 0.0, 0.5, 9.0), 0.25);
    }

    #[test]
    fn stereo_gain_ramps_gain_over_10_ms_and_mute_over_5_ms() {
        let sr = 1000.0; // 10 samples for gain, 5 for mute
        let mut g = StereoGain::new(sr, 1.0, false, -1.0);
        assert_eq!(g.tick(), (SQRT_2, 0.0));
        g.set(0.0, false, -1.0);
        let first = g.tick();
        assert!((first.0 - 0.9 * SQRT_2).abs() < 1e-15 && first.1 == 0.0);
        for _ in 0..9 {
            g.tick();
        }
        assert_eq!(g.tick(), (0.0, 0.0));
        let mut m = StereoGain::new(sr, 1.0, false, 1.0);
        m.set(1.0, true, 1.0);
        let steps: Vec<f64> = (0..6).map(|_| m.tick().1).collect();
        assert!((steps[0] - 0.8 * SQRT_2).abs() < 1e-15);
        assert_eq!(&steps[4..], &[0.0, 0.0]);
        let muted = StereoGain::new(sr, 1.0, true, 0.0).tick();
        assert_eq!(muted, (0.0, 0.0));
    }
}
