//! Gains that work with any law.

use core::marker::PhantomData;

use astack_core::ramp::{GAIN_MS, MUTE_MS, Ramp, samples};

/// A pan law.
pub trait Law {
    /// The gains (left, right) for `pan` from -1 to 1.
    fn gains(pan: f64) -> (f64, f64);
}

fn at<L: Law>(vol: f64, pan: f64) -> (f64, f64) {
    let (l, r) = L::gains(pan);
    (vol * l, vol * r)
}

/// A mono destination (measured): (gL·L + gR·R)/2 on
/// its channel 1, where (gL, gR) are the send's gains; channel 2 stays silent.
pub fn mono_downmix(l: f64, r: f64, gl: f64, gr: f64) -> f64 {
    (gl * l + gr * r) * 0.5
}

/// Smoothed gain pair on the law `L`: v·gains(p) ramps over 10 ms, mute over
/// 5 ms.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StereoGain<L> {
    l: Ramp,
    r: Ramp,
    on: Ramp,
    law: PhantomData<L>,
}

impl<L: Law> StereoGain<L> {
    /// Rests at these values; a volume that is not finite is silence.
    pub fn new(sample_rate: f64, vol: f64, muted: bool, pan: f64) -> Self {
        let vol = if vol.is_finite() { vol } else { 0.0 };
        let (gl, gr) = at::<L>(vol, pan);
        let len = samples(GAIN_MS, sample_rate);
        Self {
            l: Ramp::new(gl, len),
            r: Ramp::new(gr, len),
            on: Ramp::new(if muted { 0.0 } else { 1.0 }, samples(MUTE_MS, sample_rate)),
            law: PhantomData,
        }
    }

    /// New targets. With a volume that is not finite only the mute is taken.
    pub fn set(&mut self, vol: f64, muted: bool, pan: f64) {
        if vol.is_finite() {
            let (gl, gr) = at::<L>(vol, pan);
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
