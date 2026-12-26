//! The limiter at the end of a programme, which may work all the time.

use astack_core::{Ahead, TruePeak};

use crate::dynamics::{Lowest, Pole, frames};

/// The gain begins to go down this long before a peak and is down when the peak
/// is heard. That also holds it from one half wave of a bass of 50 Hz to the next, which would be
/// distorted otherwise.
const AHEAD_MS: f64 = 10.0;
/// After a peak the level goes back to what is limited all the time.
const PEAK_MS: f64 = 30.0;
/// What is limited all the time goes towards this part of what is limited now,
/// at one speed up and at another down. As the two hold each other up, a dense
/// passage is forgotten in about two seconds (`FORGOTTEN_MS` by what is missing
/// of `STEADY` to one).
const STEADY: f64 = 0.7;
const BELIEVED_MS: f64 = 200.0;
const FORGOTTEN_MS: f64 = 600.0;
/// The steps a loss of level is counted in. Whole steps add up exactly, so the
/// gain comes back to exactly one, however long the limiter has run.
const STEPS: f64 = (1_u64 << 30) as f64;
/// The most the level goes down, in nepers: less than one step is left then.
const MOST: f64 = 21.0;
/// A way is done when less than half of one part in so many of a neper is left,
/// which nobody hears.
const FINEST: f64 = 1e5;

/// Keeps a programme under a ceiling, between its samples too, as a codec or a
/// converter will make them. It is exact to 0.2 dB
/// between the samples for sound up to 20 kHz. What lies closer to half the rate,
/// and a short burst of 20 kHz at 44.1 kHz, gets further over it there: noise up
/// to half the rate by 1.3 dB, a burst right at it by over 2 dB.
///
/// It is made to work all the time: a short peak is over at once, and dense
/// music stays at one level instead of pumping. Both sides get the same gain.
/// What is under the ceiling comes out as it went in, bit for bit, also after
/// it was limited: nearly so after some seconds, to the last bit within half a
/// minute.
pub struct TruePeakLimiter {
    ceiling: f64,
    peaks: TruePeak,
    /// The highest from the frame before to the one that is looked at.
    before: f64,
    /// By how much the level is to go down, in nepers: now, and all the time.
    down: Pole,
    steady: Pole,
    ahead: Ahead,
    lowest: Lowest,
    smooth: [Mean; 2],
}

impl TruePeakLimiter {
    /// A limiter at `ceiling` (linear, over 0) for sound at `rate`.
    #[must_use]
    pub fn new(rate: u32, ceiling: f64) -> Self {
        let half = (frames(AHEAD_MS, rate) / 2).max(1);
        let peaks = TruePeak::new(rate);
        Self {
            ceiling: ceiling.max(f64::MIN_POSITIVE),
            before: 0.0,
            down: Pole::new(0.0, PEAK_MS, rate, 0.0, FINEST),
            steady: Pole::new(BELIEVED_MS, FORGOTTEN_MS, rate, 0.0, FINEST),
            ahead: Ahead::new(peaks.latency() + 2 * half),
            peaks,
            lowest: Lowest::new(2 * half + 1),
            smooth: [Mean::new(half + 1), Mean::new(half + 1)],
        }
    }

    /// Frames of delay it adds.
    #[must_use]
    pub fn latency(&self) -> usize {
        self.ahead.frames()
    }

    /// Forgets the sound that waits. The level it has come to stays and goes
    /// back as always.
    pub fn restart(&mut self) {
        self.ahead.clear();
        self.peaks.restart();
        self.before = 0.0;
    }

    /// Runs one block through it, in place. The lowest gain it used comes
    /// back: one when it changed nothing.
    pub fn process(&mut self, sound: [&mut [f64]; 2]) -> f64 {
        let [left, right] = sound;
        let mut deepest = 1.0_f64;
        for (l, r) in left.iter_mut().zip(right.iter_mut()) {
            let peak = self.peaks.next(*l, *r);
            let level = peak.max(self.before);
            self.before = peak;
            let gain = self.gain(level);
            deepest = deepest.min(gain);
            let (out_l, out_r) = self.ahead.next((*l, *r));
            *l = out_l * gain;
            *r = out_r * gain;
        }
        deepest
    }

