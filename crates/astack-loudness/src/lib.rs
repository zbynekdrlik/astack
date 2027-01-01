//! How loud a sound is right now (ITU-R BS.1770, EBU Tech 3341).
//!
//! `ebur128` measures the same, but adds up all sound of the last three
//! seconds each time it is asked. With some thirty sounds asked several times
//! a second that took half a CPU. This keeps the energy of every ten
//! milliseconds, so asking costs next to nothing.
//!
//! Measuring allocates nothing, locks nothing, waits for nothing and cannot
//! panic.

#![forbid(unsafe_code)]
#![cfg_attr(
    not(test),
    deny(
        clippy::indexing_slicing,
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic
    )
)]

use core::f64::consts::PI;

use astack_core::sanitize::LIMIT;

/// Tenths of a second would be enough for the standard; this moves smoothly.
const PARTS_A_SECOND: usize = 100;
/// Parts in the last 400 ms and in the last three seconds.
const MOMENTARY: usize = 40;
const SHORT_TERM: usize = 300;
/// As long as this a hit lasts, in parts, and so many times the energy of the
/// rest it may have to count as sound that goes on.
const HIT: usize = 16;
const HIT_COUNTS: f64 = 2.0;
/// At this loudness and under it there is silence, in LUFS.
const SILENCE: f64 = -120.0;
/// From this loudness on, over 400 ms, somebody speaks or sings, in LUFS.
const VOICE: f64 = -40.0;
/// The gates of the standard: this loudness and under it is nothing, in LUFS,
/// and what has less than a tenth of the mean energy is a pause.
const NOTHING_SAID: f64 = -70.0;
const PAUSE: f64 = 0.1;
/// Words in fewer blocks than this count as if they were in so many, so that a
/// thump in a pause is not as loud as speech.
const FEW: u32 = 100;
/// Filter states below this are zero; smaller numbers are slow.
const NOTHING: f64 = 1e-30;

/// A filter of second order for both sides at once, which a processor does as
/// fast as one.
#[derive(Clone, Copy)]
struct Filter {
    b: [f64; 3],
    a: [f64; 2],
    past: [[f64; 2]; 2],
}

impl Filter {
    /// The shelf that stands for the head (BS.1770, first stage).
    fn head(rate: f64) -> Self {
        let k = (PI * 1_681.974_450_955_533 / rate).tan();
        let q = 0.707_175_236_955_419_6;
        let high = 10_f64.powf(3.999_843_853_973_347 / 20.0);
        let band = high.powf(0.499_666_774_154_541_6);
        let scale = 1.0 / (1.0 + k / q + k * k);
        Self {
            b: [
                (high + band * k / q + k * k) * scale,
                2.0 * (k * k - high) * scale,
                (high - band * k / q + k * k) * scale,
            ],
            a: [2.0 * (k * k - 1.0) * scale, (1.0 - k / q + k * k) * scale],
            past: [[0.0; 2]; 2],
        }
    }

    /// The low cut (BS.1770, second stage).
    fn low_cut(rate: f64) -> Self {
        let k = (PI * 38.135_470_876_024_44 / rate).tan();
        let q = 0.500_327_037_323_877_3;
        let scale = 1.0 / (1.0 + k / q + k * k);
        Self {
            b: [1.0, -2.0, 1.0],
            a: [2.0 * (k * k - 1.0) * scale, (1.0 - k / q + k * k) * scale],
            past: [[0.0; 2]; 2],
        }
    }

    fn next(&mut self, [l, r]: [f64; 2]) -> [f64; 2] {
        let [b0, b1, b2] = self.b;
        let [a1, a2] = self.a;
        let [[first_l, first_r], [second_l, second_r]] = self.past;
        let (y_l, y_r) = (b0 * l + first_l, b0 * r + first_r);
        self.past = [
            [
                flush(b1 * l - a1 * y_l + second_l),
                flush(b1 * r - a1 * y_r + second_r),
            ],
            [flush(b2 * l - a2 * y_l), flush(b2 * r - a2 * y_r)],
        ];
        [y_l, y_r]
    }
}

fn flush(x: f64) -> f64 {
    if x.abs() < NOTHING { 0.0 } else { x }
}

/// A broken sample, which would stay in the filters, is none.
fn whole(x: f64) -> f64 {
    if x.abs() <= LIMIT { x } else { 0.0 }
}

