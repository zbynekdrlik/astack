//! Nothing in the sound thread allocates or frees. The first test proves that
//! the detector sees an allocation. A program of its own, because it takes over
//! the allocator.

use assert_no_alloc::{AllocDisabler, assert_no_alloc, reset_violation_count, violation_count};
use astack_core::Insert;
use astack_leveller::{Leveller, LevellerSettings};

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
fn the_leveller_does_not_allocate() {
    let settings = LevellerSettings {
        target_lufs: -16.0,
        most_db: 9.0,
    };
    let wrong = LevellerSettings {
        most_db: f64::NAN,
        ..settings
    };
    let mut leveller = Leveller::new(&settings, 48_000).unwrap();
    let (mut l, mut r) = (vec![0.0; 240_000], vec![0.0; 240_000]);
    allocation_free(|| {
        // Five seconds each, so it learns louder, softer and much softer sound.
        for (on, high) in [(true, 0.9), (false, 0.5), (true, 0.05), (true, 0.9)] {
            assert!(leveller.set(&settings, on).is_ok() && leveller.set(&wrong, on).is_err());
            for (k, (l, r)) in l.iter_mut().zip(&mut r).enumerate() {
                *l = if k / 24 % 2 == 0 { high } else { -high };
                *r = -*l;
            }
            leveller.process([&mut l, &mut r], [&[], &[]]);
        }
        leveller.restart();
        assert!(leveller.change_db() < -1.0);
    });
}
