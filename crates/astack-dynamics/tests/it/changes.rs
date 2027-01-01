//! Settings that change while a device plays, and a device that is switched off.

use core::f64::consts::TAU;
use core::ops::Range;

use astack_core::{Adjust, Insert, SettingError};
use astack_dynamics::{
    Compressor, CompressorSettings, Gate, GateSettings, Glue, GlueSettings, Multiband,
    MultibandSettings,
};

use crate::sums::{glue, multiband};

const RATE: u32 = 96_000;
/// Frames in a millisecond.
const MS: usize = 96;

/// What the devices have in common.
trait Device: Insert + Sized {
    type Settings;
    fn made(settings: &Self::Settings) -> Self;
    fn change(&mut self, settings: &Self::Settings, on: bool) -> Result<(), SettingError>;
    fn lowest(&mut self) -> f64;
}

impl Device for Compressor {
    type Settings = CompressorSettings;
    fn made(settings: &CompressorSettings) -> Self {
        Self::new(settings, RATE).unwrap()
    }
    fn change(&mut self, settings: &CompressorSettings, on: bool) -> Result<(), SettingError> {
        self.set(settings, on)
    }
    fn lowest(&mut self) -> f64 {
        self.take_lowest()
    }
}

impl Device for Gate {
    type Settings = GateSettings;
    fn made(settings: &GateSettings) -> Self {
        Self::new(settings, RATE).unwrap()
    }
    fn change(&mut self, settings: &GateSettings, on: bool) -> Result<(), SettingError> {
        self.set(settings, on)
    }
    fn lowest(&mut self) -> f64 {
        self.take_lowest()
    }
}

impl Device for Glue {
    type Settings = GlueSettings;
    fn made(settings: &GlueSettings) -> Self {
        Self::new(settings, RATE).unwrap()
    }
    fn change(&mut self, settings: &GlueSettings, on: bool) -> Result<(), SettingError> {
        self.set(settings, on)
    }
    fn lowest(&mut self) -> f64 {
        self.take_lowest()
    }
}

impl Device for Multiband {
    type Settings = MultibandSettings;
    fn made(settings: &MultibandSettings) -> Self {
        Self::new(settings, RATE).unwrap()
    }
    fn change(&mut self, settings: &MultibandSettings, on: bool) -> Result<(), SettingError> {
        self.set(settings, on)
    }
    fn lowest(&mut self) -> f64 {
        self.take_lowest()
    }
}

fn compressor() -> CompressorSettings {
    CompressorSettings {
        threshold_db: -20.0,
        ratio: 4.0,
        attack_ms: 1.0,
        release_ms: 5.0,
        knee_db: 0.0,
        gain_db: 0.0,
        look_ahead_ms: 2.0,
    }
}

fn gate() -> GateSettings {
    GateSettings {
        threshold_db: -40.0,
        return_db: 0.0,
        attack_ms: 1.0,
        hold_ms: 0.0,
        release_ms: 5.0,
        floor_db: -10.0,
        look_ahead_ms: 2.0,
        flip: false,
        keyed: false,
    }
}

fn run(device: &mut impl Insert, sound: Vec<f64>) -> Vec<f64> {
    let (mut left, mut right) = (sound.clone(), sound);
    device.process([&mut left, &mut right], [&[], &[]]);
    assert_eq!(left, right);
    left
}

/// Sound that stays at `level`, through the device.
fn steady(device: &mut impl Insert, level: f64, frames: usize) -> Vec<f64> {
    run(device, vec![level; frames])
}

fn last(sound: &[f64]) -> f64 {
    *sound.last().unwrap()
}

fn db(gain: f64) -> f64 {
    20.0 * gain.log10()
}

fn near(is: f64, wanted: f64) {
    assert!((is - wanted).abs() < 1e-3, "{is} dB, not {wanted}");
}

#[test]
fn new_settings_end_where_a_device_made_with_them_does() {
    fn check<D: Device>(old: &D::Settings, new: &D::Settings, level: f64) {
        let (mut changed, mut made) = (D::made(old), D::made(new));
        let before = db(last(&steady(&mut changed, level, 100 * MS)));
        changed.change(new, true).unwrap();
        let after = db(last(&steady(&mut changed, level, 300 * MS)));
        near(after, db(last(&steady(&mut made, level, 300 * MS))));
        assert!((before - after).abs() > 1.0, "nothing changed");
    }
    let louder = CompressorSettings {
        threshold_db: -30.0,
        ratio: 2.0,
        knee_db: 4.0,
        gain_db: 3.0,
        ..compressor()
    };
    check::<Compressor>(&compressor(), &louder, 0.5);
    // Open by the old threshold, closed by the new one.
    let deeper = GateSettings {
        threshold_db: -20.0,
        floor_db: -20.0,
        ..gate()
    };
    check::<Gate>(&gate(), &deeper, 0.05);
}

