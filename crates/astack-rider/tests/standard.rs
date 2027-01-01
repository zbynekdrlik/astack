//! Speech ends where EBU R 128 measures it, with its pauses.

use core::f64::consts::TAU;

use astack_loudness::LoudnessWindow;
use astack_rider::{Kind, Range, Rider, RiderSettings};
use ebur128::{EbuR128, Mode};

const SECOND: usize = 48_000;
const AIM: f64 = -19.0;

const SETTINGS: RiderSettings = RiderSettings {
    speech: Range {
        from_lufs: AIM,
        to_lufs: AIM,
    },
    music: Range {
        from_lufs: -14.0,
        to_lufs: -14.0,
    },
    most_db: 20.0,
    mood: 0.5,
};

/// Two minutes of words of 1.2 s with 0.9 s between them.
fn speech(loud: f64) -> Vec<f64> {
    let high = 10_f64.powf(loud / 20.0);
    let sample = |k: usize| {
        let is_word = k % (21 * SECOND / 10) < 12 * SECOND / 10;
        let high = if is_word { high } else { high * 0.001 };
        high * (TAU * k as f64 / 48.0).sin()
    };
    (0..120 * SECOND).map(sample).collect()
}

#[test]
fn speech_ends_where_the_standard_measures_it() {
    for loud in [-35.0, -24.0, -12.0] {
        let mut window = LoudnessWindow::new(48_000);
        let mut rider = Rider::new(&SETTINGS).unwrap();
        let mut programme = EbuR128::new(2, 48_000, Mode::I).unwrap();
        for (k, second) in speech(loud).chunks(SECOND).enumerate() {
            let gain = 10_f64.powf(rider.gain_db() / 20.0);
            let led: Vec<f64> = second.iter().map(|sample| sample * gain).collect();
            // By then it is there.
            if k >= 40 {
                programme.add_frames_planar_f64(&[&led, &led]).unwrap();
            }
            window.feed(second, second);
            let words = window.words().unwrap_or(f64::NEG_INFINITY);
            rider.second(Some(Kind::Speech), words);
        }
        let is = programme.loudness_global().unwrap();
        assert!((is - AIM).abs() < 0.15, "{loud}: {is}");
    }
}

#[test]
fn a_soft_speaker_after_loud_music_is_not_led_down() {
    let mut window = LoudnessWindow::new(48_000);
    let mut rider = Rider::new(&SETTINGS).unwrap();
    let high = 10_f64.powf(-14.0 / 20.0);
    let music: Vec<f64> = (0..30 * SECOND)
        .map(|k| high * (TAU * k as f64 / 48.0).sin())
        .collect();
    for second in music.chunks(SECOND) {
        window.feed(second, second);
        let loud = window.short_term().unwrap_or(f64::NEG_INFINITY);
        rider.second(Some(Kind::Music), loud);
    }
    // It is told the moment the music ends, with the music still measured.
    let mut before = rider.second(Some(Kind::Speech), window.words().unwrap());
    for (k, second) in speech(-35.0).chunks(SECOND).take(15).enumerate() {
        window.feed(second, second);
        let gain = rider.second(Some(Kind::Speech), window.words().unwrap());
        assert!(gain >= before, "{k}: {before} to {gain}");
        before = gain;
    }
    assert!(before > 7.0, "{before}");
}
