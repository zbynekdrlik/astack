//! How high the sound gets between its samples too.

use core::f64::consts::PI;

/// The sound is looked at so often a second at least: at 352.8 kHz the peak of a
/// tone of 20 kHz is missed by 0.14 dB at most.
const FINEST: u32 = 352_800;
/// The samples on each side that a point between two samples is made of.
const SIDE: usize = 24;
const TAPS: usize = 2 * SIDE;
/// The shape of the window, 100 dB down at its sides.
const KAISER: f64 = 10.0;

/// Finds the peaks of a stereo sound as a converter or a codec would make
/// them, which are up to some dB over the highest sample. For sound up to
/// 20 kHz it is exact to 0.2 dB; what lies closer to half the rate, and a short
/// burst of 20 kHz at 44.1 kHz, it sees too low.
///
/// It gives them [`TruePeak::latency`] frames late.
pub struct TruePeak {
    /// The last samples of both sides, twice in a row, so that the last
    /// `TAPS` of them always lie together.
    past: [[f64; 2 * TAPS]; 2],
    at: usize,
    /// What makes each of the points between two samples.
    points: Box<[[f64; TAPS]]>,
}

impl TruePeak {
    /// For sound at `rate`.
    #[must_use]
    pub fn new(rate: u32) -> Self {
        let parts = FINEST
            .div_ceil(rate.max(1))
            .clamp(1, 64)
            .next_power_of_two();
        Self {
            past: [[0.0; 2 * TAPS]; 2],
            at: 0,
            points: (1..parts)
                .map(|part| point(f64::from(part) / f64::from(parts)))
                .collect(),
        }
    }

    /// So many frames after a frame went in, [`TruePeak::next`] tells of it.
    #[must_use]
    pub const fn latency(&self) -> usize {
        SIDE
    }

    /// Forgets the sound so far.
    pub fn restart(&mut self) {
        self.past = [[0.0; 2 * TAPS]; 2];
    }

    /// Takes a frame. Gives the highest magnitude of both sides from the frame
    /// [`TruePeak::latency`] ago up to the one after it.
    pub fn next(&mut self, left: f64, right: f64) -> f64 {
        let at = self.at;
        self.at = (at + 1) % TAPS;
        let mut highest = 0.0_f64;
        for (past, sample) in self.past.iter_mut().zip([left, right]) {
            for place in [at, at + TAPS] {
                if let Some(slot) = past.get_mut(place) {
                    *slot = sample;
                }
            }
            let Some(last) = past.get(at + 1..=at + TAPS) else {
                continue;
            };
            for sample in last.iter().skip(SIDE - 1).take(2) {
                highest = highest.max(sample.abs());
            }
            for point in &self.points {
                let sum: f64 = point.iter().zip(last).map(|(a, b)| a * b).sum();
                highest = highest.max(sum.abs());
            }
        }
        highest
    }
}

/// What the samples around count for at the place `part` (between 0 and 1) of
/// the way from the middle sample to the next one.
fn point(part: f64) -> [f64; TAPS] {
    let mut taps = [0.0; TAPS];
    for (k, tap) in taps.iter_mut().enumerate() {
        let x = k as f64 - (SIDE - 1) as f64 - part;
        let wide = x / SIDE as f64;
        *tap = (PI * x).sin() / (PI * x) * bessel(KAISER * (1.0 - wide * wide).max(0.0).sqrt());
    }
    let sum: f64 = taps.iter().sum();
    taps.map(|tap| tap / sum)
}

/// The modified Bessel function of order zero.
fn bessel(x: f64) -> f64 {
    let (mut term, mut sum) = (1.0, 1.0);
    for k in 1..40 {
        term *= (x / (2.0 * f64::from(k))).powi(2);
        sum += term;
    }
    sum
}

#[cfg(test)]
mod tests {
    use core::f64::consts::TAU;

    use super::*;

    /// The highest the detector gives for a tone, after it has settled.
    fn seen(rate: u32, hz: f64, turn: f64) -> f64 {
        let mut peaks = TruePeak::new(rate);
        let mut highest = 0.0_f64;
        for k in 0..6_000 {
            let x = (TAU * (hz * f64::from(k) / f64::from(rate) + turn)).sin();
            let peak = peaks.next(0.1 * x, x);
            if k > 200 {
                highest = highest.max(peak);
            }
        }
        20.0 * highest.log10()
    }

    #[test]
    fn a_tone_is_as_high_as_it_is_wherever_its_samples_lie() {
        for rate in [44_100, 48_000, 96_000, 192_000] {
            for turn in [0.0, 0.05, 0.125] {
                for part in [100.0, 12.0, 7.0, 4.0, 3.0, 2.5] {
                    let hz = f64::from(rate) / part;
                    if hz > 20_000.0 {
                        continue;
                    }
                    let is = seen(rate, hz, turn);
                    assert!((-0.17..0.01).contains(&is), "{rate} / {part}: {is} dB");
                }
            }
        }
    }

    #[test]
    fn it_tells_of_a_frame_as_late_as_it_says() {
        for (left, right) in [(1.0, 0.0), (0.0, -1.0)] {
            let mut peaks = TruePeak::new(48_000);
            let told: Vec<f64> = (0..100)
                .map(|k| {
                    if k == 10 {
                        peaks.next(left, right)
                    } else {
                        peaks.next(0.0, 0.0)
                    }
                })
                .collect();
            let at = 10 + peaks.latency();
            // The frame itself ends the part before it and begins its own.
            assert_eq!(told[at - 1], 1.0);
            assert_eq!(told[at], 1.0);
            assert!(told[at - 2] < 0.3 && told[at + 1] < 0.3);
            assert!(told[..10].iter().all(|x| *x == 0.0));
            assert!(told[10 + TAPS..].iter().all(|x| *x == 0.0));
        }
    }

    #[test]
    fn a_restart_forgets_the_sound() {
        let mut peaks = TruePeak::new(48_000);
        for _ in 0..30 {
            peaks.next(1.0, 1.0);
        }
        peaks.restart();
        assert_eq!(peaks.next(0.0, 0.0), 0.0);
    }

    #[test]
    fn the_window_is_the_one_it_says() {
        // Values of I0 from the tables.
        for (x, is) in [
            (0.0, 1.0),
            (1.0, 1.266_065_877_752_008_4),
            (10.0, 2_815.716_628_466_254),
        ] {
            assert!((bessel(x) / is - 1.0).abs() < 1e-12, "{x}: {}", bessel(x));
        }
        let half = point(0.5);
        for (a, b) in half.iter().zip(half.iter().rev()) {
            assert!((a - b).abs() < 1e-12);
        }
        assert!((half.iter().sum::<f64>() - 1.0).abs() < 1e-12);
    }

    #[test]
    fn it_looks_often_enough_at_every_rate() {
        for (rate, points) in [
            (44_100, 7),
            (48_000, 7),
            (88_200, 3),
            (96_000, 3),
            (192_000, 1),
            (384_000, 0),
            (0, 63),
        ] {
            assert_eq!(TruePeak::new(rate).points.len(), points, "{rate}");
        }
    }
}
