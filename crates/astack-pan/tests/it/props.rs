//! No pan and no gain makes a law leave its bounds. `ASTACK_FUZZ_ITERS` and
//! `ASTACK_FUZZ_SEED` make the run longer or another one.

use astack_pan::constant_power::StereoGain;
use astack_pan::{constant_power, mono_downmix, reaper};

struct Rng(u64);

impl Rng {
    fn bits(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    fn unit(&mut self) -> f64 {
        (self.bits() >> 11) as f64 / (1u64 << 53) as f64
    }
    fn range(&mut self, a: f64, b: f64) -> f64 {
        a + (b - a) * self.unit()
    }
    fn below(&mut self, n: usize) -> usize {
        (self.bits() % n as u64) as usize
    }
    fn chance(&mut self, p: f64) -> bool {
        self.unit() < p
    }
}

fn env(name: &str, default: u64) -> u64 {
    std::env::var(name)
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}

fn rng() -> Rng {
    Rng(env("ASTACK_FUZZ_SEED", 0x5eed_2026) | 1)
}

fn iterations(default: u64) -> u64 {
    env("ASTACK_FUZZ_ITERS", default)
}

const WEIRD: [f64; 5] = [f64::NAN, f64::INFINITY, -1.0, 0.0, 1e300];

fn value(rng: &mut Rng, lo: f64, hi: f64) -> f64 {
    if rng.chance(0.03) {
        WEIRD[rng.below(WEIRD.len())]
    } else {
        rng.range(lo, hi)
    }
}

#[test]
fn fuzz_pan_and_gains_stay_bounded() {
    let mut r = rng();
    for _ in 0..iterations(60) * 20 {
        let p = value(&mut r, -1.5, 1.5);
        for (l, r) in [constant_power::gains(p), reaper::gains(p)] {
            assert!(
                (0.0..=1.4143).contains(&l) && (0.0..=1.4143).contains(&r),
                "{p}"
            );
            assert!(mono_downmix(1.0, 1.0, l, r).abs() <= 1.5);
        }
        let mut g = StereoGain::new(96_000.0, r.range(0.0, 4.0), r.chance(0.5), p);
        g.set(r.range(0.0, 4.0), r.chance(0.5), value(&mut r, -1.0, 1.0));
        for _ in 0..r.below(2000) {
            let (a, b) = g.tick();
            assert!((0.0..=5.7).contains(&a) && (0.0..=5.7).contains(&b));
        }
    }
}
