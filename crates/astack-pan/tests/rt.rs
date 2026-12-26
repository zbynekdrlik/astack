//! Nothing in the sound thread allocates or frees. The first test proves that
//! the detector sees an allocation. A program of its own, because it takes over
//! the allocator.

use assert_no_alloc::{AllocDisabler, assert_no_alloc, reset_violation_count, violation_count};
use astack_pan::constant_power::{StereoGain, gains};
use astack_pan::{mono_downmix, reaper};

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
fn gains_do_not_allocate() {
    let mut g = StereoGain::new(96_000.0, 1.0, false, 0.0);
    allocation_free(|| {
        g.set(0.5, true, -0.3);
        assert!(g.steady().is_none());
        let mut acc = 0.0;
        for _ in 0..2000 {
            let (a, b) = g.tick();
            acc += a + b;
        }
        let (gl, gr) = gains(0.25);
        acc += mono_downmix(0.1, 0.2, gl, gr) + reaper::to_constant_power(0.7);
        assert!(acc.is_finite());
    });
}