fn is_over(value: f64, gate: f64) -> bool {
    value.max(gate) != gate
}

/// Measures the loudness of one stereo sound over the last 400 ms and over the
/// last three seconds, and that of the voice in them.
pub struct LoudnessWindow {
    head: Filter,
    low_cut: Filter,
    /// The energy of the last parts, a ring; `at` is the next one written.
    parts: [f64; SHORT_TERM],
    /// Which of them end 400 ms with voice in them.
    voices: [bool; SHORT_TERM],
    at: usize,
    whole: usize,
    /// The part that is being added up.
    energy: f64,
    frames: usize,
    part: usize,
}

impl LoudnessWindow {
    /// For sound at `rate`, which the filters of the standard need to be over
    /// 3,364; under that there never is a loudness.
    #[must_use]
    pub fn new(rate: u32) -> Self {
        Self {
            head: Filter::head(f64::from(rate)),
            low_cut: Filter::low_cut(f64::from(rate)),
            parts: [0.0; SHORT_TERM],
            voices: [false; SHORT_TERM],
            at: 0,
            whole: 0,
            energy: 0.0,
            frames: 0,
            part: (rate as usize / PARTS_A_SECOND).max(1),
        }
    }

    /// Takes more of the sound. A broken sample (no number, or over
    /// [`LIMIT`]) counts as silence.
    pub fn feed<S: Copy + Into<f64>>(&mut self, left: &[S], right: &[S]) {
        for (l, r) in left.iter().zip(right) {
            let weighted = self.head.next([whole((*l).into()), whole((*r).into())]);
            let [l, r] = self.low_cut.next(weighted);
            self.energy += l * l + r * r;
            self.frames += 1;
            if self.frames == self.part {
                self.end_part();
            }
        }
    }

    fn end_part(&mut self) {
        let place = self.at;
        if let Some(part) = self.parts.get_mut(place) {
            *part = self.energy;
        }
        self.at = (place + 1) % SHORT_TERM;
        self.whole = (self.whole + 1).min(SHORT_TERM);
        self.energy = 0.0;
        self.frames = 0;
        let voice = self.momentary().is_some_and(|loud| loud >= VOICE);
        if let Some(part) = self.voices.get_mut(place) {
            *part = voice;
        }
    }

    /// Over the last 400 ms, in LUFS; `None` before there was so much, and for
    /// silence.
    #[must_use]
    pub fn momentary(&self) -> Option<f64> {
        self.over(MOMENTARY)
    }

    /// Over the last three seconds, in LUFS; `None` before there was so much,
    /// and for silence.
    #[must_use]
    pub fn short_term(&self) -> Option<f64> {
        self.over(SHORT_TERM)
    }

    /// Of the parts of the last three seconds with voice in them, in LUFS, so
    /// that a pause does not count; `None` when they are less than a third.
    #[must_use]
    pub fn voice(&self) -> Option<f64> {
        let parts = self.parts.iter().zip(&self.voices);
        let voices = parts.filter(|(_, voice)| **voice);
        let (count, energy) = voices.fold((0, 0.0), |(count, sum), (energy, _)| {
            (count + 1, sum + energy)
        });
        (count >= SHORT_TERM / 3).then(|| self.mean(energy, count))
    }

    /// Of the words in the last three seconds, in LUFS, as loud as BS.1770 says
    /// of a whole programme: of its blocks of 400 ms those at -70 LUFS and under
    /// and those more than 10 LU under the mean are left out. So speech with its
    /// pauses has the loudness that is measured of it afterwards, which
    /// [`LoudnessWindow::short_term`] lies under by half a LU to three. Less than
    /// a second of sound counts as if it lasted one. `None` before there was so
    /// much, and for silence.
    ///
    /// Unlike for [`LoudnessWindow::voice`] it does not matter how loud somebody
    /// speaks; whether anybody does it does not say.
    #[must_use]
    pub fn words(&self) -> Option<f64> {
        let blocks = self.blocks();
        let heard = || {
            let blocks = blocks.iter().copied();
            blocks.filter(|energy| is_over(self.mean(*energy, MOMENTARY), NOTHING_SAID))
        };
        let sum = |gate: f64| {
            let words = heard().filter(|energy| is_over(*energy, gate));
            words.fold((0.0, 0), |(sum, count), energy| (sum + energy, count + 1))
        };
        let (all, count) = sum(0.0);
        let (words, many) = sum(PAUSE * all / f64::from(count));
        let loud = self.mean(words / f64::from(many.max(FEW)), MOMENTARY);
        (self.whole == SHORT_TERM && many > 0).then_some(loud)
    }

