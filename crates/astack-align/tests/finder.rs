//! Made-up sound with a known offset. What lies on the way (another level, an
//! equaliser, a room, other sources on top) must not hide it, and where there
//! is nothing to tell, nothing may be told.

use astack_align::{Finder, Offset};

const RATE: u32 = 16_000;

/// A repeatable source of noise between -1 and 1.
struct Noise(u64);

impl Noise {
    fn next(&mut self) -> f64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as f64 / (1u64 << 52) as f64 - 1.0
    }
}

fn frames(seconds: f64) -> usize {
    (seconds * f64::from(RATE)) as usize
}

/// Something like speech: noise with most of its power low, in syllables and
/// pauses.
fn speech(seed: u64, seconds: f64) -> Vec<f64> {
    let mut noise = Noise(seed);
    let (mut low, mut loud, mut left) = (0.0, 0.0, 0);
    (0..frames(seconds))
        .map(|_| {
            if left == 0 {
                left = 1000 + ((noise.next() + 1.0) * 2000.0) as usize;
                loud = if noise.next() > 0.3 { 0.0 } else { 0.4 };
            }
            left -= 1;
            low += 0.2 * (noise.next() - low);
            low * loud
        })
        .collect()
}

/// `samples` later by `frames`, or earlier.
fn later(samples: &[f64], frames: i64) -> Vec<f64> {
    (0..samples.len() as i64)
        .map(|n| {
            let from = usize::try_from(n - frames).ok();
            from.and_then(|n| samples.get(n)).copied().unwrap_or(0.0)
        })
        .collect()
}

fn mix(parts: &[(&[f64], f64)]) -> Vec<f64> {
    (0..parts[0].0.len())
        .map(|n| parts.iter().map(|(sound, gain)| sound[n] * gain).sum())
        .collect()
}

/// Bass down and treble up by 6 dB each, around 1 kHz.
fn equalised(samples: &[f64]) -> Vec<f64> {
    let step = 1.0 - (-std::f64::consts::TAU * 1000.0 / f64::from(RATE)).exp();
    let mut low = 0.0;
    (samples.iter())
        .map(|x| {
            low += step * (x - low);
            low * 0.5 + (x - low) * 2.0
        })
        .collect()
}

/// A hall: the sound itself and 400 reflections that die away in a second.
fn in_a_hall(samples: &[f64]) -> Vec<f64> {
    let mut noise = Noise(77);
    let ways: Vec<(usize, f64)> = (0..400)
        .map(|_| {
            let after = 0.01 + 0.5 * (noise.next() + 1.0) * 0.9;
            (frames(after), noise.next() * 0.25 * (-5.0 * after).exp())
        })
        .collect();
    (0..samples.len())
        .map(|n| {
            let back = |(after, gain): &(usize, f64)| {
                n.checked_sub(*after).map_or(0.0, |n| samples[n] * gain)
            };
            samples[n] + ways.iter().map(back).sum::<f64>()
        })
        .collect()
}

fn feed(finder: &mut Finder, a: &[f64], b: &[f64]) -> usize {
    let frames: Vec<(f32, f32)> = a
        .iter()
        .zip(b)
        .map(|(a, b)| (*a as f32, *b as f32))
        .collect();
    frames
        .chunks(480)
        .filter(|part| finder.feed(part.iter().copied()))
        .count()
}

fn finder() -> Finder {
    Finder::new(RATE, 1_000.0).unwrap()
}

fn found(a: &[f64], b: &[f64]) -> Option<Offset> {
    let mut finder = finder();
    feed(&mut finder, a, b);
    finder.offset()
}

#[test]
fn a_known_offset_is_found_to_the_frame_both_ways() {
    let voice = speech(1, 40.0);
    for by in [0, 1, 777, -777, 16_000, -16_000] {
        let offset = found(&voice, &later(&voice, by)).unwrap();
        let known = Offset {
            frames: by,
            agree: 5,
            spread: 0,
            inverted: false,
            seconds_ago: 0,
        };
        assert_eq!(offset, known);
    }
}

#[test]
fn it_is_told_after_three_windows_and_not_before() {
    let voice = speech(1, 40.0);
    let other = later(&voice, 100);
    let mut finder = finder();
    // Three windows of 5 s, and 1 s on both sides.
    let end = frames(17.0);
    assert_eq!(feed(&mut finder, &voice[..end - 1], &other[..end - 1]), 2);
    assert_eq!(finder.offset(), None);
    assert!(finder.feed([(voice[end - 1] as f32, other[end - 1] as f32)]));
    let offset = finder.offset().unwrap();
    assert_eq!((offset.frames, offset.agree), (100, 3));
}

