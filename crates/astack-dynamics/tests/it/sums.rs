//! What the devices for a sum do beside how they sound.

use core::f64::consts::TAU;

use astack_core::{Adjust, Insert};
use astack_dynamics::{
    BandSettings, Glue, GlueAttack, GlueRelease, GlueSettings, Multiband, MultibandSettings,
    SumLimiter, SumLimiterSettings,
};

const RATE: u32 = 96_000;
/// Frames in a millisecond.
const MS: usize = 96;

trait Sum: Adjust {
    fn made(settings: &Self::Settings, rate: u32) -> Self;
}

impl Sum for Glue {
    fn made(settings: &GlueSettings, rate: u32) -> Self {
        Self::new(settings, rate).unwrap()
    }
}

impl Sum for Multiband {
    fn made(settings: &MultibandSettings, rate: u32) -> Self {
        Self::new(settings, rate).unwrap()
    }
}

impl Sum for SumLimiter {
    fn made(settings: &SumLimiterSettings, rate: u32) -> Self {
        Self::new(settings, rate).unwrap()
    }
}

fn limiter() -> SumLimiterSettings {
    SumLimiterSettings {
        gain_db: 0.0,
        ceiling_db: -12.0,
    }
}

pub fn glue() -> GlueSettings {
    GlueSettings {
        threshold_db: -20.0,
        attack: GlueAttack::Ms1,
        release: GlueRelease::Ms600,
        gain_db: 0.0,
        soft_clip: false,
    }
}

fn band() -> BandSettings {
    BandSettings {
        input_db: 0.0,
        above_db: -20.0,
        above_ratio: -0.75,
        below_db: -50.0,
        below_ratio: 0.0,
        attack_ms: 10.0,
        release_ms: 100.0,
        gain_db: 0.0,
    }
}

pub fn multiband() -> MultibandSettings {
    MultibandSettings {
        low_hz: 200.0,
        high_hz: 5_000.0,
        low: band(),
        mid: band(),
        high: band(),
        gain_db: 0.0,
    }
}

fn tone(hz: f64, level: f64, rate: u32, frames: usize) -> Vec<f64> {
    (0..frames)
        .map(|k| level * (TAU * hz * k as f64 / f64::from(rate)).sin())
        .collect()
}

/// The same sound on both sides, through the device.
fn run(device: &mut impl Insert, sound: &[f64]) -> Vec<f64> {
    let (mut left, mut right) = (sound.to_vec(), sound.to_vec());
    device.process([&mut left, &mut right], [&[], &[]]);
    let same = left
        .iter()
        .zip(&right)
        .all(|(l, r)| l.to_bits() == r.to_bits());
    assert!(same, "both sides get the same gain");
    left
}

fn rms_db(sound: &[f64]) -> f64 {
    let power = sound.iter().map(|x| x * x).sum::<f64>() / sound.len() as f64;
    10.0 * power.log10()
}

/// By how many dB a tone that lasts is changed.
fn changes(device: &mut impl Insert, hz: f64, level_db: f64, rate: u32) -> f64 {
    let second = rate as usize;
    let sound = tone(hz, 10_f64.powf(level_db / 20.0), rate, 3 * second);
    let heard = run(device, &sound);
    rms_db(&heard[2 * second..]) - rms_db(&sound[2 * second..])
}

#[track_caller]
fn near(is: f64, wanted: f64, by: f64) {
    assert!((is - wanted).abs() < by, "{is}, not {wanted}");
}

#[test]
fn the_rate_of_the_sound_makes_no_difference() {
    // To the glue it does for a tone whose wave is just a few samples.
    for rate in [44_100, 48_000, 192_000] {
        for level in [-30.0, -18.0, -6.0] {
            let wanted = changes(&mut Glue::made(&glue(), RATE), 1_000.0, level, RATE);
            let is = changes(&mut Glue::made(&glue(), rate), 1_000.0, level, rate);
            near(is, wanted, 0.1);
            for hz in [60.0, 1_000.0, 8_000.0] {
                let wanted = changes(&mut Multiband::made(&multiband(), RATE), hz, level, RATE);
                let is = changes(&mut Multiband::made(&multiband(), rate), hz, level, rate);
                near(is, wanted, 0.1);
            }
        }
    }
}