    /// The energy of each 400 ms in the last three seconds, one from every part
    /// on, the newest first. Behind the last whole one there is silence.
    fn blocks(&self) -> [f64; SHORT_TERM] {
        let mut blocks = [0.0; SHORT_TERM];
        let mut energy: f64 = self.newest().take(MOMENTARY - 1).sum();
        let ends = self.newest().skip(MOMENTARY - 1);
        for ((block, newest), oldest) in blocks.iter_mut().zip(self.newest()).zip(ends) {
            energy += oldest;
            *block = energy;
            energy -= newest;
        }
        blocks
    }

    /// Over the last 400 ms, in LUFS, as it is without a single hit: a clap, a
    /// drum or a broken sample, of 150 ms at most, adds less than 1 LU to what goes
    /// on around it. Steady sound from 40 Hz on is as loud as [`LoudnessWindow::momentary`]
    /// says. Before the first sound there was silence, which is minus infinity.
    #[must_use]
    pub fn without_hits(&self) -> f64 {
        let mut last = [0.0; MOMENTARY];
        for (part, energy) in last.iter_mut().zip(self.newest()) {
            *part = energy;
        }
        last.sort_unstable_by(f64::total_cmp);
        let (rest, hit) = last.split_at(MOMENTARY - HIT);
        let rest: f64 = rest.iter().sum();
        let hit: f64 = hit.iter().sum();
        let energy = (rest + hit).min(rest * HIT_COUNTS);
        self.mean(energy, MOMENTARY)
    }

    /// The energy of the parts, the newest first.
    fn newest(&self) -> impl Iterator<Item = f64> {
        // The newest part stands before `at`.
        let places = (0..SHORT_TERM).map(|k| (self.at + SHORT_TERM - 1 - k) % SHORT_TERM);
        places.filter_map(|place| self.parts.get(place).copied())
    }

    /// The loudness of `parts` parts with the energy `energy`.
    fn mean(&self, energy: f64, parts: usize) -> f64 {
        -0.691 + 10.0 * (energy / (parts * self.part) as f64).log10()
    }

    fn over(&self, parts: usize) -> Option<f64> {
        let energy: f64 = self.newest().take(parts).sum();
        let loud = self.mean(energy, parts);
        (self.whole >= parts && loud.max(SILENCE) != SILENCE).then_some(loud)
    }
}

#[cfg(test)]
mod tests {
    use core::f64::consts::TAU;

    use ebur128::{EbuR128, Mode};

    use super::*;

    /// Speech-like sound: tones that come and go, with a little noise.
    fn sound(rate: u32, frames: usize) -> (Vec<f32>, Vec<f32>) {
        let mut state = 0x1234_5678_u32;
        let frame = |k: usize| {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let noise = f64::from(state >> 8) / f64::from(1 << 24) - 0.5;
            let t = k as f64 / f64::from(rate);
            let swell = (TAU * 0.7 * t).sin().max(0.0);
            let tone = (TAU * 220.0 * t).sin() + 0.5 * (TAU * 3_100.0 * t).sin();
            (
                (0.2 * swell * tone + 0.05 * noise) as f32,
                (0.1 * tone) as f32,
            )
        };
        (0..frames).map(frame).unzip()
    }

    #[test]
    fn a_single_hit_adds_less_than_one_lu() {
        let tone = |frames: usize, high: f64| -> Vec<f64> {
            let wave = |k: usize| high * (TAU * 1_000.0 * k as f64 / 48_000.0).sin();
            (0..frames).map(wave).collect()
        };
        let mut window = LoudnessWindow::new(48_000);
        assert_eq!(window.without_hits(), f64::NEG_INFINITY);
        // 100 ms are silence yet. Of the 300 the loudest 160 count for no more
        // than the other 140, so 280 of 400 are there.
        let sound = tone(14_400, 0.1);
        window.feed(&sound, &sound);
        let half = window.without_hits();
        let sound = tone(48_000, 0.1);
        window.feed(&sound, &sound);
        let steady = window.without_hits();
        assert!((steady - window.momentary().unwrap()).abs() < 1e-9);
        assert!((steady - half - 1.55).abs() < 0.1, "{half} {steady}");
        // 150 ms at any place, less what the filter lets ring.
        for late in [0, 120, 240, 360] {
            for (frames, high) in [(48_000 + late, 0.1), (6_960, 1.0), (4_800, 0.1)] {
                let sound = tone(frames, high);
                window.feed(&sound, &sound);
            }
            let added = window.without_hits() - steady;
            assert!((0.7..0.9).contains(&added), "{late}: {added}");
            assert!(window.momentary().unwrap() - steady > 10.0);
        }
        // What goes on for longer counts.
        let loud = tone(19_200, 1.0);
        window.feed(&loud, &loud);
        assert!((window.without_hits() - steady - 20.0).abs() < 0.1);
    }

