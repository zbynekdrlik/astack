//! What it measured when it came here (`goldens/README.md`).

use astack_loudness::LoudnessWindow;
use serde_json::Value;

/// Noise in parts of different loudness, the same on every system.
fn sound(frames: u32, seed: u32) -> Vec<f32> {
    let mut state = seed;
    (0..frames)
        .map(|k| {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let loud = [0.02, 0.5, 0.001, 0.0, 0.1][(k / 30_000 % 5) as usize];
            (loud * (f64::from(state >> 8) / f64::from(1 << 23) - 1.0)) as f32
        })
        .collect()
}

#[test]
fn it_measures_what_it_measured() {
    let text = include_str!("../../goldens/loudness.json");
    let goldens: Value = serde_json::from_str(text).unwrap();
    let mut said = 0;
    for case in goldens["cases"].as_array().unwrap() {
        let rate = case["rate"].as_u64().unwrap() as u32;
        let mut window = LoudnessWindow::new(rate);
        // As `f64`, which a sample of the other kind is the same in.
        let [left, right] = [1, 2].map(|seed| {
            sound(400_000, seed)
                .into_iter()
                .map(f64::from)
                .collect::<Vec<_>>()
        });
        let rows = case["rows"].as_array().unwrap();
        assert_eq!(rows.len(), 100);
        for ((l, r), row) in left.chunks(4_000).zip(right.chunks(4_000)).zip(rows) {
            window.feed(l, r);
            let is = [window.momentary(), window.short_term(), window.voice()];
            for (is, wanted) in is.into_iter().zip(row.as_array().unwrap()) {
                let near = match (is, wanted.as_f64()) {
                    (Some(is), Some(wanted)) => {
                        said += 1;
                        (is - wanted).abs() < 1e-9
                    }
                    (is, wanted) => is == wanted,
                };
                assert!(near, "{rate}: {is:?}, not {wanted}");
            }
        }
    }
    assert!(said > 300, "{said}");
}
