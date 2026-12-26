//! Brings a sound to the 16 kHz the network was taught with.

use std::f64::consts::PI;

/// The rate of the network.
pub const RATE: u32 = 16_000;
/// A sample falls between two of the input; so many places there are told apart.
/// All rates that are used in earnest need no other.
const PLACES: usize = 320;
/// So many samples of the output the filter reaches to each side, and up to
/// this frequency it lets the sound through.
const REACH: f64 = 48.0;
const EDGE: f64 = 7_800.0;
/// The shape of Kaiser's window, for some 80 dB.
const KAISER: f64 = 7.857;

pub struct Resampler {
    rate: u32,
    /// The filter for each place, from the newest sample back.
    filters: Vec<f32>,
    /// The taps of one filter.
    taps: usize,
    /// The last samples, twice one after the other, so that they always lie in
    /// one piece.
    last: Vec<f32>,
    newest: usize,
    /// How far the output is behind the input, in steps of 1/RATE of a sample.
    due: u32,
}

impl Resampler {
    pub fn new(rate: u32) -> Self {
        let side = REACH * f64::from(rate) / f64::from(RATE);
        let taps = 2 * side.ceil() as usize + 1;
        let edge = 2.0 * EDGE / f64::from(rate);
        let filters = (0..=PLACES).flat_map(|place| {
            let ago = place as f64 / PLACES as f64;
            let filter: Vec<f64> = (0..taps)
                .map(|tap| {
                    let away = tap as f64 - ago - side;
                    sinc(edge * away) * kaiser(away / (side + 1.0))
                })
                .collect();
            let sum: f64 = filter.iter().sum();
            filter.into_iter().map(move |tap| (tap / sum) as f32)
        });
        Self {
            rate,
            filters: filters.collect(),
            taps,
            last: vec![0.0; 2 * taps],
            newest: 0,
            due: 0,
        }
    }

    pub fn push(&mut self, sample: f32) -> Option<f32> {
        self.newest = self.newest.checked_sub(1).unwrap_or(self.taps - 1);
        self.last[self.newest] = sample;
        self.last[self.newest + self.taps] = sample;
        self.due += RATE;
        if self.due < self.rate {
            return None;
        }
        self.due -= self.rate;
        let ago = f64::from(self.due) / f64::from(RATE);
        let place = (ago * PLACES as f64).round() as usize;
        let filter = &self.filters[place * self.taps..][..self.taps];
        let last = &self.last[self.newest..];
        Some(
            filter
                .iter()
                .zip(last)
                .map(|(tap, sample)| tap * sample)
                .sum(),
        )
    }

    pub fn clear(&mut self) {
        self.last.fill(0.0);
        self.due = 0;
    }
}

fn sinc(x: f64) -> f64 {
    if x == 0.0 {
        1.0
    } else {
        (PI * x).sin() / (PI * x)
    }
}

/// Kaiser's window, but for a factor.
fn kaiser(x: f64) -> f64 {
    bessel(KAISER * (1.0 - x * x).max(0.0).sqrt())
}

/// The modified Bessel function of order 0.
fn bessel(x: f64) -> f64 {
    let mut term = 1.0;
    let mut sum = 1.0;
    for k in 1..40 {
        term *= (x / 2.0 / f64::from(k)).powi(2);
        sum += term;
    }
    sum
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A second of a tone at `rate`, brought to 16 kHz, without the first 100 ms.
    fn tone(resampler: &mut Resampler, hertz: f64) -> Vec<f64> {
        let rate = resampler.rate;
        let turn = 2.0 * PI * hertz / f64::from(rate);
        let sound = (0..rate).map(|i| (turn * f64::from(i)).sin() as f32);
        let out: Vec<f32> = sound.filter_map(|x| resampler.push(x)).collect();
        assert_eq!(out.len(), 16_000);
        out[1_600..].iter().map(|x| f64::from(*x)).collect()
    }

    /// How strong it is, 1 for the tone as it came, and what else there is.
    fn strength(sound: &[f64], hertz: f64) -> (f64, f64) {
        let turn = 2.0 * PI * hertz / f64::from(RATE);
        let part = |wave: fn(f64) -> f64| {
            let sum: f64 = (sound.iter().enumerate())
                .map(|(i, x)| x * wave(turn * i as f64))
                .sum();
            2.0 * sum / sound.len() as f64
        };
        let (sine, cosine) = (part(f64::sin), part(f64::cos));
        let rest = sound.iter().enumerate().map(|(i, x)| {
            let at = turn * i as f64;
            (x - sine * at.sin() - cosine * at.cos()).powi(2)
        });
        let rest: f64 = rest.sum::<f64>() / sound.len() as f64;
        (sine.hypot(cosine), rest.sqrt())
    }

    #[test]
    fn what_the_network_hears_is_kept_and_the_rest_is_gone() {
        for rate in [16_000, 32_000, 44_100, 48_000, 88_200, 96_000, 192_000] {
            let mut resampler = Resampler::new(rate);
            for hertz in [100.0, 1_000.0, 7_200.0] {
                let (is, rest) = strength(&tone(&mut resampler, hertz), hertz);
                assert!((is - 1.0).abs() < 0.001, "{is} of {hertz} Hz at {rate}");
                assert!(rest < 0.000_3, "{rest} beside {hertz} Hz at {rate}");
            }
            for hertz in [8_400.0, 15_000.0, 21_000.0] {
                if hertz < f64::from(rate) / 2.0 {
                    let out = tone(&mut resampler, hertz);
                    let most = out.iter().fold(0.0, |most: f64, x| most.max(x.abs()));
                    assert!(most < 0.000_3, "{most} of {hertz} Hz at {rate}");
                }
            }
        }
    }

    #[test]
    fn a_click_comes_out_where_it_was() {
        for rate in [44_100_u32, 48_000, 50_123] {
            let mut resampler = Resampler::new(rate);
            let out: Vec<f64> = (0..rate)
                .filter_map(|i| resampler.push(if i == rate / 2 { 1.0 } else { 0.0 }))
                .map(f64::from)
                .collect();
            let all: f64 = out.iter().sum();
            let middle = out.iter().enumerate().map(|(i, x)| i as f64 * x);
            let middle = middle.sum::<f64>() / all;
            // Half a second, and the reach of the filter.
            assert!((middle - 8_047.0).abs() < 1.5, "{middle} at {rate}");
            assert!(
                (all - f64::from(RATE) / f64::from(rate)).abs() < 0.001,
                "{all}"
            );
        }
    }

    #[test]
    fn the_bessel_function_is_that_of_the_tables() {
        for (x, wanted) in [
            (0.0, 1.0),
            (1.0, 1.266_065_877_752),
            (5.0, 27.239_871_823_604),
        ] {
            assert!((bessel(x) - wanted).abs() < 1e-9, "{} of {x}", bessel(x));
        }
    }

    #[test]
    fn it_forgets() {
        let mut resampler = Resampler::new(44_100);
        let first: Vec<_> = (0..500).map(|_| resampler.push(0.5)).collect();
        resampler.clear();
        let again: Vec<_> = (0..500).map(|_| resampler.push(0.5)).collect();
        assert_eq!(first, again);
    }
}