    /// Takes the newest level; gives the gain of the frame that is heard.
    fn gain(&mut self, level: f64) -> f64 {
        let over = (level / self.ceiling).ln().clamp(0.0, MOST);
        let steady = self.steady.towards(self.down.at() * STEADY);
        let down = self.down.towards(over.max(steady));
        let asked = if down == 0.0 { 1.0 } else { (-down).exp() };
        let mut under = ((1.0 - self.lowest.next(asked)) * STEPS).ceil() as u64;
        let mut parts = 1.0;
        for mean in &mut self.smooth {
            under = mean.sum(under);
            parts *= mean.frames();
        }
        1.0 - under as f64 / (STEPS * parts)
    }
}

/// The last values together, in whole steps.
struct Mean {
    last: Box<[u64]>,
    at: usize,
    sum: u64,
}

impl Mean {
    fn new(frames: usize) -> Self {
        Self {
            last: vec![0; frames].into(),
            at: 0,
            sum: 0,
        }
    }

    fn frames(&self) -> f64 {
        self.last.len() as f64
    }

    /// Takes a value; gives the sum of the last ones.
    fn sum(&mut self, value: u64) -> u64 {
        if let Some(slot) = self.last.get_mut(self.at) {
            self.sum += value;
            self.sum -= core::mem::replace(slot, value);
        }
        self.at = (self.at + 1) % self.last.len();
        self.sum
    }
}

#[cfg(test)]
mod tests {
    use core::f64::consts::TAU;

    use super::*;

    const RATE: u32 = 48_000;

