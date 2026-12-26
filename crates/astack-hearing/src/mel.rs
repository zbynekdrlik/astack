//! The sound as the network sees it: how strong 80 bands are, every 10 ms, as
//! Kaldi computes it.

use std::f64::consts::PI;
use std::sync::Arc;

use realfft::num_complex::Complex;
use realfft::{RealFftPlanner, RealToComplex};

use crate::resample::RATE;

/// The bands.
pub const BANDS: usize = 80;
/// A window of 25 ms every 10 ms.
const WINDOW: usize = 400;
const STEP: usize = 160;
const FFT: usize = 512;
/// The lowest band begins here, the highest ends at half the rate, in Hz.
const LOWEST: f64 = 20.0;
/// Full scale is that of 16-bit sound.
const FULL: f32 = 32_768.0;
/// Of each sample so much of the one before is taken off.
const EMPHASIS: f32 = 0.97;

pub struct Mel {
    fft: Arc<dyn RealToComplex<f32>>,
    shape: Vec<f32>,
    /// For each band its first bin and the weights from there on.
    bands: Vec<(usize, Vec<f32>)>,
    /// The samples since the beginning of the window.
    sound: Vec<f32>,
    frame: Vec<f32>,
    bins: Vec<Complex<f32>>,
    scratch: Vec<Complex<f32>>,
}

impl Mel {
    pub fn new() -> Self {
        let fft = RealFftPlanner::new().plan_fft_forward(FFT);
        let turn = 2.0 * PI / (WINDOW - 1) as f64;
        let shape = (0..WINDOW).map(|i| (0.5 - 0.5 * (turn * i as f64).cos()).powf(0.85) as f32);
        Self {
            shape: shape.collect(),
            bands: bands(),
            sound: Vec::with_capacity(WINDOW),
            frame: fft.make_input_vec(),
            bins: fft.make_output_vec(),
            scratch: fft.make_scratch_vec(),
            fft,
        }
    }

    /// Takes a sample at 16 kHz. Gives the bands when a window is full.
    pub fn push(&mut self, sample: f32) -> Option<[f32; BANDS]> {
        self.sound.push(sample * FULL);
        if self.sound.len() < WINDOW {
            return None;
        }
        let mean = self.sound.iter().sum::<f32>() / WINDOW as f32;
        // The first counts for nothing: the window begins with 0.
        let mut before = 0.0;
        let shaped = self.frame.iter_mut().zip(&self.sound).zip(&self.shape);
        for ((frame, sample), shape) in shaped {
            let sample = sample - mean;
            *frame = (sample - EMPHASIS * before) * shape;
            before = sample;
        }
        self.frame[WINDOW..].fill(0.0);
        self.sound.drain(..STEP);
        self.fft
            .process_with_scratch(&mut self.frame, &mut self.bins, &mut self.scratch)
            .expect("all three were made by the FFT for itself");
        let mut strengths = [0.0; BANDS];
        for (strength, (first, weights)) in strengths.iter_mut().zip(&self.bands) {
            let bins = self.bins[*first..].iter().zip(weights);
            let sum: f32 = bins.map(|(bin, weight)| bin.norm_sqr() * weight).sum();
            *strength = sum.max(f32::EPSILON).ln();
        }
        Some(strengths)
    }

    pub fn clear(&mut self) {
        self.sound.clear();
    }
}

/// Triangles that are equally wide on the mel scale, each from the middle of
/// the one before to the middle of the one after.
fn bands() -> Vec<(usize, Vec<f32>)> {
    // Only its ratios count, so the usual factor of 1127 is left out.
    let mel = |hertz: f64| (1.0 + hertz / 700.0).ln();
    let rate = f64::from(RATE);
    let from = mel(LOWEST);
    let wide = (mel(rate / 2.0) - from) / (BANDS + 1) as f64;
    let band = |band: usize| {
        let weight = |bin: usize| {
            let place = (mel(bin as f64 * rate / FFT as f64) - from) / wide;
            1.0 - (place - (band + 1) as f64).abs()
        };
        let inside = (0..FFT).map(|bin| (bin, weight(bin)));
        let inside: Vec<_> = inside.filter(|(_, weight)| *weight > 0.0).collect();
        let first = inside.first().map_or(0, |(bin, _)| *bin);
        (
            first,
            inside.iter().map(|(_, weight)| *weight as f32).collect(),
        )
    };
    (0..BANDS).map(band).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_bands_are_those_of_kaldi() {
        let (sound, _) = include_bytes!("../tests/data/sound.s16").as_chunks::<2>();
        let (wanted, _) = include_bytes!("../tests/data/bands.f32").as_chunks::<4>();
        let mut wanted = wanted.iter().map(|bytes| f32::from_le_bytes(*bytes));
        let mut mel = Mel::new();
        mel.push(0.5);
        mel.clear();
        let mut steps = 0;
        for bytes in sound {
            let sample = f32::from(i16::from_le_bytes(*bytes)) / FULL;
            let Some(bands) = mel.push(sample) else {
                continue;
            };
            for (band, is) in bands.into_iter().enumerate() {
                let wanted = wanted.next().unwrap();
                // Under -100 dB of full scale the last bit of each decides.
                let close = if wanted > 5.0 { 0.002 } else { 0.5 };
                assert!(
                    (is - wanted).abs() < close,
                    "{is}, not {wanted}: {band}, {steps}"
                );
            }
            steps += 1;
        }
        assert_eq!(steps, (sound.len() - WINDOW) / STEP + 1);
        assert_eq!(wanted.next(), None);
    }
}
