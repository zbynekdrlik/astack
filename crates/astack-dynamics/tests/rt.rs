//! Nothing in the sound thread allocates or frees. The first test proves that
//! the detector sees an allocation. A program of its own, because it takes over
//! the allocator.

use assert_no_alloc::{AllocDisabler, assert_no_alloc, reset_violation_count, violation_count};
use astack_core::Insert;
use astack_dynamics::{
    BandSettings, Compressor, CompressorSettings, Gate, GateSettings, Glue, GlueAttack,
    GlueRelease, GlueSettings, Limiter, Multiband, MultibandSettings, SumLimiter,
    SumLimiterSettings, TruePeakLimiter,
};

#[global_allocator]
static ALLOCATOR: AllocDisabler = AllocDisabler;

fn allocation_free<F: FnOnce()>(f: F) {
    reset_violation_count();
    assert_no_alloc(f);
    assert_eq!(violation_count(), 0, "the process path allocated");
}

#[test]
fn the_detector_sees_an_allocation() {
    reset_violation_count();
    let v = assert_no_alloc(|| vec![1.0f64; 4]);
    assert!(violation_count() > 0);
    assert_eq!(v.len(), 4);
}

#[test]
fn the_devices_do_not_allocate() {
    let compressor = CompressorSettings {
        threshold_db: -20.0,
        ratio: 4.0,
        attack_ms: 1.0,
        release_ms: 50.0,
        knee_db: 6.0,
        gain_db: 3.0,
        look_ahead_ms: 5.0,
    };
    let gate = GateSettings {
        threshold_db: -20.0,
        return_db: 3.0,
        attack_ms: 1.0,
        hold_ms: 10.0,
        release_ms: 50.0,
        floor_db: -30.0,
        look_ahead_ms: 5.0,
        flip: true,
        keyed: true,
    };
    let wrong = CompressorSettings {
        ratio: 0.0,
        ..compressor
    };
    let mut a = Compressor::new(&compressor, 48_000).unwrap();
    let mut b = Gate::new(&gate, 48_000).unwrap();
    let mut c = Limiter::new(48_000, 0.5, 72);
    let mut d = TruePeakLimiter::new(48_000, 0.5);
    let (mut l, mut r) = (vec![0.9; 4096], vec![-0.2; 4096]);
    let key = vec![0.4; 4096];
    let (mut loud_l, mut loud_r) = (vec![9.0; 16_384], vec![-9.0; 16_384]);
    allocation_free(|| {
        for on in [true, false, true] {
            assert!(a.set(&compressor, on).is_ok() && a.set(&wrong, on).is_err());
            assert!(b.set(&gate, on).is_ok());
            a.process([&mut l, &mut r], [&[], &[]]);
            b.process([&mut l, &mut r], [&key, &key]);
            assert!(d.process([&mut loud_l, &mut loud_r]) < 1.0);
            assert!(c.process([&mut l, &mut r]) <= 1.0);
            assert!(a.take_lowest() <= 1.0 && b.take_lowest() <= 1.0);
            a.restart();
            b.restart();
            c.restart();
            d.restart();
        }
    });
}

#[test]
fn the_devices_for_a_sum_do_not_allocate() {
    let glue = GlueSettings {
        threshold_db: -20.0,
        attack: GlueAttack::Ms1,
        release: GlueRelease::Auto,
        gain_db: 6.0,
        soft_clip: true,
    };
    let band = BandSettings {
        input_db: 3.0,
        above_db: -20.0,
        above_ratio: -0.75,
        below_db: -40.0,
        below_ratio: 0.5,
        attack_ms: 10.0,
        release_ms: 100.0,
        gain_db: 3.0,
    };
    let multiband = MultibandSettings {
        low_hz: 200.0,
        high_hz: 5_000.0,
        low: band,
        mid: band,
        high: band,
        gain_db: -3.0,
    };
    let mut a = Glue::new(&glue, 96_000).unwrap();
    let mut b = Multiband::new(&multiband, 96_000).unwrap();
    let limiter = SumLimiterSettings {
        gain_db: 6.0,
        ceiling_db: -12.0,
    };
    let mut c = SumLimiter::new(&limiter, 96_000).unwrap();
    let (mut l, mut r) = (vec![0.9; 4096], vec![-0.2; 4096]);
    allocation_free(|| {
        for on in [true, false, true] {
            assert!(a.set(&glue, on).is_ok() && b.set(&multiband, on).is_ok());
            assert!(c.set(&limiter, on).is_ok());
            a.process([&mut l, &mut r], [&[], &[]]);
            b.process([&mut l, &mut r], [&[], &[]]);
            c.process([&mut l, &mut r], [&[], &[]]);
            assert!(a.take_lowest() <= 1.0 && b.take_lowest() <= 1.0);
            assert!(c.take_lowest() <= 1.0);
            a.restart();
            b.restart();
            c.restart();
        }
    });
}
