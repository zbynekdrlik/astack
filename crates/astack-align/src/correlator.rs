//! One piece of sound slid along another, to find where they are most alike.

use std::sync::Arc;

use realfft::num_complex::Complex;
use realfft::{ComplexToReal, RealFftPlanner, RealToComplex};

/// Nearer than this to the best place, others belong to it, seconds.
const PEAK: f64 = 0.002;
/// The band by which the spectrum is flattened reaches so far to both sides,
/// Hz, and a tenth of its middle more.
const BAND: f64 = 20.0;
/// Only this part of the spectrum is compared, Hz. Voices and instruments are
/// here; above it there is often only what devices add, and that may be the
/// same in both.
const FROM: f64 = 80.0;
const TO: f64 = 8_000.0;
/// What is this much softer than the loudest band is not made as loud as the
/// others (50 dB).
const SOFT_BAND: f64 = 1e-5;
/// The loudness over time is evened out by so much to both sides, seconds, and
/// what is 20 dB under the mean is not made as loud as the rest.
const MOMENT: f64 = 0.025;
const SOFT_MOMENT: f64 = 0.01;
/// No sample stays higher than so many times what is around it: a click would.
const HIGHEST: f64 = 3.0;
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
    /// The bins that are compared: from the first to the one after the last.
    compared: (usize, usize),
    /// Frames over which the loudness is evened out to both sides.
    moment: usize,
    forward: Arc<dyn RealToComplex<f64>>,
    back: Arc<dyn ComplexToReal<f64>>,
}

impl Correlator {
    /// For a first piece of `length` frames and offsets up to `far` both ways.
    pub fn new(length: usize, far: usize, rate: u32) -> Self {
        // Long enough that the ends do not meet at any place looked at.
        let size = (length + 2 * far).next_power_of_two();
        let rate = f64::from(rate);
        let bin = |hz: f64| (hz * size as f64 / rate).ceil() as usize;
        let mut planner = RealFftPlanner::new();
        Self {
            far,
            peak: (PEAK * rate) as usize,
            band: bin(BAND),
            compared: (bin(FROM), bin(TO) + 1),
            moment: (MOMENT * rate) as usize,
            forward: planner.plan_fft_forward(size),
            back: planner.plan_fft_inverse(size),
        }
    }