    /// A row of numbers between -1 and 1 that is always the same.
    fn noise(seed: u64) -> impl Iterator<Item = f64> {
        let mut state = seed | 1;
        std::iter::repeat_with(move || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state >> 11) as f64 / (1_u64 << 52) as f64 - 1.0
        })
    }

    fn sine(hz: f64, high: f64, frames: usize) -> Vec<f64> {
        (0..frames)
            .map(|k| high * (TAU * hz * k as f64 / f64::from(RATE) + 0.4).sin())
            .collect()
    }

    /// What comes out, without the delay in front.
    fn run(limiter: &mut TruePeakLimiter, sound: &[f64], block: usize) -> Vec<f64> {
        let mut left = sound.to_vec();
        left.resize(sound.len() + limiter.latency(), 0.0);
        let mut right: Vec<f64> = left.iter().map(|x| -0.5 * x).collect();
        for (l, r) in left.chunks_mut(block).zip(right.chunks_mut(block)) {
            limiter.process([l, r]);
        }
        assert!(
            left.iter()
                .zip(&right)
                .all(|(l, r)| (l * 0.5 + r).abs() < 1e-12)
        );
        left.split_off(limiter.latency())
    }

    fn highest(sound: &[f64]) -> f64 {
        sound.iter().fold(0.0, |m, x| m.max(x.abs()))
    }

    /// The highest magnitude at 32 points for each sample, from a longer row of
    /// samples than the limiter looks at.
    fn between(sound: &[f64]) -> f64 {
        const SIDE: usize = 100;
        let mut high = highest(sound);
        for part in 1..32 {
            let taps: Vec<f64> = (0..2 * SIDE)
                .map(|k| {
                    let x = k as f64 - (SIDE - 1) as f64 - f64::from(part) / 32.0;
                    let turn = TAU / 2.0 * x;
                    turn.sin() / turn * (turn / (2.0 * SIDE as f64)).cos().powi(2)
                })
                .collect();
            for around in sound.windows(2 * SIDE) {
                let point: f64 = around.iter().zip(&taps).map(|(a, b)| a * b).sum();
                high = high.max(point.abs());
            }
        }
        high
    }

    #[test]
    fn under_the_ceiling_every_bit_stays() {
        let mut limiter = TruePeakLimiter::new(RATE, 0.9);
        assert_eq!(limiter.latency(), 480 + 24);
        let sound = sine(997.0, 0.89, 20_000);
        assert_eq!(run(&mut limiter, &sound, 128), sound);
    }

    #[test]
    fn it_begins_with_silence_as_long_as_its_delay() {
        let mut limiter = TruePeakLimiter::new(RATE, 1.0);
        let wait = limiter.latency();
        let (mut left, mut right) = (vec![0.5; 2_000], vec![0.25; 2_000]);
        assert_eq!(limiter.process([&mut left, &mut right]), 1.0);
        assert!(left[..wait].iter().all(|x| *x == 0.0));
        assert!(left[wait..].iter().all(|x| *x == 0.5));
        limiter.restart();
        let (mut left, mut right) = (vec![0.1; 2_000], vec![0.2; 2_000]);
        limiter.process([&mut left, &mut right]);
        assert!(left[..wait].iter().all(|x| *x == 0.0));
        assert!(left[wait..].iter().all(|x| *x == 0.1));
    }

    #[test]
    fn a_restart_forgets_a_peak_that_was_not_heard_yet() {
        let mut limiter = TruePeakLimiter::new(RATE, 1.0);
        let (mut left, mut right) = ([0.0; 100], [0.0; 100]);
        left[99] = 0.99;
        left[98] = -0.99;
        limiter.process([&mut left, &mut right]);
        limiter.restart();
        let (mut left, mut right) = ([0.5; 2_000], [0.0; 2_000]);
        assert_eq!(limiter.process([&mut left, &mut right]), 1.0);
    }

    #[test]
    fn nothing_gets_over_the_ceiling_between_the_samples_either() {
        for (seed, drive) in [(1, 2.0), (5, 6.0), (9, 20.0)] {
            // A tone at a quarter of the rate, whose peaks lie between the
            // samples, and noise; loud and quiet parts.
            let sound: Vec<f64> = noise(seed)
                .take(12_000)
                .enumerate()
                .map(|(k, x)| {
                    let part = if k / 1_500 % 2 == 0 { 1.0 } else { 0.2 };
                    let tone = (TAU * (k as f64 / 4.0 + 0.125)).sin();
                    drive * part * (tone + 0.1 * x)
                })
                .collect();
            assert!(between(&sound) > 1.2 * highest(&sound));
            let out = run(&mut TruePeakLimiter::new(RATE, 0.8), &sound, 64);
            assert!(highest(&out) <= 0.8 + 1e-9);
            let high = between(&out) / 0.8;
            assert!((0.95..1.02).contains(&high), "drive {drive}: {high}");
        }
    }

    #[test]
    fn a_tone_whose_peaks_lie_between_its_samples_is_seen() {
        // At a quarter of the rate, all samples at 0.707 of the peak.
        let sound: Vec<f64> = (0..8_000)
            .map(|k| 1.3 * (TAU * (f64::from(k) / 4.0 + 0.125)).sin())
            .collect();
        assert!(highest(&sound) < 0.92);
        let out = run(&mut TruePeakLimiter::new(RATE, 1.0), &sound, 128);
        let high = highest(&out[2_000..6_000]);
        assert!((high - 0.5_f64.sqrt()).abs() < 1e-3, "{high}");
    }

    /// The share of what is not the tone, in dB.
    fn distortion(sound: &[f64], hz: f64) -> f64 {
        let (mut re, mut im, mut all) = (0.0, 0.0, 0.0);
        for (k, x) in sound.iter().enumerate() {
            let turn = TAU * hz * k as f64 / f64::from(RATE);
            re += x * turn.cos();
            im += x * turn.sin();
            all += x * x;
        }
        let tone = 2.0 * (re * re + im * im) / sound.len() as f64;
        10.0 * ((all - tone).max(1e-300) / all).log10()
    }

    #[test]
    fn a_loud_bass_stays_clean() {
        for (hz, most) in [(50.0, -100.0), (80.0, -100.0), (30.0, -50.0)] {
            let sound = sine(hz, 2.0, 4 * 48_000);
            let out = run(&mut TruePeakLimiter::new(RATE, 1.0), &sound, 128);
            assert!((highest(&out[96_000..144_000]) - 1.0).abs() < 1e-3);
            let is = distortion(&out[96_000..144_000], hz);
            assert!(is < most, "{hz} Hz: {is} dB");
        }
    }

    /// How far a quiet sound is down, in dB, `ms` after `loud_ms` of a loud one.
    fn down_after(loud_ms: usize, ms: usize) -> f64 {
        let loud = 48 * loud_ms;
        let mut sound = vec![2.0; loud];
        sound.resize(loud + 48 * 4_000, 0.1);
        let out = run(&mut TruePeakLimiter::new(RATE, 1.0), &sound, 128);
        20.0 * (out[loud + 48 * ms] / 0.1).log10()
    }

    #[test]
    fn a_short_peak_is_over_at_once_and_a_dense_passage_stays_level() {
        // 10 ms are held, then a third is left of 6 dB after each 30 ms.
        let short = down_after(1, 60);
        assert!((-1.8..-1.2).contains(&short), "{short}");
        let dense = down_after(3_000, 60);
        assert!((-4.9..-4.0).contains(&dense), "{dense}");
        let later = down_after(3_000, 660);
        assert!((-3.4..-3.0).contains(&later), "{later}");
    }

    #[test]
    fn the_level_goes_down_before_a_peak_and_comes_back_whole() {
        let mut sound = vec![0.5; 48_000 * 30];
        sound[10_000] = 3.0;
        let mut limiter = TruePeakLimiter::new(RATE, 1.0);
        let out = run(&mut limiter, &sound, 128);
        assert!((out[10_000] - 1.0).abs() < 0.01, "{}", out[10_000]);
        assert_eq!(out[10_000 - 505], 0.5);
        for pair in out[9_400..10_000].windows(2) {
            assert!((0.0..0.002).contains(&(pair[0] - pair[1])), "{pair:?}");
        }
        assert_eq!(out.last(), Some(&0.5));
    }

    #[test]
    fn it_says_how_far_it_went_down() {
        let mut limiter = TruePeakLimiter::new(RATE, 0.5);
        let (mut left, mut right) = ([0.1; 3_000], [2.0; 3_000]);
        let deepest = limiter.process([&mut left, &mut right]);
        // The sound begins at once, which swings a little over its level.
        assert!((0.2..0.25).contains(&deepest), "{deepest}");
    }

    #[test]
    fn the_size_of_the_blocks_makes_no_difference() {
        let sound: Vec<f64> = noise(9).map(|x| x * 3.0).take(6_000).collect();
        let whole = run(&mut TruePeakLimiter::new(RATE, 0.9), &sound, 6_000);
        for block in [1, 7, 128, 1_000] {
            let mut limiter = TruePeakLimiter::new(RATE, 0.9);
            assert_eq!(run(&mut limiter, &sound, block), whole);
        }
    }

    #[test]
    fn a_ceiling_that_is_none_lets_nothing_through() {
        for ceiling in [0.0, -1.0, f64::NAN] {
            for level in [0.5, 10.0, 1e6] {
                let mut limiter = TruePeakLimiter::new(RATE, ceiling);
                let out = run(&mut limiter, &[level; 3_000], 100);
                assert!(highest(&out) < 1e-8 * level, "{ceiling}: {}", highest(&out));
            }
        }
    }

    #[test]
    fn a_broken_sample_does_not_switch_it_off() {
        for broken in [f64::INFINITY, f64::NEG_INFINITY, f64::NAN, 1e300] {
            let mut limiter = TruePeakLimiter::new(RATE, 1.0);
            let (mut left, mut right) = ([0.5; 1_000], [0.5; 1_000]);
            left[500] = broken;
            limiter.process([&mut left, &mut right]);
            let mut out = vec![2.0; 48_000 * 40];
            let mut other = out.clone();
            for (l, r) in out.chunks_mut(128).zip(other.chunks_mut(128)) {
                limiter.process([l, r]);
            }
            let after = &out[2_000..];
            assert!(highest(after) <= 1.0 + 1e-9, "{broken}: {}", highest(after));
            assert!((out[48_000 * 39] - 1.0).abs() < 1e-3, "{broken}");
        }
    }

    #[test]
    fn at_every_rate_it_holds_what_one_can_hear() {
        for rate in [44_100, 48_000, 96_000, 192_000_u32] {
            // Sixty tones up to 20 kHz.
            let mut chance = noise(u64::from(rate)).map(|x| 0.5 + 0.5 * x);
            let tones: Vec<(f64, f64)> = (0..60)
                .filter_map(|_| Some((20_000.0 * chance.next()?, chance.next()?)))
                .collect();
            let sound: Vec<f64> = (0..6_000)
                .map(|k| {
                    let at = f64::from(k) / f64::from(rate);
                    tones
                        .iter()
                        .map(|(hz, turn)| (TAU * (hz * at + turn)).sin())
                        .sum()
                })
                .collect();
            let out = run(&mut TruePeakLimiter::new(rate, 1.0), &sound, 128);
            // Without the ends, which are cut and so have sound over 20 kHz.
            let high = between(&out[300..5_700]);
            assert!((0.98..1.0233).contains(&high), "{rate}: {high}");
        }
    }
}