#[test]
fn a_change_in_the_middle_of_a_tone_does_not_click() {
    fn check<D: Device>(old: &D::Settings, new: &D::Settings) {
        let tone = |frames: Range<usize>| {
            frames
                .map(|k| 0.5 * (TAU * 50.0 * k as f64 / f64::from(RATE)).sin())
                .collect()
        };
        // The steepest the tone gets by itself, four times as loud.
        let steepest = 4.0 * 0.5 * TAU * 50.0 / f64::from(RATE);
        for (settings, on) in [(new, true), (old, false)] {
            let mut device = D::made(old);
            // Up to the top of the tone, where a step is the largest.
            let change = 195 * MS;
            let mut heard = run(&mut device, tone(0..change));
            device.change(settings, on).unwrap();
            heard.extend(run(&mut device, tone(change..change + 200 * MS)));
            let steps = heard[100 * MS..].windows(2);
            let step = steps.fold(0.0_f64, |most, w| most.max((w[1] - w[0]).abs()));
            assert!(step < steepest, "on: {on}, a step of {step}");
        }
    }
    let wall = CompressorSettings {
        ratio: f64::INFINITY,
        attack_ms: 0.01,
        release_ms: 100.0,
        ..compressor()
    };
    let lower = CompressorSettings {
        threshold_db: -40.0,
        gain_db: 12.0,
        ..wall
    };
    check::<Compressor>(&wall, &lower);
    let shut = GateSettings {
        attack_ms: 0.01,
        release_ms: 0.01,
        threshold_db: 0.0,
        ..gate()
    };
    let lower_floor = GateSettings {
        floor_db: -60.0,
        ..shut
    };
    check::<Gate>(&shut, &lower_floor);
}

#[test]
fn a_device_that_is_off_only_keeps_the_sound_waiting() {
    fn check<D: Device>(settings: &D::Settings, level: f64) {
        let mut device = D::made(settings);
        let waits = device.latency();
        assert_eq!(waits, 2 * MS);
        steady(&mut device, level, 100 * MS);
        device.change(settings, false).unwrap();
        steady(&mut device, level, 30 * MS);
        device.lowest();
        let sound: Vec<f64> = (0..5_000).map(|k| level * f64::from(k).sin()).collect();
        let heard = run(&mut device, sound.clone());
        assert_eq!(heard[waits..], sound[..sound.len() - waits]);
        assert_eq!((device.latency(), device.lowest()), (waits, 1.0));
        // And back to what it was.
        device.change(settings, true).unwrap();
        let again = last(&steady(&mut device, level, 1_000 * MS));
        let fresh = last(&steady(&mut D::made(settings), level, 1_000 * MS));
        assert!((again - fresh).abs() < 1e-9);
    }
    let loud = CompressorSettings {
        gain_db: 6.0,
        ..compressor()
    };
    check::<Compressor>(&loud, 0.5);
    check::<Gate>(&gate(), 0.001);
}

#[test]
fn it_tells_the_most_it_lowered_once() {
    let louder = CompressorSettings {
        gain_db: 9.0,
        ..compressor()
    };
    let mut device = Compressor::made(&louder);
    assert_eq!(device.take_lowest(), 1.0);
    steady(&mut device, 1.0, 100 * MS);
    steady(&mut device, 0.001, 100 * MS);
    // The gain behind it is not counted.
    near(db(device.take_lowest()), -15.0);
    assert!(device.take_lowest() > 0.999);
    let mut device = Gate::made(&gate());
    steady(&mut device, 0.001, 10);
    near(db(device.take_lowest()), -10.0);
    device.set(&gate(), false).unwrap();
    // Half of the way out: half of the gain, not of the dB.
    steady(&mut device, 0.001, 480);
    device.take_lowest();
    steady(&mut device, 0.001, 1);
    let half = 1.0 - (1.0 - 10_f64.powf(-0.5)) * 479.0 / 960.0;
    assert!((device.take_lowest() - half).abs() < 1e-9);
}

#[test]
fn times_and_the_hold_count_from_the_change_on() {
    let slow = GateSettings {
        hold_ms: 500.0,
        release_ms: 100.0,
        ..gate()
    };
    let mut device = Gate::made(&slow);
    steady(&mut device, 0.5, 50 * MS);
    // Long enough that the level it goes by is low and only the hold is left.
    steady(&mut device, 0.001, 150 * MS);
    // The rest of the long hold does not count any more.
    device.set(&gate(), true).unwrap();
    let closes = steady(&mut device, 0.001, 50 * MS);
    near(db(last(&closes) / 0.001), -10.0);
    let part = (-1.0_f64).exp();
    let floor = 10_f64.powf(-0.5);
    let on_its_way = floor + (1.0 - floor) * part;
    near(db(closes[5 * MS - 1] / 0.001), db(on_its_way));

    let fast = CompressorSettings {
        attack_ms: 2.0,
        ..compressor()
    };
    let slow = CompressorSettings {
        attack_ms: 500.0,
        ..compressor()
    };
    let mut device = Compressor::made(&slow);
    device.set(&fast, true).unwrap();
    // Two milliseconds of look-ahead, then the sound.
    let down = steady(&mut device, 1.0, 10 * MS);
    near(db(down[2 * MS]), -15.0 * (1.0 - (-193.0_f64 / 192.0).exp()));
}

