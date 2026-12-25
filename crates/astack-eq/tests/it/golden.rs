//! Every measured impulse response within 1e-9, and the response curve within
//! 0.01 dB from 20 Hz to 20 kHz.

use std::collections::BTreeMap;
use std::f64::consts::PI;
use std::fs;
use std::path::Path;

use astack_eq::{Band, BandKind, EqParams, Equalizer, response_db};
use serde_json::Value;

struct Case {
    name: String,
    meta: Value,
    data: Vec<f64>,
}

/// The cases of `<file>.f64`. None may be blank: vectors of zeros would let a
/// silent equaliser pass.
fn cases(file: &str) -> Vec<Case> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("goldens");
    let index: Value = serde_json::from_slice(&fs::read(dir.join("index.json")).unwrap()).unwrap();
    let raw = fs::read(dir.join(format!("{file}.f64"))).unwrap();
    let (values, rest) = raw.as_chunks::<8>();
    assert!(rest.is_empty(), "{file}: not whole numbers");
    let number = |v: &Value| usize::try_from(v.as_u64().unwrap()).unwrap();
    index[file]
        .as_object()
        .unwrap()
        .iter()
        .map(|(name, meta)| {
            let at = number(&meta["offset"]);
            let len = number(&meta["shape"][0]);
            let data: Vec<f64> = values[at..at + len]
                .iter()
                .map(|b| f64::from_le_bytes(*b))
                .collect();
            assert!(data.iter().any(|x| *x != 0.0), "{file}/{name} is blank");
            Case {
                name: name.clone(),
                meta: meta.clone(),
                data,
            }
        })
        .collect()
}

fn band(v: &Value) -> Band {
    let kind = match v["kind"].as_str().unwrap() {
        "high_pass" => BandKind::HighPass,
        "low_shelf" => BandKind::LowShelf,
        "band" => BandKind::Peak,
        "high_shelf" => BandKind::HighShelf,
        other => panic!("unknown band kind {other}"),
    };
    Band {
        kind,
        enabled: v["enabled"].as_bool().unwrap(),
        freq_hz: v["freq_hz"].as_f64().unwrap(),
        gain_lin: v["gain_lin"].as_f64().unwrap(),
        bw_oct: v["bw_oct"].as_f64().unwrap(),
    }
}

/// The EQ a golden case rendered: one band in its standard slot (the matrix)
/// or all five (the edges).
fn eq_of(meta: &Value) -> (EqParams, &'static str) {
    if let Some(b) = meta["params"].get("band") {
        let b = band(b);
        let mut p = EqParams::standard_flat();
        let (slot, name) = match b.kind {
            BandKind::HighPass => (0, "high_pass"),
            BandKind::LowShelf => (1, "low_shelf"),
            BandKind::Peak => (2, "peak"),
            BandKind::HighShelf => (4, "high_shelf"),
        };
        p.bands[slot] = b;
        return (p, name);
    }
    let eq = &meta["params"]["eq"];
    let bands: Vec<Band> = eq["bands"].as_array().unwrap().iter().map(band).collect();
    let p = EqParams {
        bands: bands.try_into().unwrap(),
        global_gain: eq["global_gain"].as_f64().unwrap(),
    };
    (p, "edge")
}

fn rate(file: &str) -> f64 {
    file.rsplit('-').next().unwrap().parse().unwrap()
}

fn impulse_response(p: &EqParams, fs: f64, n: usize) -> Vec<f64> {
    let mut x = vec![0.0; n];
    x[0] = 1.0;
    Equalizer::<1>::new(p, fs).process([x.as_mut_slice()]);
    x
}

const EQ_FILES: [&str; 3] = ["eq-44100", "eq-48000", "eq-96000"];

#[test]
fn every_eq_golden_matches_within_1e_9() {
    let mut worst: BTreeMap<String, (f64, usize)> = BTreeMap::new();
    for file in EQ_FILES {
        let fs = rate(file);
        for c in cases(file) {
            let (p, name) = eq_of(&c.meta);
            let y = impulse_response(&p, fs, c.data.len());
            let err = y
                .iter()
                .zip(&c.data)
                .map(|(a, b)| (a - b).abs())
                .fold(0.0, f64::max);
            assert!(err <= 1e-9, "{file}/{}: {err:e}", c.name);
            let w = worst.entry(format!("eq {file} {name}")).or_insert((0.0, 0));
            *w = (w.0.max(err), w.1 + 1);
        }
    }
    assert_eq!(worst.values().map(|w| w.1).sum::<usize>(), 426 + 426 + 427);
    for (cat, (err, n)) in worst {
        println!("golden {cat}: max {err:.3e} over {n} cases (≤ 1e-9)");
    }
}

fn dtft_db(h: &[f64], fs: f64, f: f64) -> f64 {
    let w = 2.0 * PI * f / fs;
    let (re, im) = h.iter().enumerate().fold((0.0, 0.0), |(re, im), (n, x)| {
        let ph = w * n as f64;
        (re + x * ph.cos(), im - x * ph.sin())
    });
    10.0 * (re * re + im * im).log10()
}

fn log_freqs() -> Vec<f64> {
    (0..=30)
        .map(|i| 20.0 * 1000f64.powf(f64::from(i) / 30.0))
        .collect()
}

#[test]
fn eq_response_is_within_0_01_db_from_20_hz_to_20_khz() {
    // REAPER's own response: the DTFT of every golden impulse response that has
    // decayed inside its 256 taps (tail ≤ 1e-9 of the peak), against response_db.
    let (mut worst, mut decayed) = (0.0f64, 0);
    for file in EQ_FILES {
        let fs = rate(file);
        for c in cases(file) {
            let peak = c.data.iter().fold(0.0f64, |m, x| m.max(x.abs()));
            let tail = c.data[224..].iter().fold(0.0f64, |m, x| m.max(x.abs()));
            if tail > 1e-9 * peak {
                continue;
            }
            decayed += 1;
            let (p, _) = eq_of(&c.meta);
            for f in log_freqs().into_iter().filter(|f| *f < 0.49 * fs) {
                let err = (dtft_db(&c.data, fs, f) - response_db(&p, fs, f)).abs();
                assert!(err <= 0.01, "{file}/{} at {f} Hz: {err} dB", c.name);
                worst = worst.max(err);
            }
        }
    }
    assert!(decayed > 400, "only {decayed} decayed cases");
    println!(
        "golden eq response (REAPER IR DTFT): max {worst:.3e} dB over {decayed} cases (≤ 0.01 dB)"
    );
}