#[test]
fn under_its_threshold_the_glue_leaves_every_bit() {
    let sound = tone(1_000.0, 0.05, RATE, 20_000);
    let mut device = Glue::made(&glue(), RATE);
    assert_eq!(run(&mut device, &sound), sound);
    assert_eq!(device.take_lowest(), 1.0);
}

#[test]
fn the_glue_comes_back_from_a_loud_sound() {
    for release in [GlueRelease::Ms600, GlueRelease::Auto] {
        let mut device = Glue::made(&GlueSettings { release, ..glue() }, RATE);
        run(&mut device, &tone(1_000.0, 1.0, RATE, 100 * MS));
        assert!(device.take_lowest() < 0.3);
        let quiet = tone(1_000.0, 0.01, RATE, 60_000 * MS);
        let heard = run(&mut device, &quiet);
        near(rms_db(&heard[59_000 * MS..]), rms_db(&quiet), 0.001);
    }
}

#[test]
fn nothing_passes_the_soft_clip() {
    let clips = GlueSettings {
        threshold_db: 0.0,
        gain_db: 12.0,
        soft_clip: true,
        ..glue()
    };
    let most = 10_f64.powf(-0.5 / 20.0);
    let gain = 10_f64.powf(12.0 / 20.0);
    // In front of the bend, at its beginning, in its middle and behind it. In
    // the middle it is under the sound by 3/32 of how wide the bend is.
    for (level, wanted) in [
        (0.3, 0.3),
        (most - 0.15, most - 0.15),
        (most, most - 0.3 * 3.0 / 32.0),
        (most + 0.15, most),
        (2.0, most),
    ] {
        for side in [1.0, -1.0] {
            let mut device = Glue::made(&clips, RATE);
            let heard = run(&mut device, &[side * level / gain]);
            near(heard[0], side * wanted, 1e-12);
        }
    }
    let heard = run(
        &mut Glue::made(&clips, RATE),
        &tone(100.0, 0.9, RATE, 9_600),
    );
    let loudest = heard.iter().fold(0.0_f64, |most, x| most.max(x.abs()));
    near(loudest, most, 1e-9);
}

#[test]
fn a_multiband_that_does_nothing_changes_no_level() {
    let idle = MultibandSettings {
        low: BandSettings {
            above_ratio: 0.0,
            ..band()
        },
        mid: BandSettings {
            above_ratio: 0.0,
            ..band()
        },
        high: BandSettings {
            above_ratio: 0.0,
            ..band()
        },
        ..multiband()
    };
    for hz in [20.0, 200.0, 1_000.0, 5_000.0, 20_000.0] {
        near(
            changes(&mut Multiband::made(&idle, RATE), hz, -6.0, RATE),
            0.0,
            0.01,
        );
    }
}

#[test]
fn each_band_has_its_own_settings() {
    // By 6 dB: in front of it, behind it, and behind all.
    let up = |input_db, gain_db| BandSettings {
        input_db,
        gain_db,
        above_ratio: 0.0,
        ..band()
    };
    let settings = MultibandSettings {
        low: up(6.0, 0.0),
        mid: up(0.0, -6.0),
        high: up(6.0, 6.0),
        gain_db: -3.0,
        ..multiband()
    };
    for (hz, wanted) in [(20.0, 3.0), (1_000.0, -9.0), (20_000.0, 9.0)] {
        near(
            changes(&mut Multiband::made(&settings, RATE), hz, -40.0, RATE),
            wanted,
            0.2,
        );
    }
}

