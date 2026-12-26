//! The sound of the devices as released (`goldens/README.md`).

use astack_core::Insert;
use astack_dynamics::{Compressor, CompressorSettings, Gate, GateSettings, Limiter};
use serde::Deserialize;

/// Two systems may differ in the last bits of a logarithm; nobody hears those.
const NEAR: f64 = 1e-9;

type Sound<'a> = [&'a mut [f64]; 2];
type Key<'a> = [&'a [f64]; 2];

#[derive(Deserialize)]
struct Goldens {
    rate: u32,
    frames: u32,
    /// The frame from which on `then` counts.
    change_at: usize,
    /// One frame in so many is kept.
    every: usize,
    compressor: Vec<Case<CompressorSettings>>,
    gate: Vec<Case<GateSettings>>,
    limiter: Vec<Limit>,
}

/// The compressor with a look-ahead, as it lets go since 0.5.0.
#[derive(Deserialize)]
struct LookAhead {
    compressor: Vec<Case<CompressorSettings>>,
}

/// The gate as it measures and moves since 0.6.0.
#[derive(Deserialize)]
struct Gates {
    gate: Vec<Case<GateSettings>>,
}

#[derive(Deserialize)]
struct Case<S> {
    name: String,
    settings: S,
    then: S,
    left: Vec<f64>,
}

#[derive(Deserialize)]
struct Limit {
    ceiling: f64,
    ahead: usize,
    left: Vec<f64>,
}

/// Noise in parts of different loudness, the same on every system.
fn sound(frames: u32, seed: u32) -> Vec<f64> {
    let mut state = seed;
    (0..frames)
        .map(|k| {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let loud = [0.02, 0.5, 0.001, 1.0, 0.1][(k / 2_400 % 5) as usize];
            loud * (f64::from(state >> 8) / f64::from(1 << 23) - 1.0)
        })
        .collect()
}

fn check(name: &str, heard: &[f64], every: usize, wanted: &[f64]) {
    assert_eq!(heard.len().div_ceil(every), wanted.len(), "{name}");
    assert!(wanted.iter().any(|x| x.abs() > 1e-3), "{name} is empty");
    for (k, (is, wanted)) in heard.iter().step_by(every).zip(wanted).enumerate() {
        let far = (is - wanted).abs();
        assert!(far < NEAR, "{name} at {}: {is}, not {wanted}", k * every);
    }
}

#[test]
fn the_sound_stays_what_it_was() {
    let text = include_str!("../../goldens/dynamics.json");
    let goldens: Goldens = serde_json::from_str(text).unwrap();
    let text = include_str!("../../goldens/look-ahead.json");
    let look_ahead: LookAhead = serde_json::from_str(text).unwrap();
    let text = include_str!("../../goldens/gate.json");
    let gates: Gates = serde_json::from_str(text).unwrap();
    let (rate, at, every) = (goldens.rate, goldens.change_at, goldens.every);
    let input = [1, 2].map(|seed| sound(goldens.frames, seed));
    // Its loud parts fall on others of the sound.
    let key: Vec<f64> = input[0].iter().rev().copied().collect();
    let through = |device: &mut dyn FnMut(Sound, Key, bool)| {
        let [mut left, mut right] = input.clone();
        let (left_1, left_2) = left.split_at_mut(at);
        let (right_1, right_2) = right.split_at_mut(at);
        let (key_1, key_2) = key.split_at(at);
        device([left_1, right_1], [key_1, key_1], false);
        device([left_2, right_2], [key_2, key_2], true);
        left
    };
    assert_eq!((goldens.compressor.len(), goldens.gate.len()), (4, 4));
    assert_eq!(goldens.limiter.len(), 2);
    // Until 0.4.0 a compressor with a look-ahead kept what a peak asked for until
    // it was heard. These two cases hold that sound; look-ahead.json has the same
    // settings as they sound since (#11).
    let (kept, compressor): (Vec<_>, Vec<_>) = goldens
        .compressor
        .iter()
        .partition(|case| case.settings.look_ahead_ms > 0.0);
    assert_eq!((kept.len(), look_ahead.compressor.len()), (2, 2));
    for (old, new) in kept.iter().zip(&look_ahead.compressor) {
        assert_eq!(
            (&old.name, old.settings, old.then),
            (&new.name, new.settings, new.then)
        );
    }
    for case in compressor.into_iter().chain(&look_ahead.compressor) {
        let mut device = Compressor::new(&case.settings, rate).unwrap();
        let left = through(&mut |sound, key, changed| {
            if changed {
                device.set(&case.then, true).unwrap();
            }
            device.process(sound, key);
        });
        check(&case.name, &left, every, &case.left);
    }
    // Until 0.5.0 the gate went by the peak of each frame and moved in decibels.
    // Its four cases hold that sound; gate.json has the same settings as they
    // sound since (#13).
    assert_eq!(gates.gate.len(), goldens.gate.len());
    for (old, new) in goldens.gate.iter().zip(&gates.gate) {
        assert_eq!(
            (&old.name, old.settings, old.then),
            (&new.name, new.settings, new.then)
        );
    }
    for case in &gates.gate {
        let mut device = Gate::new(&case.settings, rate).unwrap();
        let left = through(&mut |sound, key, changed| {
            if changed {
                device.set(&case.then, true).unwrap();
            }
            device.process(sound, key);
        });
        check(&case.name, &left, every, &case.left);
    }
    for case in &goldens.limiter {
        let mut device = Limiter::new(rate, case.ceiling, case.ahead);
        let left = through(&mut |sound, _, _| {
            device.process(sound);
        });
        check("limiter", &left, every, &case.left);
    }
}
