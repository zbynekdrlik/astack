//! Says what the rider would do to a recording, a line for every so many
//! seconds: what it hears, how loud it is, and the gain it would give.
//!
//! `cargo run --release -p astack-rider --example ride -- service.wav [10]`
//!
//! The recording has to be from before the engineer's fader; otherwise the gain
//! comes on top of what the engineer did.

use astack_hearing::Listener;
use astack_loudness::LoudnessWindow;
use astack_rider::{Kind, Range, Rider, RiderSettings};

const SETTINGS: RiderSettings = RiderSettings {
    speech: Range {
        from_lufs: -20.0,
        to_lufs: -18.0,
    },
    music: Range {
        from_lufs: -15.0,
        to_lufs: -12.5,
    },
    most_db: 12.0,
};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut arguments = std::env::args().skip(1);
    let file = arguments.next().ok_or("which file?")?;
    let every: u32 = arguments.next().map_or(Ok(10), |every| every.parse())?;
    if every == 0 {
        return Err("a line for every 0 seconds?".into());
    }
    let mut wav = hound::WavReader::open(file)?;
    let spec = wav.spec();
    let samples: Box<dyn Iterator<Item = hound::Result<f32>>> = match spec.sample_format {
        hound::SampleFormat::Float => Box::new(wav.samples::<f32>()),
        hound::SampleFormat::Int => {
            let full = (1_u64 << (spec.bits_per_sample - 1)) as f32;
            let samples = wav.samples::<i32>();
            Box::new(samples.map(move |sample| sample.map(|sample| sample as f32 / full)))
        }
    };
    let mut listener = Listener::new(spec.sample_rate)?;
    let mut window = LoudnessWindow::new(spec.sample_rate);
    let mut rider = Rider::new(&SETTINGS)?;
    let (mut frame, mut second) = (Vec::new(), 0);
    println!("  at    kind      LUFS   gain dB");
    for sample in samples {
        frame.push(sample?);
        if frame.len() < usize::from(spec.channels) {
            continue;
        }
        let (left, right) = (frame[0], *frame.get(1).unwrap_or(&frame[0]));
        frame.clear();
        window.feed(&[left], &[right]);
        if !listener.feed([(left + right) / 2.0]) {
            continue;
        }
        let loudness = window.short_term().unwrap_or(f64::NEG_INFINITY);
        if let Some(heard) = listener.heard() {
            rider.second(heard, loudness);
        }
        second += 1;
        if second % every == 0 {
            let kind = match rider.kind() {
                Some(Kind::Speech) => "speech",
                Some(Kind::Music) => "music",
                None => "-",
            };
            println!(
                "{:3}:{:02}  {kind:6} {loudness:7.1} {:+9.1}",
                second / 60,
                second % 60,
                rider.gain_db()
            );
        }
    }
    Ok(())
}