    /// The best place of `first` in `second`, which starts `far` frames earlier
    /// and ends `far` later. Nothing when one of them is silent or the best
    /// place may be an accident.
    pub fn opinion(&self, mut first: Vec<f64>, mut second: Vec<f64>) -> Option<Opinion> {
        for samples in [&mut first, &mut second] {
            without_mean(samples);
            if level(samples) < SILENT {
                return None;
            }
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
        stands_out(height.abs(), next.abs(), level(&rest)).then_some(Opinion {
            frames: best as i64 - self.far as i64,
            inverted: height < 0.0,
        })
    }

    /// The spectrum of `samples`, equally loud at every moment and in every
    /// band. So neither a click nor a tone speaks for the whole window.
    fn flat(&self, mut samples: Vec<f64>) -> Option<Vec<Complex<f64>>> {
        even_out(&mut samples, self.moment);
        fade(&mut samples);
        samples.resize(self.forward.len(), 0.0);
        let mut spectrum = self.forward.make_output_vec();
        self.forward.process(&mut samples, &mut spectrum).ok()?;
        let powers: Vec<f64> = spectrum.iter().map(Complex::norm_sqr).collect();
        let around = means(&powers, |bin| bin / 10 + self.band);
        let soft = SOFT_BAND * around.iter().copied().fold(0.0, f64::max);
        let (from, to) = self.compared;
        for (bin, (x, power)) in spectrum.iter_mut().zip(around).enumerate() {
            if (from..to).contains(&bin) {
                *x /= (power + soft).sqrt();
            } else {
                *x = Complex::ZERO;
            }
        }
        Some(spectrum)
    }
}

/// Whether the best place is no accident, by its height, that of the next best
/// and the level of all others.
fn stands_out(height: f64, next: f64, rest: f64) -> bool {
    height >= OVER_NEXT * next && height >= OVER_REST * rest
}

/// Makes every moment equally loud, by what is `half` a moment around it.
fn even_out(samples: &mut [f64], half: usize) {
    let powers: Vec<f64> = samples.iter().map(|x| x * x).collect();
    let soft = SOFT_MOMENT * level(samples).powi(2);
    for (x, power) in samples.iter_mut().zip(means(&powers, |_| half)) {
        *x = (*x / (power + soft).sqrt()).clamp(-HIGHEST, HIGHEST);
    }
}

/// The mean of `powers` around every place, `half` of the place to both sides,
/// as far as there are any.
fn means(powers: &[f64], half: impl Fn(usize) -> usize) -> Vec<f64> {
    // Sums up to each place: the sum of a part is a difference.
    let mut sums = Vec::with_capacity(powers.len() + 1);
    let mut sum = 0.0;
    sums.push(0.0);
    for power in powers {
        sum += power;
        sums.push(sum);
    }
    (0..powers.len())
        .map(|place| {
            let from = place.saturating_sub(half(place));
            let to = (place + half(place) + 1).min(powers.len());
            ((sums[to] - sums[from]) / (to - from) as f64).max(0.0)
        })
        .collect()
}

/// The level (RMS) of `samples`, 1 at full scale.
fn level(samples: &[f64]) -> f64 {
    let sum: f64 = samples.iter().map(|x| x * x).sum();
    (sum / samples.len().max(1) as f64).sqrt()
}

/// Takes the mean off: a constant is no sound.
fn without_mean(samples: &mut [f64]) {
    let mean = samples.iter().sum::<f64>() / samples.len().max(1) as f64;
    for x in samples {
        *x -= mean;
    }
}

/// Fades `samples` in and out over a fiftieth of their length each: a hard edge
/// is a click, and clicks are alike.
fn fade(samples: &mut [f64]) {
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

#[cfg(test)]
mod tests {
    use super::*;

    fn near(is: &[f64], known: &[f64]) {
        assert_eq!(is.len(), known.len());
        for (is, known) in is.iter().zip(known) {
            assert!((is - known).abs() < 1e-12, "{is} is not {known}");
        }
    }

    #[test]
    fn a_mean_reaches_as_far_as_there_is_something() {
        let powers = [1.0, 2.0, 6.0, 3.0, 8.0];
        near(&means(&powers, |_| 0), &powers);
        near(
            &means(&powers, |_| 1),
            &[1.5, 3.0, 11.0 / 3.0, 17.0 / 3.0, 5.5],
        );
        // Each place has a reach of its own.
        near(&means(&powers, |place| place), &[1.0, 3.0, 4.0, 4.0, 4.0]);
    }

    #[test]
    fn a_piece_begins_and_ends_softly() {
        let mut samples = vec![1.0; 200];
        fade(&mut samples);
        near(
            &samples[..5],
            &[
                0.0,
                0.146_446_609_406_726_2,
                0.5,
                0.853_553_390_593_273_8,
                1.0,
            ],
        );
        near(
            &samples[195..],
            &[
                1.0,
                0.853_553_390_593_273_8,
                0.5,
                0.146_446_609_406_726_2,
                0.0,
            ],
        );
        assert!(samples[4..196].iter().all(|x| *x == 1.0));
    }

    /// The power of a flattened spectrum in twelve parts of what is compared.
    fn parts(correlator: &Correlator, samples: Vec<f64>) -> Vec<f64> {
        let spectrum = correlator.flat(samples).unwrap();
        let (from, to) = correlator.compared;
        let outside = (spectrum.iter().enumerate()).filter(|(bin, _)| !(from..to).contains(bin));
        assert!(outside.map(|(_, x)| x.norm_sqr()).all(|power| power == 0.0));
        let part = (to - from).div_ceil(12);
        (spectrum[from..to].chunks(part))
            .map(|bins| bins.iter().map(Complex::norm_sqr).sum::<f64>() / bins.len() as f64)
            .collect()
    }

    #[test]
    fn soft_bands_are_made_as_loud_as_others_but_not_the_softest() {
        const RATE: u32 = 48_000;
        let correlator = Correlator::new(RATE as usize, 480, RATE);
        // 48960 frames in 65536 places of 0.732 Hz each.
        assert_eq!(correlator.compared, (110, 10_924));
        assert_eq!(
            (correlator.band, correlator.moment, correlator.peak),
            (28, 1_200, 96)
        );
        let mut state = 1_u64;
        let mut noise = || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state >> 11) as f64 / (1_u64 << 52) as f64 - 1.0
        };
        // Noise that falls by 6 dB an octave over 100 Hz, near 38 dB in all.
        let mut low = 0.0;
        let falling: Vec<f64> = (0..RATE)
            .map(|_| {
                low += 0.013 * (noise() - low);
                low
            })
            .collect();
        for power in parts(&correlator, falling.clone()) {
            assert!((0.75..1.25).contains(&power), "{power}");
        }
        // The same three times over: 100 dB and more, too soft at the top.
        let mut steep = falling;
        for _ in 0..2 {
            let mut low = 0.0;
            for x in &mut steep {
                low += 0.013 * (*x - low);
                *x = low;
            }
        }
        let steep = parts(&correlator, steep);
        assert!(steep[0] > 0.1 && steep[11] < 0.001, "{steep:?}");
    }

