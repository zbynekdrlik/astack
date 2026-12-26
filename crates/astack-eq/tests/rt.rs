//! Nothing in the sound thread allocates or frees. The first test proves that
//! the detector sees an allocation. A program of its own, because it takes over
//! the allocator.

use assert_no_alloc::{AllocDisabler, assert_no_alloc, reset_violation_count, violation_count};
use astack_core::Insert;
use astack_eq::settings::{BandSettings, Equaliser, EqualiserSettings, Shape};
use astack_eq::{Band, BandKind, EqParams, Equalizer, response_db};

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

fn peak(freq_hz: f64, gain_lin: f64) -> Band {
    Band {
        kind: BandKind::Peak,
        enabled: true,
        freq_hz,
        gain_lin,
        bw_oct: 1.0,
    }
}

#[test]
fn eq_process_set_reset_and_response_do_not_allocate() {
    let mut p = EqParams::standard_flat();
    p.bands[2] = peak(1000.0, 2.0);
    let mut q = p;
    q.bands[2] = peak(3000.0, 0.5);
    q.bands[0].enabled = true;
    q.global_gain = 0.7;
    let mut eq = Equalizer::<2>::new(&p, 96_000.0);
    let (mut l, mut r) = (vec![0.1; 4096], vec![-0.2; 4096]);
    allocation_free(|| {
        eq.set(&q);
        assert!(!eq.is_identity());
        eq.process([l.as_mut_slice(), r.as_mut_slice()]);
        eq.reset();
        eq.process([l.as_mut_slice(), r.as_mut_slice()]);
        assert!(response_db(&q, 96_000.0, 1000.0).is_finite());
        assert_eq!(eq.params(), q);
    });
}

#[test]
fn an_equaliser_by_its_settings_does_not_allocate() {
    let of = |shape, hz| EqualiserSettings {
        bands: vec![BandSettings {
            shape,
            hz,
            gain_db: 6.0,
            q: 0.7,
        }],
    };
    let (bell, shelf) = (of(Shape::Bell, 1_000.0), of(Shape::LowShelf, 300.0));
    let wrong = of(Shape::Bell, 1.0);
    let mut equaliser = Equaliser::new(&bell, 96_000).unwrap();
    let (mut l, mut r) = (vec![0.1; 4096], vec![-0.2; 4096]);
    allocation_free(|| {
        for on in [true, false] {
            assert!(equaliser.set(&shelf, on).is_ok() && equaliser.set(&wrong, on).is_err());
            equaliser.process([&mut l, &mut r], [&[], &[]]);
            equaliser.restart();
        }
    });
}
