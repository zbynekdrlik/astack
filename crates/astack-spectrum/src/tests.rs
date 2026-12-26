use assert_no_alloc::{AllocDisabler, assert_no_alloc, violation_count};

use super::*;

#[global_allocator]
static ALLOCATOR: AllocDisabler = AllocDisabler;

/// `seconds` of a tone, `level` dB under full scale.
fn tone(rate: u32, hertz: f64, level: f64, seconds: f64) -> Vec<f32> {
    let strength = 10_f64.powf(level / 20.0);
    let turn = 2.0 * PI * hertz / f64::from(rate);
    (0..(seconds * f64::from(rate)) as usize)
        .map(|i| (strength * (turn * i as f64).sin()) as f32)
        .collect()
}

/// The bands after a sound.
fn after(rate: u32, left: &[f32], right: &[f32]) -> [f64; BANDS] {
    let mut it = Spectrum::new(rate).unwrap();
    it.feed(left, right);
    *it.bands()
}

/// All bands together, in dB.
fn together(bands: &[f64; BANDS]) -> f64 {
    let sum: f64 = bands.iter().map(|level| 10_f64.powf(level / 10.0)).sum();
    10.0 * sum.log10()
}

#[track_caller]
fn is(level: f64, wanted: f64, near: f64) {
    assert!((level - wanted).abs() < near, "{level} dB, not {wanted}");
}

#[test]
fn a_tone_shows_in_its_band_with_its_level() {
    assert_eq!(middle(30), 1_000.0);
    assert_eq!(middle(36), 2_000.0);
    for rate in [44_100, 48_000, 96_000, 192_000, 384_000] {
        for (band, level) in [(6, 0.0), (18, -20.0), (30, 0.0), (45, -40.0), (56, 0.0)] {
            let sound = tone(rate, middle(band), level, 5.0);
            let bands = after(rate, &sound, &sound);
            is(bands[band], level, 0.05);
            for (other, shown) in bands.iter().enumerate() {
                if other.abs_diff(band) > 1 {
                    assert!(*shown < level - 50.0, "{shown} dB in {other} at {rate}");
                }
            }
        }
    }
}

#[test]
fn the_lowest_tones_keep_their_energy() {
    for band in 0..4 {
        let sound = tone(48_000, middle(band + 1), 0.0, 5.0);
        is(together(&after(48_000, &sound, &sound)), 0.0, 0.1);
    }
}

#[test]
fn between_two_bands_a_tone_is_in_both() {
    let edge = (middle(30) * middle(31)).sqrt();
    let sound = tone(48_000, edge, 0.0, 5.0);
    let bands = after(48_000, &sound, &sound);
    is(together(&bands), 0.0, 0.05);
    is(bands[30], bands[31], 1.0);
}

#[test]
fn left_and_right_count_the_same_and_do_not_cancel() {
    let sound = tone(48_000, 1_000.0, 0.0, 5.0);
    let silence = vec![0.0; sound.len()];
    let turned: Vec<f32> = sound.iter().map(|sample| -sample).collect();
    is(after(48_000, &sound, &silence)[30], -3.01, 0.05);
    is(after(48_000, &silence, &sound)[30], -3.01, 0.05);
    is(after(48_000, &sound, &turned)[30], 0.0, 0.05);
    // A quarter of a turn apart, which one complex FFT sees on one side only.
    let later: Vec<f32> = sound[12..].iter().chain(&sound[..12]).copied().collect();
    is(after(48_000, &sound, &later)[30], 0.0, 0.05);
    is(after(48_000, &later, &sound)[30], 0.0, 0.05);
}

/// Even noise, the same each time.
fn noise(samples: usize) -> Vec<f32> {
    let mut state = 0x2545_f491_4f6c_dd1d_u64;
    let mut next = || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state >> 40) as f32 / (1 << 23) as f32 - 1.0
    };
    (0..samples).map(|_| next()).collect()
}

#[test]
fn white_noise_rises_three_decibels_an_octave() {
    let sound = noise(48_000 * 10);
    let bands = after(48_000, &sound, &sound);
    for band in 36..51 {
        is(bands[band + 6] - bands[band], 3.01, 1.0);
    }
    // Two thirds of full scale squared, and what lies between the bands' ends.
    let share = (middle(56) - middle(0)) * 2_f64.powf(1.0 / 12.0) / 24_000.0;
    is(together(&bands), 10.0 * (2.0 / 3.0 * share).log10(), 0.2);
}