#[test]
fn no_band_is_raised_by_more_than_36_db() {
    let up = BandSettings {
        below_db: -20.0,
        below_ratio: 1.0,
        above_db: 0.0,
        ..band()
    };
    let settings = MultibandSettings {
        low: up,
        mid: up,
        high: up,
        ..multiband()
    };
    near(
        changes(&mut Multiband::made(&settings, RATE), 1_000.0, -100.0, RATE),
        36.0,
        0.01,
    );
    // The mean power of a tone is 3 dB under its peak, and the detector holds it
    // a little higher, as it rises faster than it falls.
    near(
        changes(&mut Multiband::made(&settings, RATE), 1_000.0, -50.0, RATE),
        31.0,
        0.5,
    );
}

#[test]
fn nothing_clicks_and_off_is_the_sound_itself() {
    fn check<D: Sum>(old: &D::Settings, new: &D::Settings) {
        let sound = tone(50.0, 0.5, RATE, 600 * MS);
        // The steepest the tone gets by itself, four times as loud.
        let steepest = 4.0 * 0.5 * TAU * 50.0 / f64::from(RATE);
        for (settings, on) in [(new, true), (old, false)] {
            let mut device = D::made(old, RATE);
            let late = device.latency();
            // Up to the top of the tone, where a step is the largest.
            let (one, two) = sound.split_at(395 * MS);
            let mut heard = run(&mut device, one);
            device.adjust(settings, on);
            heard.extend(run(&mut device, two));
            let steps = heard[200 * MS..].windows(2);
            let step = steps.fold(0.0_f64, |most, w| most.max((w[1] - w[0]).abs()));
            assert!(step < steepest, "on: {on}, a step of {step}");
            run(&mut device, &vec![0.0; late]);
            device.take_lowest();
            let heard = run(&mut device, &sound);
            assert_eq!(heard[late..] == sound[..sound.len() - late], !on);
            assert_eq!(device.take_lowest() == 1.0, !on);
        }
    }
    let other = GlueSettings {
        threshold_db: -35.0,
        attack: GlueAttack::Ms30,
        release: GlueRelease::Auto,
        gain_db: 6.0,
        soft_clip: true,
    };
    check::<Glue>(&glue(), &other);
    let deeper = BandSettings {
        input_db: 6.0,
        above_db: -40.0,
        above_ratio: -1.0,
        below_ratio: 0.5,
        gain_db: 12.0,
        ..band()
    };
    let other = MultibandSettings {
        low_hz: 60.0,
        high_hz: 900.0,
        low: deeper,
        mid: deeper,
        high: deeper,
        gain_db: -6.0,
    };
    check::<Multiband>(&multiband(), &other);
    let other = SumLimiterSettings {
        gain_db: 6.0,
        ceiling_db: -9.0,
    };
    check::<SumLimiter>(&limiter(), &other);
}

#[test]
fn the_size_of_the_blocks_makes_no_difference() {
    fn check<D: Sum>(settings: &D::Settings) {
        let sound = tone(333.0, 0.8, RATE, 5_000);
        let blocks = |size: usize| {
            let mut device = D::made(settings, RATE);
            let heard = sound.chunks(size).flat_map(|block| run(&mut device, block));
            heard.collect::<Vec<f64>>()
        };
        let whole = blocks(5_000);
        assert!(blocks(1) == whole && blocks(128) == whole && blocks(333) == whole);
    }
    check::<Glue>(&glue());
    check::<Multiband>(&multiband());
    check::<SumLimiter>(&limiter());
}

