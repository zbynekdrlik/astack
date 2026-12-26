//! Nothing in the sound thread allocates or frees. The first test proves that
//! the detector sees an allocation. A program of its own, because it takes over
//! the allocator.

use assert_no_alloc::{AllocDisabler, assert_no_alloc, reset_violation_count, violation_count};
use astack_delay::Delay;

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
fn a_line_does_not_allocate_whatever_time_does() {
    let mut line = Delay::new(48_000, 9_600, 512);
    let (mut l, mut r) = (vec![0.1; 512], vec![-0.2; 512]);
    allocation_free(|| {
        for start in [0, 512, 1_024, 50_000, 50_512, 40_000, 9_000_000] {
            line.set_wait(start as usize / 7);
            line.process(start, [&mut l, &mut r]);
        }
        assert!(line.wait() == 9_600);
    });
}
