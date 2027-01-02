//! The sound of the devices as released (`goldens/README.md`).

use core::f64::consts::TAU;

use astack_core::{Adjust, Insert};
use astack_dynamics::{
    Compressor, CompressorSettings, Gate, GateSettings, Glue, GlueSettings, Limiter, Multiband,
    MultibandSettings, SumLimiter, SumLimiterSettings,
};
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

/// The glue and the multiband compressor by a second implementation.
#[derive(Deserialize)]
struct Sums {
    rate: u32,
    frames: u32,
    change_at: usize,
    every: usize,
    glue: Vec<Case<GlueSettings>>,
    multiband: Vec<Case<MultibandSettings>>,
}

/// The limiter for a sum by a second implementation.
#[derive(Deserialize)]
struct SumLimits {
    rate: u32,
    frames: u32,
    change_at: usize,
    every: usize,
    sum_limiter: Vec<Case<SumLimiterSettings>>,
}

/// Points out of what Live gave.
#[derive(Deserialize)]
struct Live {
    every: usize,
    glue: Rendered<GlueSettings>,
    multiband: Rendered<MultibandSettings>,
}

#[derive(Deserialize)]
struct Rendered<S> {
    settings: S,
    parts: Vec<Part>,
}

#[derive(Deserialize)]
struct Part {
    name: String,
    hz: f64,
    /// Each level in dB, and for how many seconds.
    levels: Vec<(f64, f64)>,
    /// How loud the right side is beside the left; nothing there without it.
    right_db: Option<f64>,
    left: Vec<f64>,
    right: Vec<f64>,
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

#[test]
fn a_second_implementation_gives_the_same() {
    /// The case through the device, which gets its other settings at `at`.
    fn run<D: Adjust>(
        mut device: D,
        frames: u32,
        at: usize,
        every: usize,
        case: &Case<D::Settings>,
    ) {
        let [mut left, mut right] = [1, 2].map(|seed| sound(frames, seed));
        let (left_1, left_2) = left.split_at_mut(at);
        let (right_1, right_2) = right.split_at_mut(at);
        device.process([left_1, right_1], [&[], &[]]);
        device.adjust(&case.then, true);
        device.process([left_2, right_2], [&[], &[]]);
        check(&case.name, &left, every, &case.left);
    }
    let sums: Sums = serde_json::from_str(include_str!("../../goldens/sum.json")).unwrap();
    assert_eq!((sums.glue.len(), sums.multiband.len()), (2, 1));
    let (frames, at, every) = (sums.frames, sums.change_at, sums.every);
    for case in &sums.glue {
        let device = Glue::new(&case.settings, sums.rate).unwrap();
        run(device, frames, at, every, case);
    }
    for case in &sums.multiband {
        let device = Multiband::new(&case.settings, sums.rate).unwrap();
        run(device, frames, at, every, case);
    }
    let text = include_str!("../../goldens/sum-limiter.json");
    let limits: SumLimits = serde_json::from_str(text).unwrap();
    assert_eq!(limits.sum_limiter.len(), 2);
    let (frames, at, every) = (limits.frames, limits.change_at, limits.every);
    for case in &limits.sum_limiter {
        let device = SumLimiter::new(&case.settings, limits.rate).unwrap();
        run(device, frames, at, every, case);
    }
}

/// How far from Live a sample may be, of the level around it: 0.09 dB.
const NEAR_LIVE: f64 = 0.01;

#[test]
fn a_sum_sounds_as_in_live() {
    const RATE: u32 = 96_000;
    let live: Live = serde_json::from_str(include_str!("../../goldens/live.json")).unwrap();
    let every = live.every;
    // `from`: until then it still hears what Live had heard before the part.
    let as_live = |device: &mut dyn Insert, part: &Part, from: usize| {
        let mut left = vec![];
        for (level, seconds) in &part.levels {
            let gain = 10_f64.powf(level / 20.0);
            for _ in 0..(seconds * f64::from(RATE)).round() as usize {
                let turns = left.len() as f64 * part.hz / f64::from(RATE);
                left.push(gain * (TAU * turns).sin());
            }
        }
        let beside = part.right_db.map_or(0.0, |db| 10_f64.powf(db / 20.0));
        let mut right: Vec<f64> = left.iter().map(|x| x * beside).collect();
        device.process([&mut left, &mut right], [&[], &[]]);
        for (heard, wanted) in [(left, &part.left), (right, &part.right)] {
            assert_eq!(heard.len().div_ceil(every), wanted.len(), "{}", part.name);
            for (k, is) in heard.iter().step_by(every).enumerate().skip(from) {
                let around = &wanted[k.saturating_sub(10)..(k + 10).min(wanted.len())];
                let level = around.iter().fold(0.0_f64, |most, x| most.max(x.abs()));
                let far = (is - wanted[k]).abs();
                assert!(
                    far <= NEAR_LIVE * level,
                    "{} at {}: {is}",
                    part.name,
                    k * every
                );
            }
        }
    };
    assert_eq!((live.glue.parts.len(), live.multiband.parts.len()), (4, 4));
    for part in &live.glue.parts {
        let mut device = Glue::new(&live.glue.settings, RATE).unwrap();
        as_live(&mut device, part, 0);
    }
    for part in &live.multiband.parts {
        let mut device = Multiband::new(&live.multiband.settings, RATE).unwrap();
        as_live(
            &mut device,
            part,
            if part.levels.len() > 1 { 150 } else { 0 },
        );
    }
}