#[test]
fn what_is_out_of_range_changes_nothing() {
    fn check<D: Device>(settings: &D::Settings, wrong: &D::Settings, level: f64) {
        let (mut asked, mut left_alone) = (D::made(settings), D::made(settings));
        for device in [&mut asked, &mut left_alone] {
            steady(device, level, 10 * MS);
        }
        asked.change(wrong, false).unwrap_err();
        let heard = steady(&mut asked, level, 100 * MS);
        assert_eq!(heard, steady(&mut left_alone, level, 100 * MS));
    }
    let wrong = CompressorSettings {
        threshold_db: -30.0,
        look_ahead_ms: f64::NAN,
        ..compressor()
    };
    check::<Compressor>(&compressor(), &wrong, 0.5);
    let wrong = GateSettings {
        floor_db: -30.0,
        look_ahead_ms: f64::NAN,
        ..gate()
    };
    check::<Gate>(&gate(), &wrong, 0.001);
}

#[test]
fn a_device_forgets_its_sound() {
    let mut device = Compressor::made(&compressor());
    steady(&mut device, 0.01, 1_000);
    device.restart();
    assert!(steady(&mut device, 0.01, 2 * MS).iter().all(|x| *x == 0.0));
}

#[test]
fn settings_go_through_json_and_back() {
    let wall = CompressorSettings {
        ratio: f64::INFINITY,
        ..compressor()
    };
    let text = serde_json::to_string(&wall).unwrap();
    assert!(text.starts_with(r#"{"threshold_db":-20.0,"ratio":null,"#));
    let back: CompressorSettings = serde_json::from_str(&text).unwrap();
    assert_eq!(back, wall);
    let text = text.replace("\"ratio\":null,", "");
    let error = serde_json::from_str::<CompressorSettings>(&text).unwrap_err();
    assert!(error.to_string().contains("ratio"), "{error}");
    // What a gate need not be told.
    let text = r#"{"threshold_db":-40,"attack_ms":1,"hold_ms":0,"release_ms":5,"floor_db":-10}"#;
    let short: GateSettings = serde_json::from_str(text).unwrap();
    let wanted = GateSettings {
        look_ahead_ms: 0.0,
        ..gate()
    };
    assert_eq!(short, wanted);
}

/// From another thread they are set by the same trait, and do the same.
fn is_adjusted<D>(
    now: &<D as Adjust>::Settings,
    then: &<D as Adjust>::Settings,
    never: &<D as Adjust>::Settings,
) where
    D: Adjust + Device<Settings = <D as Adjust>::Settings>,
{
    assert!(<D as Adjust>::check(then).is_ok());
    assert!(<D as Adjust>::check(never).is_err());
    let (mut set, mut adjusted) = (D::made(now), D::made(now));
    set.change(then, true).unwrap();
    adjusted.adjust(then, true);
    let sound: Vec<f64> = (0..50 * MS).map(|n| 0.5 * (n as f64 * 0.1).sin()).collect();
    let mut heard = [(); 4].map(|()| sound.clone());
    let [a, b, c, d] = &mut heard;
    set.process([a, b], [&[], &[]]);
    adjusted.process([c, d], [&[], &[]]);
    assert_eq!(heard[0], heard[2]);
    let lowest = Adjust::take_lowest(&mut adjusted);
    assert!(lowest > 0.0 && lowest < 0.9, "{lowest}");
    assert_eq!(lowest, set.lowest());
}

#[test]
fn a_mixer_sets_them_by_one_trait() {
    let then = CompressorSettings {
        ratio: 10.0,
        ..compressor()
    };
    let never = CompressorSettings {
        ratio: 0.0,
        ..compressor()
    };
    is_adjusted::<Compressor>(&compressor(), &then, &never);
    // All is under this threshold.
    let then = GateSettings {
        threshold_db: -1.0,
        ..gate()
    };
    let never = GateSettings {
        attack_ms: -1.0,
        ..gate()
    };
    is_adjusted::<Gate>(&gate(), &then, &never);
    let [then, never] = [-30.0, 1.0].map(|threshold_db| GlueSettings {
        threshold_db,
        ..glue()
    });
    is_adjusted::<Glue>(&glue(), &then, &never);
    let [then, never] = [300.0, -1.0].map(|low_hz| MultibandSettings {
        low_hz,
        ..multiband()
    });
    is_adjusted::<Multiband>(&multiband(), &then, &never);
}