#[test]
fn it_follows_at_every_rate_alike() {
    for rate in [48_000, 96_000, 192_000] {
        let mut it = Spectrum::new(rate).unwrap();
        let loud = tone(rate, 1_000.0, 0.0, 1.0);
        it.feed(&loud, &loud);
        assert!((-0.7..-0.2).contains(&it.bands()[30]), "{}", it.bands()[30]);
        it.feed(&loud, &loud);
        let silence = vec![0.0; rate as usize / 100];
        let mut until = |level: f64| {
            (1..1_000).find(|_| {
                it.feed(&silence, &silence);
                it.bands()[30] < level
            })
        };
        // In hundredths of a second.
        let ten = until(-10.0).unwrap();
        assert!((80..125).contains(&ten), "{ten} at {rate}");
        let thirty = until(-40.0).unwrap();
        assert!((160..185).contains(&thirty), "{thirty} at {rate}");
    }
}

#[test]
fn a_few_milliseconds_later_it_looks_the_same() {
    let sound = noise(5 * 48_000);
    let before = after(48_000, &sound[240..], &sound[240..]);
    let length = sound.len() - 240;
    let behind = after(48_000, &sound[..length], &sound[..length]);
    for (before, behind) in before.iter().zip(behind) {
        is(*before, behind, 0.3);
    }
}

#[test]
fn it_says_when_there_is_something_new() {
    for (rate, step) in [
        (44_100, 4_096),
        (48_000, 4_096),
        (96_000, 8_192),
        (192_000, 16_384),
    ] {
        let mut it = Spectrum::new(rate).unwrap();
        let silence = vec![0.0; step];
        assert!(!it.feed(&silence[1..], &silence[1..]));
        assert!(it.feed(&[0.0], &[0.0]));
        assert!(!it.feed(&silence[1..], &silence[1..]));
        assert!(it.feed(&silence, &silence));
    }
}

#[test]
fn blocks_of_any_length_say_the_same() {
    let sound = noise(100_000);
    let (left, right) = sound.split_at(50_000);
    let mut it = Spectrum::new(48_000).unwrap();
    for (left, right) in left.chunks(333).zip(right.chunks(333)) {
        it.feed(left, right);
    }
    assert_eq!(it.bands(), &after(48_000, left, right));
}

#[test]
fn silence_is_the_floor_and_a_restart_forgets() {
    let silence = vec![0.0; 48_000];
    assert_eq!(after(48_000, &silence, &silence), [-120.0; BANDS]);
    let sound = noise(50_000);
    let mut it = Spectrum::new(48_000).unwrap();
    it.feed(&sound, &sound);
    it.restart();
    assert_eq!(it.bands(), &[-120.0; BANDS]);
    it.feed(&sound, &sound);
    let again = after(48_000, &sound, &sound);
    for (level, wanted) in it.bands().iter().zip(again) {
        is(*level, wanted, 1e-3);
    }
}

#[test]
fn broken_samples_do_no_harm() {
    let mut sound = tone(48_000, 1_000.0, -20.0, 5.0);
    sound[100_000] = f32::NAN;
    sound[100_100] = f32::INFINITY;
    let bands = after(48_000, &sound, &sound);
    is(bands[30], -20.0, 0.1);
    sound[230_000] = 1e30;
    let hot = after(48_000, &sound, &sound);
    sound[230_000] = 16.0;
    assert_eq!(hot, after(48_000, &sound, &sound));
}

#[test]
fn a_rate_that_cannot_be_is_refused() {
    for rate in [0, 44_099, 384_001] {
        assert!(Spectrum::new(rate).is_err());
    }
    assert!(Spectrum::new(384_000).is_ok());
}

#[test]
fn nothing_is_allocated() {
    let sound = noise(20_000);
    let mut it = Spectrum::new(48_000).unwrap();
    assert_no_alloc(|| {
        it.feed(&sound, &sound);
        it.restart();
    });
    assert_eq!(violation_count(), 0);
}