    #[test]
    fn a_tone_counts_for_a_tenth_of_its_height_to_both_sides() {
        const RATE: u32 = 48_000;
        let correlator = Correlator::new(RATE as usize, 480, RATE);
        let mut state = 1_u64;
        let samples = (0..RATE).map(|n| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            let noise = (state >> 11) as f64 / (1_u64 << 52) as f64 - 1.0;
            noise * 0.1 + (std::f64::consts::TAU * 4_000.0 * f64::from(n) / f64::from(RATE)).sin()
        });
        let spectrum = correlator.flat(samples.collect()).unwrap();
        let power = |hz: f64| {
            let bin = (hz * 65_536.0 / f64::from(RATE)) as usize;
            let bins = &spectrum[bin - 30..bin + 30];
            bins.iter().map(Complex::norm_sqr).sum::<f64>() / 60.0
        };
        for near in [3_700.0, 4_300.0] {
            assert!(power(near) < 0.05, "{near}: {}", power(near));
        }
        for far in [3_500.0, 4_600.0] {
            assert!(power(far) > 0.5, "{far}: {}", power(far));
        }
    }

    #[test]
    fn a_best_place_stands_out_from_the_next_and_from_all() {
        assert!(stands_out(14.0, 10.0, 2.0));
        assert!(!stands_out(13.9, 1.0, 2.0));
        assert!(stands_out(1.4, 1.0, 0.1));
        assert!(!stands_out(1.2, 1.0, 0.1));
    }

    #[test]
    fn every_moment_is_made_equally_loud_but_not_a_pause() {
        // Loud, soft, all but silent; then a click among nothing.
        let mut samples = Vec::new();
        for height in [2.0, -0.4, 0.002, 0.0] {
            samples.extend([height; 100]);
        }
        samples[350] = 20.0;
        let mean = (4.0 + 0.16 + 0.000_004 + 4.0) / 4.0;
        let known = |height: f64| height / (height * height + 0.01 * mean).sqrt();
        even_out(&mut samples, 5);
        near(&[samples[50]], &[known(2.0)]);
        near(&[samples[150]], &[known(-0.4)]);
        near(&[samples[250]], &[known(0.002)]);
        near(&[samples[300], samples[350]], &[0.0, 3.0]);
        samples = vec![0.0; 9];
        samples[4] = -1.0;
        even_out(&mut samples, 9);
        near(&[samples[4]], &[-(1.0 / (1.01 / 9.0_f64)).sqrt()]);
    }

    #[test]
    fn a_constant_goes() {
        let mut samples = [3.0, 5.0, 4.0, 8.0];
        without_mean(&mut samples);
        near(&samples, &[-2.0, 0.0, -1.0, 3.0]);
    }
}
