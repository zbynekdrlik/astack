//! How strong a sound is by frequency, for a picture of it.
//!
//! It tells the level in 57 bands of a sixth of an octave, from 31 Hz to 20 kHz,
//! as the ear hears distances. Noise that sounds even (pink) is a level line. A
//! tone at full scale in both channels is 0 dB in its band, and all bands
//! together hold the energy of the sound between them.
//!
//! What it says is of about the last second: it looks at some 0.7 seconds at
//! once, a dozen times a second, and smooths over a quarter of a second more. A
//! new sound is nearly at its level after a second, and one that stops falls by
//! 10 dB in about a second and by 40 in some three. So it shows the colour of a
//! sound and not its single hits. The three lowest bands run into each other a
//! little.
//!
//! Two of them, before and behind some processing, can be compared band by band.
//! Make or restart both together and feed them the same blocks; then they say
//! something new at the same time. That the processing takes some milliseconds
//! hardly shows, a tenth of a dB for five.
//!
//! It allocates only when it is made, but it computes for some milliseconds at once
//! and belongs beside the sound thread.

#![forbid(unsafe_code)]

use std::f64::consts::PI;
use std::sync::Arc;

use astack_core::SettingError;
use astack_core::setting::check;
use rustfft::num_complex::Complex;
use rustfft::{Fft, FftPlanner};

/// The bands, each a sixth of an octave wide.
pub const BANDS: usize = 57;
/// The band around 1 kHz.
const AT_1_KHZ: f64 = 30.0;
/// The window is at least so long, in seconds, and there are so many steps in it.
const WINDOW: f64 = 0.5;
const STEPS: usize = 8;
/// Two thirds of the way to a new level take so long, in seconds.
const SMOOTH: f64 = 0.25;
/// Nothing is softer, in dB.
const FLOOR: f64 = -120.0;
/// Nothing is louder than this, 24 dB over full scale, but a broken sample.
const LOUDEST: f32 = 16.0;

/// The middle of a band, in Hz.
#[must_use]
pub fn middle(band: usize) -> f64 {
    1_000.0 * 2_f64.powf((band as f64 - AT_1_KHZ) / 6.0)
}

/// Looks at one stereo sound.
pub struct Spectrum {
    fft: Arc<dyn Fft<f32>>,
    shape: Vec<f32>,
    /// For each band its first bin and the weights from there on.
    weights: Vec<(usize, Vec<f32>)>,
    /// The last samples, left and right as one number, a ring, and the place of
    /// the oldest.
    sound: Vec<Complex<f32>>,
    oldest: usize,
    /// The samples until it looks again.
    left: usize,
    bins: Vec<Complex<f32>>,
    scratch: Vec<Complex<f32>>,
    /// How much of a new look is taken over.
    new: f64,
    energies: [f64; BANDS],
    levels: [f64; BANDS],
}

impl Spectrum {
    /// For sound at `rate`.
    ///
    /// # Errors
    ///
    /// Fails when `rate` is not between 44100 and 384000.
    pub fn new(rate: u32) -> Result<Self, SettingError> {
        let rate = f64::from(rate);
        check(&[("a rate (Hz) of", rate, 44_100.0, 384_000.0)])?;
        let size = ((rate * WINDOW) as usize).next_power_of_two();
        let fft = FftPlanner::new().plan_fft_forward(size);
        let turn = 2.0 * PI / size as f64;
        let shape: Vec<f64> = (0..size)
            .map(|i| 0.5 - 0.5 * (turn * i as f64).cos())
            .collect();
        // A tone at full scale has an energy of a half in each channel. It
        // shows at its frequency and at the negative one, which are summed.
        let energy: f64 = shape.iter().map(|shape| shape * shape).sum();
        let whole = 1.0 / (energy * size as f64);
        let step = size / STEPS;
        Ok(Self {
            shape: shape.into_iter().map(|shape| shape as f32).collect(),
            weights: (0..BANDS)
                .map(|band| weights(band, rate / size as f64, whole))
                .collect(),
            sound: vec![Complex::default(); size],
            oldest: 0,
            left: step,
            bins: vec![Complex::default(); size],
            scratch: vec![Complex::default(); fft.get_inplace_scratch_len()],
            new: 1.0 - (-(step as f64) / (SMOOTH * rate)).exp(),
            energies: [0.0; BANDS],
            levels: [FLOOR; BANDS],
            fft,
        })
    }

    /// Takes the next samples, as many of the left side as of the right. True
    /// when [`Spectrum::bands`] says something new.
    pub fn feed(&mut self, left: &[f32], right: &[f32]) -> bool {
        let mut looked = false;
        for (left, right) in left.iter().zip(right) {
            self.sound[self.oldest] = Complex::new(whole(*left), whole(*right));
            self.oldest = (self.oldest + 1) % self.sound.len();
            self.left -= 1;
            if self.left == 0 {
                self.left = self.sound.len() / STEPS;
                self.look();
                looked = true;
            }
        }
        looked
    }

    /// The level of each band, in dB, from -120 up.
    #[must_use]
    pub fn bands(&self) -> &[f64; BANDS] {
        &self.levels
    }

    /// Forgets what it heard. Of two that are compared restart both.
    pub fn restart(&mut self) {
        self.sound.fill(Complex::default());
        self.left = self.sound.len() / STEPS;
        self.energies = [0.0; BANDS];
        self.levels = [FLOOR; BANDS];
    }

    fn look(&mut self) {
        let (newer, older) = self.sound.split_at(self.oldest);
        let sound = older.iter().chain(newer).zip(&self.shape);
        for (bin, (sample, shape)) in self.bins.iter_mut().zip(sound) {
            *bin = sample * shape;
        }
        self.fft
            .process_with_scratch(&mut self.bins, &mut self.scratch);
        let bands = self.weights.iter().zip(&mut self.energies);
        for (((first, weights), energy), level) in bands.zip(&mut self.levels) {
            // What both frequencies of a pair hold is the energy of left and
            // right together.
            let pairs = (self.bins[*first..].iter())
                .zip(self.bins[..=self.bins.len() - first].iter().rev());
            let now: f32 = (pairs.zip(weights))
                .map(|((bin, mirror), weight)| (bin.norm_sqr() + mirror.norm_sqr()) * weight)
                .sum();
            *energy += self.new * (f64::from(now) - *energy);
            *level = (10.0 * energy.log10()).max(FLOOR);
        }
    }
}

/// A broken sample is silence or as loud as a hot one.
fn whole(sample: f32) -> f32 {
    if sample.is_finite() {
        sample.clamp(-LOUDEST, LOUDEST)
    } else {
        0.0
    }
}

/// How much of each bin belongs to a band: `whole`, or the part of it that lies
/// between the band's ends.
fn weights(band: usize, bin: f64, whole: f64) -> (usize, Vec<f32>) {
    let half = 2_f64.powf(1.0 / 12.0);
    let (from, to) = (middle(band) / half / bin, middle(band) * half / bin);
    let first = (from + 0.5) as usize;
    let last = (to + 0.5) as usize;
    let part = |at: usize| (at as f64 + 0.5).min(to) - (at as f64 - 0.5).max(from);
    let weights = (first..=last).map(|at| (whole * part(at)) as f32);
    (first, weights.collect())
}

#[cfg(test)]
mod tests;
