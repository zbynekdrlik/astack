//! Nothing in the sound thread allocates or frees. The first test proves that
//! the detector sees an allocation. A program of its own, because it takes over
//! the allocator.

use assert_no_alloc::{AllocDisabler, assert_no_alloc, reset_violation_count, violation_count};
use astack_loudness::LoudnessWindow;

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
fn measuring_does_not_allocate() {
    let mut window = LoudnessWindow::new(48_000);
    let sound: Vec<f32> = (0..144_000).map(|k| 0.1 * (k as f32).sin()).collect();
    allocation_free(|| {
        window.feed(&sound, &sound);
        assert!(window.momentary().is_some() && window.short_term().is_some());
        assert!(window.voice().is_some() && window.words().is_some());
    });
}
