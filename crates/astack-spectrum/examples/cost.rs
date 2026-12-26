//! What two of them cost, before and behind some processing:
//!
//! `cargo run --release -p astack-spectrum --example cost`

use std::time::{Duration, Instant};

use astack_spectrum::Spectrum;

const SECONDS: u32 = 60;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    for rate in [48_000, 96_000] {
        let mut both = [Spectrum::new(rate)?, Spectrum::new(rate)?];
        let block = vec![0.1; 128];
        let (mut all, mut longest) = (Duration::ZERO, Duration::ZERO);
        for _ in 0..SECONDS * rate / 128 {
            for one in &mut both {
                let begun = Instant::now();
                one.feed(&block, &block);
                let took = begun.elapsed();
                all += took;
                longest = longest.max(took);
            }
        }
        println!(
            "{rate} Hz: {:.2} % of a core, at most {:.1} ms at once",
            100.0 * all.as_secs_f64() / f64::from(SECONDS),
            1_000.0 * longest.as_secs_f64()
        );
    }
    Ok(())
}
