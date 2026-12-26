//! What `Listener` says of whole sounds.

use assert_no_alloc::{AllocDisabler, assert_no_alloc, violation_count};
use astack_hearing::{Heard, Listener};

#[global_allocator]
static ALLOCATOR: AllocDisabler = AllocDisabler;

/// Speech to 2.2 s, silence to 2.7 s, chords to 5.7 s, then speech over chords.
fn sound() -> Vec<f32> {
    let (sound, _) = include_bytes!("data/sound.s16").as_chunks::<2>();
    let sample = |bytes: &[u8; 2]| f32::from(i16::from_le_bytes(*bytes)) / 32_768.0;
    sound.iter().map(sample).collect()
}

/// The sound at three times or six times the rate, as straight lines from one
/// sample to the next.
fn at(rate: u32) -> Vec<f32> {
    let times = rate / 16_000;
    let sound = sound();
    let steps = sound.windows(2).flat_map(|pair| {
        let (from, to) = (pair[0], pair[1]);
        (0..times).map(move |i| from + (to - from) * i as f32 / times as f32)
    });
    steps.collect()
}

/// What it says of each second.
fn told(listener: &mut Listener, sound: &[f32]) -> Vec<Heard> {
    let mut told = Vec::new();
    for block in sound.chunks(256) {
        if listener.feed(block.iter().copied()) {
            told.extend(listener.heard());
        }
    }
    told
}

#[test]
fn speech_music_and_both_are_told_apart() {
    for rate in [16_000, 48_000, 96_000] {
        let mut listener = Listener::new(rate).unwrap();
        assert_eq!(listener.heard(), None);
        let told = told(&mut listener, &at(rate));
        assert_eq!(told.len(), 7, "at {rate}");
        for heard in &told {
            assert!(heard.singing < 0.05, "{heard:?} at {rate}");
        }
        assert!(told[0].speech > 0.5 && told[0].music < 0.05, "{told:?}");
        assert!(told[3].speech < 0.05 && told[3].music > 0.95, "{told:?}");
        assert!(told[6].speech > 0.2 && told[6].music > 0.95, "{told:?}");
    }
}

#[test]
fn a_second_is_the_mean_of_what_the_network_said() {
    let (said, _) = include_bytes!("data/said.f32").as_chunks::<4>();
    let said: Vec<f32> = said.iter().map(|x| f32::from_le_bytes(*x)).collect();
    let mut listener = Listener::new(16_000).unwrap();
    // 24 samples of the filter before the first of the sound.
    let told = told(&mut listener, &sound());
    for (second, heard) in told.iter().enumerate() {
        let mean = |part: usize| {
            let answers = said.iter().skip(part).step_by(3);
            answers.skip(100 * second).take(100).sum::<f32>() / 100.0
        };
        for (is, part) in [heard.speech, heard.singing, heard.music]
            .into_iter()
            .zip(0..)
        {
            assert!(
                (is - mean(part)).abs() < 0.05,
                "{heard:?} in second {second}"
            );
        }
    }
}

#[test]
fn nothing_is_heard_in_silence() {
    let mut listener = Listener::new(48_000).unwrap();
    let told = told(&mut listener, &vec![0.0; 48_000 * 5]);
    assert_eq!(told.len(), 3);
    for heard in told {
        let all = heard.speech + heard.singing + heard.music;
        assert!(all < 0.1, "{heard:?}");
    }
}

#[test]
fn the_first_second_is_told_after_2_6_seconds() {
    let mut listener = Listener::new(48_000).unwrap();
    let first = (0..).find(|_| listener.feed([0.0])).unwrap();
    // 260 steps, the rest of a window and the reach of the filter.
    let seconds = f64::from(first) / 48_000.0;
    assert!((seconds - 2.615).abs() < 0.001, "{seconds}");
}

#[test]
fn broken_samples_are_silence_and_too_loud_ones_full_scale() {
    let clean = told(&mut Listener::new(16_000).unwrap(), &sound());
    let with = |broken: f32, whole: f32| {
        let put = |by: f32| {
            let mut sound = sound();
            sound.iter_mut().step_by(4_001).for_each(|x| *x = by);
            told(&mut Listener::new(16_000).unwrap(), &sound)
        };
        assert_eq!(put(broken), put(whole), "{broken}");
        assert_ne!(put(broken), clean);
    };
    with(f32::NAN, 0.0);
    with(f32::INFINITY, 0.0);
    with(1e30, 1.0);
    with(-7.0, -1.0);
}

#[test]
fn after_a_gap_it_begins_anew() {
    let mut listener = Listener::new(16_000).unwrap();
    let first = told(&mut listener, &sound());
    listener.feed(sound().into_iter().take(12_345));
    listener.restart();
    assert_eq!(listener.heard(), None);
    assert_eq!(told(&mut listener, &sound()), first);
}

#[test]
fn a_rate_it_cannot_take_is_refused() {
    for rate in [16_000, 384_000] {
        assert!(Listener::new(rate).is_ok());
    }
    for rate in [0, 15_999, 384_001] {
        let error = Listener::new(rate).err().unwrap().to_string();
        assert!(error.contains(&rate.to_string()), "{error}");
    }
}

#[test]
fn it_allocates_only_when_it_is_made() {
    let mut listener = Listener::new(48_000).unwrap();
    let sound = at(48_000);
    assert_no_alloc(|| {
        listener.feed(sound.iter().copied());
        listener.restart();
        listener.feed(sound.iter().copied());
    });
    assert_eq!(violation_count(), 0);
}