#[test]
fn a_hall_an_equaliser_and_louder_sources_on_top_do_not_hide_it() {
    let voice = speech(1, 40.0);
    let heard = later(&in_a_hall(&equalised(&voice)), 2_345);
    let (band, crowd) = (speech(5, 40.0), speech(9, 40.0));
    let hall = mix(&[(&heard, 0.1), (&band, 0.15), (&crowd, 0.1)]);
    let offset = found(&voice, &hall).unwrap();
    assert!(offset.frames.abs_diff(2_345) <= 2, "{offset:?}");
    assert!(!offset.inverted);
}

#[test]
fn the_other_polarity_is_told() {
    let voice = speech(1, 40.0);
    let turned = mix(&[(&later(&voice, 50), -0.3)]);
    let offset = found(&voice, &turned).unwrap();
    assert_eq!((offset.frames, offset.inverted), (50, true));
}

#[test]
fn nothing_is_told_where_there_is_nothing_in_common() {
    let voice = speech(1, 40.0);
    assert_eq!(found(&voice, &speech(2, 40.0)), None);
    assert_eq!(found(&voice, &vec![0.0; voice.len()]), None);
    assert_eq!(found(&vec![0.0; voice.len()], &voice), None);
    // Too soft to be anything but the noise of a device.
    assert_eq!(found(&voice, &mix(&[(&voice, 1e-4)])), None);
}

/// White noise as a device adds it, the same in both inputs.
fn hiss(level: f64, count: usize) -> Vec<f64> {
    let mut noise = Noise(4711);
    (0..count).map(|_| noise.next() * level).collect()
}

/// Speech at 48 kHz, with next to nothing over 3 kHz.
fn dull_speech(seed: u64, count: usize) -> Vec<f64> {
    let mut last = [0.0; 3];
    let mut noise = Noise(seed);
    let (mut loud, mut left) = (0.0, 0);
    (0..count)
        .map(|_| {
            if left == 0 {
                left = 3000 + ((noise.next() + 1.0) * 6000.0) as usize;
                loud = if noise.next() > 0.3 { 0.0 } else { 0.8 };
            }
            left -= 1;
            let mut x = noise.next() * loud;
            for low in &mut last {
                *low += 0.12 * (x - *low);
                x = *low;
            }
            x
        })
        .collect()
}

#[test]
fn a_soft_noise_in_both_does_not_beat_the_voice() {
    const FAST: u32 = 96_000;
    let voice = dull_speech(1, 18 * FAST as usize);
    let noise = hiss(0.000_5, voice.len());
    let first = mix(&[(&voice, 1.0), (&noise, 1.0)]);
    let second = mix(&[(&later(&voice, 2_880), 1.0), (&noise, 1.0)]);
    let mut finder = Finder::new(FAST, 300.0).unwrap();
    feed(&mut finder, &first, &second);
    assert_eq!(finder.offset().unwrap().frames, 2_880);
}

#[test]
fn clicks_in_both_are_not_the_sound() {
    let click = |samples: &[f64], every: f64, height: f64| {
        let mut clicked = samples.to_vec();
        for n in (0..clicked.len()).step_by(frames(every)).skip(1) {
            clicked[n] += height;
        }
        clicked
    };
    let voice = speech(1, 40.0);
    let other = speech(2, 40.0);
    assert_eq!(
        found(&click(&voice, 4.9, 1.0), &click(&other, 4.9, 1.0)),
        None
    );
    let hall = later(&in_a_hall(&voice), 480);
    let offset = found(&click(&voice, 2.3, 1.0), &click(&hall, 2.3, 1.0)).unwrap();
    assert_eq!(offset.frames, 480);
}

#[test]
fn a_constant_is_silence() {
    let constant = |height: f64| vec![height; frames(40.0)];
    assert_eq!(found(&constant(0.001), &constant(0.003)), None);
}

#[test]
fn one_wrong_window_changes_nothing() {
    let voice = speech(1, 40.0);
    let (right, wrong) = (later(&voice, 100), later(&voice, 5_000));
    // The third window lies from 11 to 16 s.
    let heard: Vec<f64> = (0..voice.len())
        .map(|n| {
            if (frames(11.5)..frames(15.5)).contains(&n) {
                wrong[n]
            } else {
                right[n]
            }
        })
        .collect();
    let mut finder = finder();
    let mut told = Vec::new();
    for from in (0..voice.len()).step_by(frames(1.0)) {
        let to = from + frames(1.0);
        if feed(&mut finder, &voice[from..to], &heard[from..to]) > 0 {
            told.push(finder.offset().map(|offset| (offset.frames, offset.agree)));
        }
    }
    let known = |agree| Some((100, agree));
    assert_eq!(
        told,
        [None, None, None, known(3), known(4), known(4), known(4)]
    );
}

