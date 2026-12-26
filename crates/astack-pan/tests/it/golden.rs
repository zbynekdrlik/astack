//! The measured pan table, the renders that depend on it, and the mono downmix.

use std::fs;
use std::path::Path;

use astack_pan::mono_downmix;
use astack_pan::reaper::gains;
use serde_json::Value;

/// The rows measured for the law `name`.
fn law(name: &str) -> Vec<Value> {
    let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("goldens/laws.json");
    let laws: Value = serde_json::from_slice(&fs::read(file).unwrap()).unwrap();
    laws[name].as_array().unwrap().clone()
}

fn pan_rows() -> Vec<(f64, f64, f64)> {
    law("pan_law")
        .iter()
        .map(|r| {
            (
                r["pan"].as_f64().unwrap(),
                r["gain_l"].as_f64().unwrap(),
                r["gain_r"].as_f64().unwrap(),
            )
        })
        .collect()
}

fn on_grid(p: f64) -> bool {
    ((p * 20.0).round() - p * 20.0).abs() < 1e-9
}

/// 0.04 and 0.86 lie between table nodes: interpolation error, ≤ 1e-5.
fn tolerance(p: f64) -> f64 {
    if on_grid(p) { 1e-15 } else { 1e-5 }
}

#[test]
fn pan_law_matches_the_measured_table() {
    let rows = pan_rows();
    assert_eq!(rows.len(), 43);
    let (mut grid, mut off) = (0.0f64, 0.0f64);
    for (p, gl, gr) in rows {
        let (l, r) = gains(p);
        let err = (l - gl).abs().max((r - gr).abs());
        assert!(err <= tolerance(p), "p = {p}: {err:e}");
        let db = (20.0 * (l.hypot(r) / gl.hypot(gr)).log10()).abs();
        assert!(db < 1e-4, "p = {p}: {db} dB");
        if on_grid(p) {
            grid = grid.max(err);
        } else {
            off = off.max(err);
        }
    }
    println!("golden pan table: max {grid:.3e} on the 0.05 grid, {off:.3e} between nodes");
}

fn measured(row: &Value) -> Vec<(f64, f64)> {
    row["measured"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| (t[0].as_f64().unwrap(), t[1].as_f64().unwrap()))
        .collect()
}

#[test]
fn pan_dependent_renders_match_the_law() {
    // Taps of the renders: stimuli are 0.5 impulses; a stereo source has L
    // at k0 and R at k2, a dual-mono or mono source both at k0.
    let mut worst = 0.0f64;
    let mut n = 0;
    for name in [
        "send_pan",
        "track_pan",
        "mono_media",
        "post_fader",
        "send_vol",
    ] {
        for row in law(name) {
            let p = &row["params"];
            let pan = p["pan"].as_f64().unwrap_or(0.0);
            let want = match name {
                "post_fader" => {
                    let (tl, tr) = gains(p["track_pan"].as_f64().unwrap());
                    let (sl, sr) = gains(pan);
                    let v = 0.5 * p["track_vol"].as_f64().unwrap();
                    vec![(v * tl * sl, 0.0), (0.0, v * tr * sr)]
                }
                "send_vol" => {
                    let (l, r) = gains(0.0);
                    let v = p["vol"].as_f64().unwrap();
                    vec![(0.5 * (v * l), 0.5 * (v * r))]
                }
                _ => {
                    let (l, r) = gains(pan);
                    if p["source"] == "st" {
                        vec![(0.5 * l, 0.0), (0.0, 0.5 * r)]
                    } else {
                        vec![(0.5 * l, 0.5 * r)]
                    }
                }
            };
            let got = measured(&row);
            assert_eq!(got.len(), want.len(), "{name} {p}");
            for ((gl, gr), (wl, wr)) in got.iter().zip(&want) {
                let err = (gl - wl).abs().max((gr - wr).abs());
                let tol = if on_grid(pan) { 1e-15 } else { 1e-5 };
                assert!(err <= tol, "{name} {p}: {err:e}");
                if on_grid(pan) {
                    worst = worst.max(err);
                }
            }
            n += 1;
        }
    }
    assert_eq!(n, 88 + 44 + 3 + 6 + 6);
    println!(
        "golden pan renders (send, track, mono media, post-fader, send volume): max {worst:.3e} on the grid over {n} cases"
    );
}

#[test]
fn mono_downmix_matches_the_measured_law() {
    let rows = law("mono_downmix");
    assert_eq!(rows.len(), 5);
    let mut worst = 0.0f64;
    for row in rows {
        let p = &row["params"];
        let vol = p["vol"].as_f64().unwrap();
        let (l, r) = gains(p["pan"].as_f64().unwrap());
        let (gl, gr) = (vol * l, vol * r);
        // Stereo source: L impulse at k0, R impulse at k2; dual mono: both at k0.
        let (k0, k2) = if p["source"] == "st" {
            (
                mono_downmix(0.5, 0.0, gl, gr),
                mono_downmix(0.0, 0.5, gl, gr),
            )
        } else {
            (mono_downmix(0.5, 0.5, gl, gr), 0.0)
        };
        for (tap, want) in [("L_at_k0", k0), ("R_at_k2", k2)] {
            let got = &row[tap];
            let err = (got[0].as_f64().unwrap() - want)
                .abs()
                .max(got[1].as_f64().unwrap().abs());
            assert!(err <= 1e-15, "{p} {tap}: {err:e}");
            worst = worst.max(err);
        }
    }
    println!("golden mono downmix: max {worst:.3e} over 5 cases");
}