    #[test]
    fn it_measures_what_the_reference_measures() {
        for rate in [44_100, 48_000, 96_000] {
            let mut window = LoudnessWindow::new(rate);
            let mut reference = EbuR128::new(2, rate, Mode::M | Mode::S).unwrap();
            let (left, right) = sound(rate, rate as usize * 6);
            let part = rate as usize / 100;
            for (k, (l, r)) in left
                .chunks(part * 7)
                .zip(right.chunks(part * 7))
                .enumerate()
            {
                window.feed(l, r);
                reference.add_frames_planar_f32(&[l, r]).unwrap();
                let near = |is: Option<f64>, wanted: f64| {
                    let is = is.unwrap();
                    assert!(
                        (is - wanted).abs() < 0.01,
                        "{rate}, {k}: {is}, not {wanted}"
                    );
                };
                if (k + 1) * 7 >= MOMENTARY && l.len() == part * 7 {
                    near(window.momentary(), reference.loudness_momentary().unwrap());
                }
                if (k + 1) * 7 >= SHORT_TERM && l.len() == part * 7 {
                    near(window.short_term(), reference.loudness_shortterm().unwrap());
                }
            }
        }
    }

    #[test]
    fn it_says_nothing_before_it_has_heard_enough() {
        let mut window = LoudnessWindow::new(48_000);
        let (left, right) = sound(48_000, 3 * 48_000);
        let mut feed = |from: usize, to: usize| {
            window.feed(&left[from..to], &right[from..to]);
            (window.momentary().is_some(), window.short_term().is_some())
        };
        assert_eq!(feed(0, 19_199), (false, false));
        assert_eq!(feed(19_199, 19_200), (true, false));
        assert_eq!(feed(19_200, 143_999), (true, false));
        assert_eq!(feed(143_999, 144_000), (true, true));
    }

    #[test]
    fn a_pause_does_not_make_a_voice_quieter() {
        // A tone of 1 kHz is as loud as it is high (EBU Tech 3341).
        let after = |tone_db: f64, tone: usize, pause: usize| {
            let mut window = LoudnessWindow::new(48_000);
            let level = 10_f64.powf(tone_db / 20.0);
            let tone: Vec<f32> = (0..tone * 480)
                .map(|k| (level * (TAU * k as f64 / 48.0).sin()) as f32)
                .collect();
            window.feed(&[0.0; 48_000], &[0.0; 48_000]);
            window.feed(&tone, &tone);
            let pause = vec![0.0; pause * 480];
            window.feed(&pause, &pause);
            window.voice()
        };
        let near = |is: Option<f64>, wanted: f64| {
            let is = is.unwrap();
            assert!((is - wanted).abs() < 0.05, "{is}, not {wanted}");
        };
        near(after(-20.0, 300, 0), -20.0);
        // The voice lasts as long as it is in the last 400 ms.
        near(after(-20.0, 100, 0), -20.0);
        near(
            after(-20.0, 100, 39),
            -20.0 + 10.0 * (100.0_f64 / 139.0).log10(),
        );
        near(
            after(-20.0, 100, 100),
            -20.0 + 10.0 * (100.0_f64 / 139.0).log10(),
        );
        near(after(-20.0, 61, 39), -20.0 + 10.0 * 0.61_f64.log10());
        assert_eq!(after(-20.0, 60, 39), None, "less than a third");
        assert_eq!(after(-20.0, 100, 250), None, "it was too long ago");
        near(after(-39.5, 300, 0), -39.5);
        assert_eq!(after(-40.5, 300, 0), None, "too quiet for a voice");
    }