#[test]
fn a_new_polarity_is_told_after_three_windows() {
    let voice = speech(1, 47.0);
    let turn = frames(26.0);
    let other: Vec<f64> = (voice.iter().enumerate())
        .map(|(n, x)| if n < turn { *x } else { -x })
        .collect();
    let mut finder = finder();
    feed(&mut finder, &voice[..frames(27.0)], &other[..frames(27.0)]);
    assert!(!finder.offset().unwrap().inverted);
    feed(
        &mut finder,
        &voice[frames(27.0)..frames(42.0)],
        &other[frames(27.0)..frames(42.0)],
    );
    let now = finder.offset().unwrap();
    assert_eq!((now.inverted, now.agree), (true, 3));
}

#[test]
fn a_sound_that_repeats_itself_tells_nothing() {
    // A held chord, and a loop of a quarter of a second.
    let chord: Vec<f64> = (0..frames(40.0))
        .map(|n| {
            let t = n as f64 / f64::from(RATE) * std::f64::consts::TAU;
            let note = |hz: &f64| (t * hz).sin() + (2.0 * t * hz).sin() / 2.0;
            [220.0, 277.18, 329.63].iter().map(note).sum::<f64>() * 0.1
        })
        .collect();
    assert_eq!(found(&chord, &later(&chord, 300)), None);
    let bar = speech(3, 0.25);
    let looped: Vec<f64> = bar.iter().copied().cycle().take(frames(40.0)).collect();
    assert_eq!(found(&looped, &later(&looped, 300)), None);
}

#[test]
fn a_change_is_seen_after_three_windows() {
    let voice = speech(1, 60.0);
    let (before, after) = (later(&voice, 100), later(&voice, 900));
    let mut finder = finder();
    let change = frames(32.0);
    feed(&mut finder, &voice[..change], &before[..change]);
    assert_eq!(finder.offset().unwrap().frames, 100);
    let mut told = Vec::new();
    for from in (change..voice.len()).step_by(frames(5.0)) {
        let to = (from + frames(5.0)).min(voice.len());
        feed(&mut finder, &voice[from..to], &after[from..to]);
        told.push((finder.offset()).map(|offset| (offset.frames, offset.seconds_ago)));
    }
    assert_eq!(told[..2], [Some((100, 5)), Some((100, 10))]);
    assert_eq!(told.last(), Some(&Some((900, 0))));
}

#[test]
fn a_pause_keeps_what_is_known_and_says_how_old_it_is() {
    let voice = speech(1, 32.0);
    let mut finder = finder();
    feed(&mut finder, &voice, &later(&voice, 100));
    let known = finder.offset().unwrap();
    assert_eq!(known.seconds_ago, 0);
    let silence = vec![0.0; frames(21.0)];
    feed(&mut finder, &silence, &silence);
    let old = finder.offset().unwrap();
    assert_eq!((old.frames, old.agree), (known.frames, known.agree));
    assert!((15..=20).contains(&old.seconds_ago), "{old:?}");
    finder.restart();
    assert_eq!(finder.offset(), None);
    // From there it begins anew.
    assert_eq!(
        feed(&mut finder, &voice[..frames(17.0)], &voice[..frames(17.0)]),
        3
    );
    assert_eq!(finder.offset().unwrap().frames, 0);
}

#[test]
fn a_clock_that_runs_away_shows_in_the_spread() {
    // One frame more in each window, 12.5 ppm.
    let voice = speech(1, 40.0);
    let crept: Vec<f64> = (0..voice.len())
        .map(|n| n.checked_sub(100 + n / 80_000).map_or(0.0, |n| voice[n]))
        .collect();
    let offset = found(&voice, &crept).unwrap();
    assert_eq!((offset.agree, offset.spread), (5, 4));
    // The one in the middle of the last five windows.
    assert_eq!(offset.frames, 104);
}

#[test]
fn broken_samples_are_silence() {
    let voice = speech(1, 40.0);
    let mut broken = later(&voice, 100);
    for n in (0..broken.len()).step_by(frames(1.0)) {
        broken[n] = [f64::NAN, f64::INFINITY][n / frames(1.0) % 2];
    }
    assert_eq!(found(&voice, &broken).unwrap().frames, 100);
}

#[test]
fn a_range_or_a_rate_that_makes_no_sense_is_refused() {
    for ms in [9.9, 10_001.0, f64::NAN] {
        assert!(Finder::new(RATE, ms).is_err());
    }
    for rate in [0, 7_999, 384_001, u32::MAX] {
        assert!(Finder::new(rate, 100.0).is_err());
    }
}

#[test]
fn the_smallest_range_is_of_use() {
    let voice = speech(1, 40.0);
    for by in [0, 100, -160] {
        let mut finder = Finder::new(RATE, 10.0).unwrap();
        feed(&mut finder, &voice, &later(&voice, by));
        assert_eq!(finder.offset().unwrap().frames, by);
    }
}
