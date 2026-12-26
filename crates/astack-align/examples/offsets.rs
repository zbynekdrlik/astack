//! Tells how late recorded inputs are against the first, and when that changes:
//!
//! `cargo run --release -p astack-align --example offsets -- first.wav other.wav …`
//!
//! Each file is one channel, and all begin at the same moment. `FARTHEST_MS`
//! says how large an offset is looked for (1000).

use std::error::Error;

use astack_align::Finder;
use hound::{SampleFormat, WavReader};

/// The samples of a file with one channel.
fn samples(path: &str, rate: u32) -> Result<impl Iterator<Item = f32> + use<>, Box<dyn Error>> {
    let mut wav = WavReader::open(path)?;
    let spec = wav.spec();
    if spec.channels != 1 || spec.sample_rate != rate {
        return Err(format!("{path}: one channel at {rate} Hz is needed").into());
    }
    let full = f64::from(spec.bits_per_sample - 1).exp2();
    let mut bad = false;
    Ok(std::iter::from_fn(move || {
        if bad {
            return None;
        }
        let next = match spec.sample_format {
            SampleFormat::Int => {
                (wav.samples::<i32>().next()).map(|x| x.map(|x| (f64::from(x) / full) as f32))
            }
            SampleFormat::Float => wav.samples::<f32>().next(),
        };
        match next? {
            Ok(x) => Some(x),
            Err(error) => {
                eprintln!("the file ends early: {error}");
                bad = true;
                None
            }
        }
    }))
}

fn main() -> Result<(), Box<dyn Error>> {
    let farthest = std::env::var("FARTHEST_MS").map_or(Ok(1_000.0), |ms| ms.parse())?;
    let mut files = std::env::args().skip(1);
    let first = files.next().ok_or("the first file is missing")?;
    if files.len() == 0 {
        return Err("a second file is missing".into());
    }
    let rate = WavReader::open(&first)?.spec().sample_rate;
    for other in files {
        println!("{other} against {first}");
        let mut finder = Finder::new(rate, farthest)?;
        let mut told = None;
        let (mut windows, mut known) = (0_u32, 0_u32);
        for (n, frame) in samples(&first, rate)?
            .zip(samples(&other, rate)?)
            .enumerate()
        {
            if !finder.feed([frame]) {
                continue;
            }
            windows += 1;
            let offset = finder.offset();
            known += u32::from(offset.is_some_and(|offset| offset.seconds_ago == 0));
            let now = offset.map(|offset| (offset.frames, offset.inverted));
            if now != told {
                let at = n as f64 / f64::from(rate);
                match offset {
                    Some(o) => println!(
                        "  {at:>8.0} s  {:>8} frames {:>9.3} ms  spread {}{}",
                        o.frames,
                        o.frames as f64 * 1_000.0 / f64::from(rate),
                        o.spread,
                        if o.inverted { "  upside down" } else { "" }
                    ),
                    None => println!("  {at:>8.0} s  not known"),
                }
                told = now;
            }
        }
        println!("  {known} of {windows} windows agree with what is told");
    }
    Ok(())
}