#[test]
fn a_broken_sample_is_over_when_it_is_over() {
    fn check<D: Sum>(settings: &D::Settings) {
        let sound = tone(1_000.0, 0.5, RATE, 200 * MS);
        for broken in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            let (mut device, mut whole) = (D::made(settings, RATE), D::made(settings, RATE));
            run(&mut whole, &sound);
            run(&mut device, &sound);
            // Until it is out again, one side alone is broken.
            let mut left = vec![0.0; 1 + device.latency()];
            let mut right = left.clone();
            left[0] = broken;
            device.process([&mut left, &mut right], [&[], &[]]);
            let (heard, wanted) = (run(&mut device, &sound), run(&mut whole, &sound));
            near(
                rms_db(&heard[100 * MS..]),
                rms_db(&wanted[100 * MS..]),
                0.001,
            );
        }
    }
    check::<Glue>(&glue());
    check::<Multiband>(&multiband());
    check::<SumLimiter>(&limiter());
}

#[test]
fn a_restart_forgets_the_sound_and_keeps_the_level() {
    let mut device = Multiband::made(&multiband(), RATE);
    run(&mut device, &vec![0.5; 1_000]);
    device.restart();
    assert!(run(&mut device, &[0.0; 500]).iter().all(|x| *x == 0.0));

    // A sound that is all on one side of nothing: the high-pass holds some of it.
    let (mut device, mut other) = (Glue::made(&glue(), RATE), Glue::made(&glue(), RATE));
    let held = vec![0.5; 200 * MS];
    assert_eq!(run(&mut device, &held), run(&mut other, &held));
    device.restart();
    let after = [&mut device, &mut other].map(|d| run(d, &tone(1_000.0, 0.5, RATE, 2 * MS)));
    assert!(after[0][0] == after[1][0] && after[0] != after[1]);
    // The level it has come to stays: a fresh one would let this through.
    assert!(after[0][24].abs() < 0.4);
}

#[test]
fn the_quieter_side_takes_part_when_it_is_nearly_as_loud() {
    // By how many dB the first millisecond of a tone lowers it.
    let lowers = |beside: f64| {
        let mut left = tone(1_000.0, 0.5, RATE, MS);
        let mut right: Vec<f64> = left.iter().map(|x| x * beside).collect();
        let mut device = Glue::made(&glue(), RATE);
        device.process([&mut left, &mut right], [&[], &[]]);
        -20.0 * device.take_lowest().log10()
    };
    assert_eq!(lowers(0.3), lowers(0.0));
    let more = lowers(1.0) / lowers(0.0);
    assert!((1.05..1.2).contains(&more), "{more} times as much");
}

#[test]
fn what_is_out_of_range_is_named_and_changes_nothing() {
    fn check<D: Sum>(settings: &D::Settings, wrong: &D::Settings, said: &str) {
        let error = D::check(wrong).unwrap_err().to_string();
        assert!(error.starts_with(said), "{error}");
        let (mut asked, mut left_alone) = (D::made(settings, RATE), D::made(settings, RATE));
        asked.adjust(wrong, false);
        let sound = tone(1_000.0, 0.5, RATE, 50 * MS);
        assert_eq!(run(&mut asked, &sound), run(&mut left_alone, &sound));
    }
    let wrong = GlueSettings {
        threshold_db: -41.0,
        ..glue()
    };
    check::<Glue>(&glue(), &wrong, "a threshold (dB) of -41 ");
    assert!(Glue::new(&wrong, RATE).is_err());
    let wrong = GlueSettings {
        gain_db: 37.0,
        ..glue()
    };
    check::<Glue>(&glue(), &wrong, "a gain (dB) of 37 ");
    for (gain_db, ceiling_db, said) in [
        (-37.0, -1.0, "a gain (dB) of -37 "),
        (0.0, 0.5, "a ceiling (dB) of 0.5 "),
    ] {
        let wrong = SumLimiterSettings {
            gain_db,
            ceiling_db,
        };
        check::<SumLimiter>(&limiter(), &wrong, said);
        assert!(SumLimiter::new(&wrong, RATE).is_err());
    }
    type Change = fn(&mut MultibandSettings);
    let changes: [(Change, &str); 12] = [
        (|s| s.low_hz = 19.0, "a lower crossover (Hz) of 19 "),
        (
            |s| s.high_hz = 199.0,
            "an upper crossover (Hz) of 199 is not between 200",
        ),
        (|s| s.gain_db = f64::NAN, "a gain (dB) of NaN"),
        (|s| s.low.input_db = 25.0, "an input gain (dB) of 25"),
        (|s| s.low.above_db = 1.0, "an upper threshold (dB) of 1"),
        (|s| s.mid.above_ratio = -1.1, "an upper ratio of -1.1"),
        (|s| s.mid.above_ratio = 0.1, "an upper ratio of 0.1"),
        (|s| s.mid.below_db = -81.0, "a lower threshold (dB) of -81"),
        (|s| s.high.below_ratio = -0.1, "a lower ratio of -0.1"),
        (|s| s.high.attack_ms = 0.0, "an attack (ms) of 0"),
        (|s| s.high.release_ms = 3_001.0, "a release (ms) of 3001"),
        (|s| s.high.gain_db = -25.0, "a band's gain (dB) of -25"),
    ];
    for (change, said) in changes {
        let mut wrong = multiband();
        change(&mut wrong);
        check::<Multiband>(&multiband(), &wrong, said);
        assert!(Multiband::new(&wrong, RATE).is_err());
    }
}

