//! One piece of sound slid along another, to find where they are most alike.

use std::sync::Arc;

use realfft::num_complex::Complex;
use realfft::{ComplexToReal, RealFftPlanner, RealToComplex};

/// Nearer than this to the best place, others belong to it, seconds.
const PEAK: f64 = 0.002;
/// The band by which the spectrum is flattened reaches so far to both sides,
/// Hz, and a tenth of its middle more.
const BAND: f64 = 20.0;
/// Below this level (-80 dB) a piece is silent.
const SILENT: f64 = 1e-4;
/// A best place counts when it is so many times as high as the next best, and
/// so many times the level of the rest. Unrelated sounds reach 1.0 to 1.2 and,
/// over a million places, 5 to 6.
const OVER_NEXT: f64 = 1.3;
const OVER_REST: f64 = 7.0;

/// What one window says.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Opinion {
    /// So many frames the second sound is behind the first.
    pub frames: i64,
    /// The sound is upside down in the second one.
    pub inverted: bool,
}

pub(crate) struct Correlator {
    far: usize,
    /// The places around the best one that belong to it.
    peak: usize,
    /// Half the bins of the band by which the lowest frequencies are flattened.
    band: usize,
    forward: Arc<dyn RealToComplex<f64>>,
    back: Arc<dyn ComplexToReal<f64>>,
}

impl Correlator {
    /// For a first piece of `length` frames and offsets up to `far` both ways.
    pub fn new(length: usize, far: usize, rate: u32) -> Self {
        // Long enough that the ends do not meet at any place looked at.
        let size = (length + 2 * far).next_power_of_two();
        let rate = f64::from(rate);
        let mut planner = RealFftPlanner::new();
        Self {
            far,
            peak: (PEAK * rate) as usize,
            band: (BAND * size as f64 / rate).ceil() as usize,
            forward: planner.plan_fft_forward(size),
            back: planner.plan_fft_inverse(size),
        }
    }

    /// The best place of `first` in `second`, which starts `far` frames earlier
    /// and ends `far` later. Nothing when one of them is silent or the best
    /// place may be an accident.
    pub fn opinion(&self, first: Vec<f64>, second: Vec<f64>) -> Option<Opinion> {
        if level(&first) < SILENT || level(&second) < SILENT {
            return None;
        }
        let (first, second) = (self.flat(first)?, self.flat(second)?);
        let mut product: Vec<Complex<f64>> = (first.iter())
            .zip(&second)
            .map(|(one, two)| one.conj() * two)
            .collect();
        let mut alike = self.back.make_output_vec();
        self.back.process(&mut product, &mut alike).ok()?;
        alike.truncate(2 * self.far + 1);
        let (best, height) = highest(alike.iter().copied().enumerate())?;
        let rest = || {
            let others = |(place, _): &(usize, f64)| place.abs_diff(best) > self.peak;
            alike.iter().copied().enumerate().filter(others)
        };
        let (_, next) = highest(rest())?;
        let rest: Vec<f64> = rest().map(|(_, x)| x).collect();
        let stands_out =
            height.abs() >= OVER_NEXT * next.abs() && height.abs() >= OVER_REST * level(&rest);
        stands_out.then_some(Opinion {
            frames: best as i64 - self.far as i64,
            inverted: height < 0.0,
        })
    }

    /// The spectrum of `samples`, every part of it equally loud on average.
    fn flat(&self, mut samples: Vec<f64>) -> Option<Vec<Complex<f64>>> {
        fade(&mut samples);
        samples.resize(self.forward.len(), 0.0);
        let mut spectrum = self.forward.make_output_vec();
        self.forward.process(&mut samples, &mut spectrum).ok()?;
        // Sums of the powers up to each bin: a band's mean is a difference.
        let mut sums = Vec::with_capacity(spectrum.len() + 1);
        let mut sum = 0.0;
        sums.push(0.0);
        for x in &spectrum {
            sum += x.norm_sqr();
            sums.push(sum);
        }
        let bins = spectrum.len();
        let mean = |bin: usize| {
            let half = bin / 10 + self.band;
            let (from, to) = (bin.saturating_sub(half), (bin + half + 1).min(bins));
            ((sums[to] - sums[from]) / (to - from) as f64).max(0.0)
        };
        let loudest = (0..bins).map(mean).fold(0.0, f64::max);
        for (bin, x) in spectrum.iter_mut().enumerate() {
            // Where a sound has nothing (80 dB below its loudest), it is not
            // made of noise.
            *x /= (mean(bin) + loudest * 1e-8).sqrt().max(f64::MIN_POSITIVE);
        }
        Some(spectrum)
    }
}

/// The level (RMS) of `samples`, 1 at full scale.
fn level(samples: &[f64]) -> f64 {
    let sum: f64 = samples.iter().map(|x| x * x).sum();
    (sum / samples.len().max(1) as f64).sqrt()
}

/// Takes the mean off and fades `samples` in and out over a fiftieth of their
/// length each: a hard edge is a click, and clicks are alike.
fn fade(samples: &mut [f64]) {
    let mean = samples.iter().sum::<f64>() / samples.len().max(1) as f64;
    for x in samples.iter_mut() {
        *x -= mean;
    }
    let fade = samples.len() / 50;
    let gain = |n: usize| 0.5 - 0.5 * (std::f64::consts::PI * n as f64 / fade as f64).cos();
    for (n, x) in samples.iter_mut().take(fade).enumerate() {
        *x *= gain(n);
    }
    for (n, x) in samples.iter_mut().rev().take(fade).enumerate() {
        *x *= gain(n);
    }
}

/// The place that is farthest from 0, and its height.
fn highest(values: impl Iterator<Item = (usize, f64)>) -> Option<(usize, f64)> {
    values.max_by(|a, b| a.1.abs().total_cmp(&b.1.abs()))
}