    /// A tone of 1 kHz, so many parts of 10 ms of each height in LUFS.
    fn tones(parts: &[(usize, f64)]) -> Vec<f64> {
        let tone = |&(parts, loud): &(usize, f64)| {
            let high = 10_f64.powf(loud / 20.0);
            (0..parts * 480).map(move |k| high * (TAU * k as f64 / 48.0).sin())
        };
        parts.iter().flat_map(tone).collect()
    }

    fn words(parts: &[(usize, f64)]) -> Option<f64> {
        let mut window = LoudnessWindow::new(48_000);
        let sound = tones(parts);
        window.feed(&sound, &sound);
        window.words()
    }

    #[track_caller]
    fn near(is: Option<f64>, wanted: f64, by: f64) {
        let is = is.unwrap();
        assert!((is - wanted).abs() < by, "{is}, not {wanted}");
    }

    #[test]
    fn words_are_as_loud_as_the_standard_says() {
        // Words of 1.2 s with 0.9 s between them, whoever speaks how loud.
        for loud in [-12.0, -23.0, -35.0, -50.0] {
            let mut window = LoudnessWindow::new(48_000);
            let mut reference = EbuR128::new(2, 48_000, Mode::I).unwrap();
            let sound = tones(&[(120, loud), (90, loud - 40.0)].repeat(20));
            let (mut energy, mut seconds) = (0.0, 0.0);
            for second in sound.chunks(48_000) {
                window.feed(second, second);
                reference.add_frames_planar_f64(&[second, second]).unwrap();
                if let Some(words) = window.words() {
                    energy += 10_f64.powf(words / 10.0);
                    seconds += 1.0;
                }
            }
            let is = 10.0 * f64::log10(energy / seconds);
            near(Some(is), reference.loudness_global().unwrap(), 0.25);
        }
    }

    #[test]
    fn what_is_ten_under_the_words_is_a_pause() {
        near(words(&[(300, -20.0)]), -20.0, 0.01);
        // The gate lies 10 LU under the mean, which the softer half lowers by 2.6.
        near(words(&[(150, -20.0), (150, -34.0)]), -20.6, 0.1);
        let soft = words(&[(150, -20.0), (150, -28.0)]);
        near(soft, -22.3, 0.1);
        assert_eq!(words(&[(299, -20.0)]), None, "three seconds are not full");
    }

    #[test]
    fn a_thump_in_a_pause_is_not_as_loud_as_words() {
        // 50 ms are in 44 of the blocks, which count as 100.
        let thump = [(150, -60.0), (5, 0.0), (145, -60.0)];
        near(words(&thump), -13.0, 0.3);
        // A word of 1.2 s counts in full, but for its ends.
        near(words(&[(90, -60.0), (120, -20.0), (90, -60.0)]), -21.1, 0.1);
    }

    #[test]
    fn in_silence_there_are_no_words() {
        assert_eq!(words(&[(300, f64::NEG_INFINITY)]), None);
        assert_eq!(words(&[(300, -71.0)]), None);
        near(words(&[(300, -69.0)]), -69.0, 0.1);
        // What is under -70 LUFS does not lower the mean either.
        near(words(&[(200, -62.0), (100, -71.0)]), -62.0, 0.5);
        assert_eq!(LoudnessWindow::new(0).words(), None);
    }

    #[test]
    fn a_broken_sample_counts_as_silence() {
        let (left, right) = sound(48_000, 4 * 48_000);
        for broken in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, f64::MAX, -1e200] {
            let after = |sample: f64| {
                let mut window = LoudnessWindow::new(48_000);
                window.feed(&[0.1, sample], &[sample, 0.1]);
                window.feed(&left, &right);
                window.short_term()
            };
            assert!(after(0.0).is_some());
            assert_eq!(after(broken), after(0.0));
        }
    }

    #[test]
    fn silence_has_no_loudness() {
        let mut window = LoudnessWindow::new(48_000);
        window.feed(&[0.0; 200_000], &[0.0; 200_000]);
        assert_eq!((window.momentary(), window.short_term()), (None, None));
        // Nor has what a filter still gives long after the sound ended.
        window.feed(&[1.0; 48_000], &[1.0; 48_000]);
        for _ in 0..20 {
            window.feed(&[0.0; 48_000], &[0.0; 48_000]);
        }
        assert_eq!((window.momentary(), window.short_term()), (None, None));
    }
}
