//! Says what is heard in a recording, a line for every so many seconds:
//!
//! `cargo run --release -p astack-hearing --example listen -- service.wav [15]`

use astack_hearing::Listener;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut arguments = std::env::args().skip(1);
    let file = arguments.next().ok_or("which file?")?;
    let every: u32 = arguments.next().map_or(Ok(15), |every| every.parse())?;
    if every == 0 {
        return Err("a line for every 0 seconds?".into());
    }
    let mut wav = hound::WavReader::open(file)?;
    let spec = wav.spec();
    let full = match spec.sample_format {
        hound::SampleFormat::Float => 1.0,
        hound::SampleFormat::Int => (1_u64 << (spec.bits_per_sample - 1)) as f32,
    };
    let samples: Box<dyn Iterator<Item = hound::Result<f32>>> = match spec.sample_format {
        hound::SampleFormat::Float => Box::new(wav.samples::<f32>()),
        hound::SampleFormat::Int => Box::new(
            wav.samples::<i32>()
                .map(|sample| sample.map(|sample| sample as f32)),
        ),
    };
    let mut listener = Listener::new(spec.sample_rate)?;
    let (mut second, mut sums) = (0, [0.0; 3]);
    let (mut channel, mut mono) = (0, 0.0);
    println!("from      speech  singing  music");
    for sample in samples {
        mono += sample? / full / f32::from(spec.channels);
        channel += 1;
        if channel < spec.channels {
            continue;
        }
        let judged = listener.feed([mono]);
        (channel, mono) = (0, 0.0);
        let Some(heard) = listener.heard().filter(|_| judged) else {
            continue;
        };
        for (sum, part) in sums
            .iter_mut()
            .zip([heard.speech, heard.singing, heard.music])
        {
            *sum += part / every as f32;
        }
        second += 1;
        if second % every == 0 {
            let from = second - every;
            let [speech, singing, music] = sums;
            println!(
                "{:3}:{:02}   {speech:8.2} {singing:8.2} {music:6.2}",
                from / 60,
                from % 60
            );
            sums = [0.0; 3];
        }
    }
    Ok(())
}
