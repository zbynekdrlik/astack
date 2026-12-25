//! Nothing in the sound thread allocates or frees. The first test proves that
//! the detector sees an allocation. A program of its own, because it takes over
//! the allocator.

use assert_no_alloc::{AllocDisabler, assert_no_alloc, reset_violation_count, violation_count};
use astack_core::meter::{PeakMeter, seconds, to_db};
use astack_core::ramp::Ramp;
use astack_core::sanitize::{Trips, sanitize};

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
fn meters_ramps_and_the_sanitiser_do_not_allocate() {
    let mut meter = PeakMeter::<2>::new();
    let mut trips = Trips::default();
    let mut ramp = Ramp::new(0.0, 960);
    let (mut l, mut r) = (vec![0.25; 512], vec![f64::NAN; 512]);
    allocation_free(|| {
        ramp.set(1.0);
        let mut acc = ramp.tick();
        meter.observe([l.as_slice(), r.as_slice()]);
        acc += to_db(meter.take()[0]) + seconds(96_000, 96_000.0);
        assert!(trips.check([l.as_mut_slice(), r.as_mut_slice()]));
        assert!(!sanitize([l.as_mut_slice(), r.as_mut_slice()]));
        assert!(acc.is_finite());
    });
}