#[test]
fn settings_go_through_json_and_back() {
    let text = r#"{"threshold_db":-20,"attack":"1 ms","release":"0.6 s"}"#;
    assert_eq!(serde_json::from_str::<GlueSettings>(text).unwrap(), glue());
    let other = GlueSettings {
        attack: GlueAttack::Ms30,
        release: GlueRelease::Auto,
        ..glue()
    };
    let text = serde_json::to_string(&other).unwrap();
    assert!(
        text.contains(r#""attack":"30 ms","release":"auto""#),
        "{text}"
    );
    assert_eq!(serde_json::from_str::<GlueSettings>(&text).unwrap(), other);
    let text = serde_json::to_string(&multiband()).unwrap();
    assert_eq!(
        serde_json::from_str::<MultibandSettings>(&text).unwrap(),
        multiband()
    );
    let text = r#"{"ceiling_db":-12}"#;
    assert_eq!(
        serde_json::from_str::<SumLimiterSettings>(text).unwrap(),
        limiter()
    );
}

/// What is left of a sound far over full scale, as a broken device gives it. A
/// mixer lets up to +120 dB through to here.
#[test]
fn however_loud_a_sound_is_it_is_only_lowered_and_then_over() {
    fn check<D: Sum>(settings: &D::Settings) {
        for rate in [44_100, 48_000, 96_000] {
            let second = rate as usize;
            for loud_db in [40.0, 62.0, 120.0] {
                let level = 10_f64.powf(loud_db / 20.0);
                let held = vec![level; second / 20];
                for loud in [held, tone(8_000.0, level, rate, second / 20), vec![level]] {
                    let mut device = D::made(settings, rate);
                    let heard = run(&mut device, &loud);
                    let most = heard.iter().fold(0.0_f64, |most, x| most.max(x.abs()));
                    assert!(
                        heard.iter().all(|x| x.is_finite()),
                        "{loud_db} dB at {rate}"
                    );
                    // The crossovers alone let some of a step get over itself.
                    assert!(most <= 2.0 * level, "{most} of {level} at {rate}");
                    // In a mixer that hears something broken.
                    device.restart();
                    let quiet = tone(1_000.0, 0.02, rate, 4 * second);
                    let after = run(&mut device, &quiet);
                    assert!(after.iter().all(|x| x.is_finite() && x.abs() < 0.03));
                    let (after, quiet) = (&after[3 * second..], &quiet[3 * second..]);
                    near(rms_db(after), rms_db(quiet), 0.01);
                }
            }
        }
    }
    let low = GlueSettings {
        threshold_db: -30.0,
        ..glue()
    };
    check::<Glue>(&low);
    // Over the clip more sound does not pull more.
    check::<Glue>(&GlueSettings {
        soft_clip: true,
        ..low
    });
    check::<Multiband>(&multiband());
    check::<SumLimiter>(&limiter());
    // The loudest a number can be is not for ever either.
    let mut device = Multiband::made(&multiband(), RATE);
    run(&mut device, &[f64::MAX, -f64::MAX, f64::MAX]);
    let after = run(&mut device, &tone(1_000.0, 0.02, RATE, 3_000 * MS));
    assert!(after.iter().all(|x| x.is_finite()));
}

/// By how much of itself the limiter lowers a steady sound that `down` of it is
/// too loud for, each frame after that sound is over.
fn lets_go(down: f64, rate: u32, seconds: usize) -> Vec<f64> {
    let mut device = SumLimiter::made(&limiter(), rate);
    let ceiling = 10_f64.powf(-12.0 / 20.0);
    let late = device.latency();
    run(
        &mut device,
        &vec![ceiling / (1.0 - down); rate as usize / 10],
    );
    let quiet = vec![0.01; seconds * rate as usize];
    let heard = run(&mut device, &quiet);
    heard[late..].iter().map(|x| 1.0 - x / 0.01).collect()
}

#[test]
fn the_limiter_gives_back_fast_what_it_took_deep_and_the_rest_slowly() {
    for rate in [44_100, 48_000, 96_000, 192_000] {
        let frames = |ms: f64| (ms * f64::from(rate) / 1000.0).round() as usize;
        let left = (-1.0_f64).exp();
        let deep = lets_go(0.8, rate, 8);
        near(deep[frames(7.0)] / deep[frames(2.0)], left, 0.001);
        let shallow = lets_go(0.08, rate, 8);
        near(shallow[frames(252.0)] / shallow[frames(2.0)], left, 0.001);
        // Nothing of it stays.
        assert_eq!(deep.last(), Some(&0.0));
        assert_eq!(shallow.last(), Some(&0.0));
    }
}

#[test]
fn nothing_passes_the_ceiling_of_the_limiter() {
    let ceiling = 10_f64.powf(-12.0 / 20.0);
    for rate in [44_100, 48_000, 96_000, 192_000] {
        let settings = SumLimiterSettings {
            gain_db: 6.0,
            ..limiter()
        };
        let mut device = SumLimiter::made(&settings, rate);
        // 1.33 ms, in whole frames.
        near(device.latency() as f64, f64::from(rate) / 750.0, 1.0);
        let mut sound = tone(3_777.0, 0.9, rate, 20_000);
        for (k, x) in sound.iter_mut().enumerate() {
            *x *= [1.0, 0.1, 0.02, 30.0, 0.2][k / 37 % 5];
        }
        let heard = run(&mut device, &sound);
        let most = heard.iter().fold(0.0_f64, |most, x| most.max(x.abs()));
        assert!(most <= ceiling + 1e-8, "{most} at {rate}");
        near(most, ceiling, 0.001);
    }
}

#[test]
fn the_limiter_goes_down_in_a_soft_slope_that_ends_at_the_peak() {
    let mut device = SumLimiter::made(&limiter(), RATE);
    let mut sound = vec![0.1; 2_000];
    sound[1_000] = 1.0;
    let heard = run(&mut device, &sound);
    let heard = &heard[device.latency()..];
    let down: Vec<f64> = heard.iter().map(|x| 1.0 - x / 0.1).collect();
    assert_eq!(down[871], 0.0);
    let all = 1.0 - 10_f64.powf(-12.0 / 20.0);
    near(heard[1_000], 1.0 - all, 1e-9);
    // Half of the way in the middle, where it is the steepest: twice as steep
    // as an even way would be.
    near(down[936] / all, 0.5, 0.01);
    near((down[937] - down[936]) / all, 1.0 / 65.0, 1e-3);
    near(device.take_lowest(), 1.0 - all, 1e-9);
}

#[test]
fn under_its_ceiling_the_limiter_leaves_every_bit() {
    let sound = tone(1_000.0, 0.25, RATE, 20_000);
    let mut device = SumLimiter::made(&limiter(), RATE);
    let heard = run(&mut device, &sound);
    let late = device.latency();
    assert_eq!(heard[late..], sound[..20_000 - late]);
    assert_eq!(device.take_lowest(), 1.0);
    // It forgets what waits.
    device.restart();
    assert_eq!(run(&mut device, &[0.0; 200]), [0.0; 200]);
}

#[test]
fn the_louder_side_rules_the_limiter() {
    for (l, r) in [(1.0, 0.1), (0.1, 1.0)] {
        let mut device = SumLimiter::made(&limiter(), RATE);
        let (mut left, mut right) = (vec![l; 500], vec![r; 500]);
        device.process([&mut left, &mut right], [&[], &[]]);
        let ceiling = 10_f64.powf(-12.0 / 20.0);
        near(left[400], l * ceiling, 1e-9);
        near(right[400], r * ceiling, 1e-9);
    }
}

#[test]
fn no_sound_is_too_loud_for_the_ceiling_of_the_limiter() {
    // As loud as a mixer lets a sound be, and raised by the most there is.
    for ceiling_db in [-33.0, -12.0, 0.0] {
        let settings = SumLimiterSettings {
            gain_db: 36.0,
            ceiling_db,
        };
        let mut device = SumLimiter::made(&settings, RATE);
        let heard = run(&mut device, &vec![1e6; 2_000]);
        let ceiling = 10_f64.powf(ceiling_db / 20.0);
        near(heard[1_999], ceiling, 1e-4 * ceiling);
    }
}

#[test]
fn the_limiter_glides_to_another_ceiling() {
    let mut device = SumLimiter::made(&limiter(), RATE);
    run(&mut device, &[1.0; 1_000]);
    let lower = SumLimiterSettings {
        ceiling_db: -24.0,
        ..limiter()
    };
    device.adjust(&lower, true);
    let heard = run(&mut device, &[1.0; 2_000]);
    let [from, to] = [-12.0, -24.0].map(|db| 10_f64.powf(db / 20.0));
    // Half of the 10 ms, and the middle of its slope.
    near(heard[480 + 64], f64::midpoint(from, to), 1e-3);
    near(heard[1_999], to, 1e-9);
}

#[test]
fn the_limiter_tells_what_it_lowers_without_its_gain() {
    let settings = SumLimiterSettings {
        gain_db: 6.0,
        ..limiter()
    };
    let mut device = SumLimiter::made(&settings, RATE);
    run(&mut device, &[1.0; 500]);
    near(20.0 * device.take_lowest().log10(), -18.0, 1e-6);
}

#[test]
fn a_broken_side_does_not_lower_the_other_one() {
    for broken in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        for side in [0, 1] {
            let mut device = SumLimiter::made(&limiter(), RATE);
            let mut sound = [vec![0.1; 1_000], vec![0.1; 1_000]];
            sound[side][300] = broken;
            let [left, right] = &mut sound;
            device.process([left, right], [&[], &[]]);
            let late = device.latency();
            assert!(sound[1 - side][late..].iter().all(|x| *x == 0.1));
            assert!(sound[side][late + 301..].iter().all(|x| *x == 0.1));
        }
    }
}

#[test]
fn a_restart_of_a_limiter_that_is_off_forgets_the_sound_too() {
    let mut device = SumLimiter::made(&limiter(), RATE);
    device.adjust(&limiter(), false);
    run(&mut device, &[0.1; 2_000]);
    device.restart();
    assert_eq!(run(&mut device, &[0.0; 200]), [0.0; 200]);
}
