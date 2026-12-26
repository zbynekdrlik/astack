//! Brings speech, a soft song and a full band to one loudness.
//!
//! It hears the sound half a second before it is heard, so it goes down before
//! a loud entry and not in it. An entry of mere drums is caught in part only;
//! the limiter behind it carries the rest for some three seconds.
//!
//! In an even passage it hardly moves. A single short hit, a clap or a drum, is
//! left to the limiter as long as it is, measured over 400 ms and with the gain,
//! not more than 10 LU over the target; a stronger one lowers the sound from
//! some 0.4 s before it to 0.4 s after it. Hits that come again are part of the
//! programme. So two loud claps within three seconds, or a shout, lower the soft
//! speech after them for some seconds. Single words with seconds between them
//! come out 3 dB too loud in a room that is heard, and very short ones 6 to 9.
//!
//! In a pause, up to -50 LUFS, it stays where it is. What is louder than that
//! and 10 LU softer than the programme is believed after about 7 seconds, and
//! 20 LU softer after about 18. So long the room does not come up, and so long
//! a soft voice after a loud band waits. The target is taken for the programme
//! before the first sound: what begins less than 20 LU under it is believed at
//! once, and what begins softer after about 11 seconds. A slow fade-out is
//! partly undone. Broken samples belong into [`astack_core::sanitize`] before
//! they come here.
//!
//! Processing allocates nothing, locks nothing, waits for nothing and cannot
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

use astack_core::ramp::{Ramp, samples};
use astack_core::setting::{check, gain};
use astack_core::{Ahead, Insert, SettingError};
use astack_loudness::LoudnessWindow;
use serde::{Deserialize, Serialize};

/// It decides so many times a second.
const STEPS: u32 = 100;
/// Steps the sound waits.
const AHEAD: usize = 50;
/// The loudness is that of 400 ms. This many steps ago it was measured around
/// what is heard now.
const AROUND: usize = 30;
/// The steps a change of the gain is spread over.
const SPREAD: usize = 20;
/// Up to this loudness there is a pause, in LUFS.
const PAUSE: f64 = -50.0;
/// The programme is learned from so many steps of sound, pauses left out.
const LAST: usize = 300;
/// In so many of them a single hit is heard, as each looks back 400 ms. The
/// loudest count for so many times the energy of the rest at most. Hits that
/// come again are in the rest too, and count in full.
const HIT: usize = 60;
const HIT_COUNTS: f64 = 2.0;
/// What is ten times softer (10 LU) than the loudest of the rest is a gap
/// between words.
const GAP: f64 = 0.1;
/// Sound so many LU under the programme may be a tail, the room between two
/// phrases or a prayer. It is believed when it lasts, and even softer sound
/// when it lasts long: in LU and seconds.
const SOFT: [(f64, f64); 2] = [(10.0, 4.0), (20.0, 15.0)];
/// The time counts anew when the sound is back this close to the programme.
const BACK: f64 = 5.0;
/// So many steps of soft sound are taken to have been before the first.
const BEGINS: u32 = 4 * STEPS;
/// How the programme goes to another loudness: about two thirds of the way in
/// so many seconds, and no faster than so many LU a second. Louder, softer.
const LOUDER: (f64, f64) = (2.0, 4.0);
const SOFTER: (f64, f64) = (4.0, 2.0);
/// So many LU over the target are part of every programme.
const LIVELY: f64 = 4.0;
/// And so many with the hits in it. One clap stays under it, an entry of drums
/// does not.
const HITS: f64 = 10.0;
/// Nothing is louder than this, in LUFS, but a broken sample.
const LOUDEST: f64 = 0.0;

/// What a [`Leveller`] is set to.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LevellerSettings {
    /// The loudness it goes for, in LUFS, from -40 to 0.
    pub target_lufs: f64,
    /// The most it changes the level slowly, up or down, in dB, from 0 to 20.
    /// Before a loud entry it may go down further for a while.
    pub most_db: f64,
}

impl LevellerSettings {
    fn check(&self) -> Result<(), SettingError> {
        check(&[
            ("a target (LUFS) of", self.target_lufs, -40.0, 0.0),
            ("a range (dB) of", self.most_db, 0.0, 20.0),
        ])
    }
}

/// Brings the passages of a programme to one loudness.
pub struct Leveller {
    settings: LevellerSettings,
    on: bool,
    rate: u32,
    ahead: Ahead,
    window: LoudnessWindow,
    /// Frames in a step, and how many of them are left.
    step: usize,
    left: usize,
    /// How long the sound has been soft, in steps, pauses left out.
    soft: u32,
    /// The last loudnesses of 400 ms, in LUFS, less what may be over the
    /// target, from the one around what is heard now to the newest.
    louds: [f64; AROUND + 1],
    /// The energy of the last steps with sound.
    last: [f64; LAST],
    /// The loudness of the programme, in LUFS. At first it is taken to be right.
    programme: f64,
    /// The last decisions, in dB.
    decided: [f64; SPREAD],
    gain: Ramp,
}

impl Leveller {
    /// For sound at `rate`, of 8 kHz or more.
    ///
    /// # Errors
    ///
    /// Names a setting out of its range.
    pub fn new(settings: &LevellerSettings, rate: u32) -> Result<Self, SettingError> {
        settings.check()?;
        let step = (rate / STEPS).max(1);
        Ok(Self {
            settings: *settings,
            on: true,
            rate,
            ahead: Ahead::new(AHEAD * step as usize),
            window: LoudnessWindow::new(rate),
            step: step as usize,
            left: step as usize,
            // A soft programme is believed from its beginning, the room before
            // it is not.
            soft: BEGINS,
            louds: [f64::NEG_INFINITY; AROUND + 1],
            last: [0.0; LAST],
            programme: settings.target_lufs,
            decided: [0.0; SPREAD],
            gain: Ramp::new(1.0, samples(1.0, f64::from(step) * 1_000.0)),
        })
    }

    /// Sets it anew and switches it on or off, all of it gliding. Off, it only
    /// delays the sound.
    ///
    /// # Errors
    ///
    /// Names a setting out of its range; then nothing changes.
    pub fn set(&mut self, settings: &LevellerSettings, on: bool) -> Result<(), SettingError> {
        settings.check()?;
        self.settings = *settings;
        self.on = on;
        Ok(())
    }

    /// By how much it changes the level now, in dB.
    #[must_use]
    pub fn change_db(&self) -> f64 {
        20.0 * self.gain.value().log10()
    }

    /// Decides from what was heard up to now and what comes.
    fn decide(&mut self) {
        let newest = self.window.momentary().unwrap_or(f64::NEG_INFINITY);
        let much = (self.window.without_hits() - LIVELY).max(newest.min(LOUDEST) - HITS);
        push(&mut self.louds, much);
        let coming = self.louds.into_iter().fold(f64::NEG_INFINITY, f64::max);
        if !is_pause(newest) {
            push(&mut self.last, 10_f64.powf(newest / 10.0));
            let louder = loudness(&self.last) - self.programme;
            self.soft = lasts(self.soft, louder);
            if is_believed(louder, f64::from(self.soft) / f64::from(STEPS)) {
                self.programme += learns(louder) / f64::from(STEPS);
            }
        }
        let LevellerSettings {
            target_lufs,
            most_db,
        } = self.settings;
        let slow = (target_lufs - self.programme).clamp(-most_db, most_db);
        let quick = (coming + slow - target_lufs).max(0.0);
        let decided = if self.on { slow - quick } else { 0.0 };
        push(&mut self.decided, decided);
        self.gain
            .set(gain(self.decided.iter().sum::<f64>() / SPREAD as f64));
    }
}

/// Takes the newest value and lets the oldest, the first, go.
fn push<const N: usize>(row: &mut [f64; N], value: f64) {
    row.rotate_left(1);
    if let Some(last) = row.last_mut() {
        *last = value;
    }
}

/// The loudness of the last steps without a single hit and without gaps, in
/// LUFS.
fn loudness(last: &[f64; LAST]) -> f64 {
    let mut row = *last;
    row.sort_unstable_by(f64::total_cmp);
    let (rest, loudest) = row.split_at(LAST - HIT);
    let gap = GAP * rest.last().copied().unwrap_or(0.0);
    let sum_up = |row: &[f64], most: f64| {
        row.iter()
            .filter(|energy| **energy > gap)
            .fold((0.0, 0.0), |(sum, count), energy| {
                (sum + energy.min(most), count + 1.0)
            })
    };
    let (sum, count) = sum_up(rest, f64::INFINITY);
    if count == 0.0 {
        // The sound has only begun.
        let (sum, count) = sum_up(loudest, f64::INFINITY);
        return 10.0 * (sum / count).log10();
    }
    let (sum_loud, count_loud) = sum_up(loudest, HIT_COUNTS * sum / count);
    10.0 * ((sum + sum_loud) / (count + count_loud)).log10()
}

fn is_pause(loud: f64) -> bool {
    loud <= PAUSE
}

/// How many steps soft sound has lasted, `steps` before, with the next one,
/// `louder` than the programme.
fn lasts(steps: u32, louder: f64) -> u32 {
    let [(soft, _), _] = SOFT;
    if louder <= -soft {
        steps.saturating_add(1)
    } else if louder > -BACK {
        0
    } else {
        steps
    }
}

/// Whether sound that is `louder` than the programme, in LU, and has been soft
/// for `seconds`, belongs to it.
fn is_believed(louder: f64, seconds: f64) -> bool {
    SOFT.iter()
        .all(|(soft, lasts)| louder > -soft || seconds >= *lasts)
}

/// How fast the programme goes to a loudness that is `louder`, in LU a second.
fn learns(louder: f64) -> f64 {
    let ((up, most_up), (down, most_down)) = (LOUDER, SOFTER);
    (louder / up).clamp(0.0, most_up) + (louder / down).clamp(-most_down, 0.0)
}

impl Insert for Leveller {
    fn latency(&self) -> usize {
        self.ahead.frames()
    }

    fn process(&mut self, sound: [&mut [f64]; 2], _key: [&[f64]; 2]) {
        let [left, right] = sound;
        for (l, r) in left.iter_mut().zip(right.iter_mut()) {
            self.window.feed(&[*l], &[*r]);
            self.left -= 1;
            if self.left == 0 {
                self.left = self.step;
                self.decide();
            }
            let gain = self.gain.tick();
            let (out_l, out_r) = self.ahead.next((*l, *r));
            *l = out_l * gain;
            *r = out_r * gain;
        }
    }

    /// Forgets the sound that waits, and not how loud the programme is.
    fn restart(&mut self) {
        self.ahead.clear();
        self.window = LoudnessWindow::new(self.rate);
        self.louds = [f64::NEG_INFINITY; AROUND + 1];
        self.left = self.step;
    }
}

#[cfg(test)]
mod tests {
    use core::f64::consts::TAU;

    use super::*;

    const RATE: u32 = 8_000;
    const SECOND: usize = 8_000;
    const TO_20: LevellerSettings = LevellerSettings {
        target_lufs: -20.0,
        most_db: 10.0,
    };

    /// A tone on both sides with the loudness `lufs`, where the head hears all
    /// tones nearly alike.
    fn tone(lufs: f64, seconds: f64) -> Vec<f64> {
        let high = gain(lufs + 0.691 - 0.65);
        (0..(seconds * SECOND as f64) as usize)
            .map(|k| high * (TAU * 1_000.0 * k as f64 / SECOND as f64).sin())
            .collect()
    }

    fn leveller() -> Leveller {
        Leveller::new(&TO_20, RATE).unwrap()
    }

    /// `times` times a phrase of `loud` LUFS and a gap, in seconds.
    fn phrases(loud: f64, phrase: f64, gap: (f64, f64), times: usize) -> Vec<f64> {
        let (gap_loud, gap_long) = gap;
        let mut one = tone(loud, phrase);
        one.extend(tone(gap_loud, gap_long));
        one.repeat(times)
    }

    /// Runs `sound` through it, and gives by how much each hundredth of a
    /// second is changed when it is heard, in dB.
    fn changes(leveller: &mut Leveller, sound: &[f64]) -> Vec<f64> {
        let mut left = sound.to_vec();
        left.resize(sound.len() + leveller.latency(), 0.0);
        let mut right = left.clone();
        let mut changes = Vec::new();
        for (l, r) in left.chunks_mut(80).zip(right.chunks_mut(80)) {
            leveller.process([l, r], [&[], &[]]);
            changes.push(leveller.change_db());
        }
        assert_eq!(left, right);
        changes.split_off(leveller.latency() / 80)
    }

    fn near(is: f64, wanted: f64, by: f64) {
        assert!((is - wanted).abs() < by, "{is}, not {wanted}");
    }

    #[test]
    fn a_tone_is_as_loud_as_the_tests_take_it_to_be() {
        let mut window = LoudnessWindow::new(RATE);
        let sound = tone(-20.0, 1.0);
        window.feed(&sound, &sound);
        near(window.momentary().unwrap(), -20.0, 0.1);
    }

    #[test]
    fn switched_off_it_only_delays_the_sound() {
        let mut leveller = leveller();
        assert_eq!(leveller.latency(), SECOND / 2);
        leveller.set(&TO_20, false).unwrap();
        let mut left = tone(-5.0, 4.0);
        let sound = left.clone();
        let mut right: Vec<f64> = left.iter().map(|x| -x).collect();
        leveller.process([&mut left, &mut right], [&[], &[]]);
        assert!(left[..SECOND / 2].iter().all(|x| *x == 0.0));
        assert_eq!(left[SECOND / 2..], sound[..sound.len() - SECOND / 2]);
        assert!(left.iter().zip(&right).all(|(l, r)| *l == -r));
        assert_eq!(leveller.change_db(), 0.0);
    }

    #[test]
    fn it_comes_to_the_target_from_both_sides_and_not_further_than_it_may() {
        for (loud, change) in [(-26.0, 6.0), (-14.0, -6.0), (-35.0, 10.0)] {
            let heard = changes(&mut leveller(), &tone(loud, 60.0));
            near(heard[5_900], change, 0.15);
        }
        // Over its range only by what is too much for the target: 15 - 10 - 4.
        let heard = changes(&mut leveller(), &tone(-5.0, 60.0));
        near(heard[5_900], -11.0, 0.15);
    }

    #[test]
    fn at_the_target_it_changes_nothing() {
        let heard = changes(&mut leveller(), &tone(-20.0, 20.0));
        // The first 400 ms are measured with the silence before them.
        for change in &heard {
            assert!(change.abs() < 0.5, "{change}");
        }
        for change in &heard[1_000..] {
            assert!(change.abs() < 0.1, "{change}");
        }
    }

    #[test]
    fn its_bounds_are_where_it_says() {
        assert!(is_pause(-50.0) && !is_pause(-49.99) && is_pause(f64::NEG_INFINITY));
        assert_eq!(
            [-10.0, -9.9, -5.0, -4.9].map(|lu| lasts(7, lu)),
            [8, 7, 7, 0]
        );
        assert_eq!(lasts(u32::MAX, -30.0), u32::MAX);
        assert!(is_believed(-9.9, 0.0) && !is_believed(-10.0, 3.9) && is_believed(-10.0, 4.0));
        assert!(is_believed(-19.9, 4.0) && !is_believed(-20.0, 14.9) && is_believed(-20.0, 15.0));
        let speeds = [
            (4.0, 2.0),
            (20.0, 4.0),
            (0.0, 0.0),
            (-4.0, -1.0),
            (-20.0, -2.0),
        ];
        for (louder, speed) in speeds {
            assert_eq!(learns(louder), speed, "{louder}");
        }
    }

    /// A row with `count` steps of each energy, silent before.
    fn row(parts: &[(usize, f64)]) -> [f64; LAST] {
        let mut row = [0.0; LAST];
        let mut slots = row.iter_mut().rev();
        for (count, energy) in parts {
            slots.by_ref().take(*count).for_each(|slot| *slot = *energy);
        }
        row
    }

    #[test]
    fn hits_and_gaps_are_not_in_the_loudness() {
        let db = |ratio: f64| 10.0 * ratio.log10();
        // What is just as soft as a gap may be is one.
        near(
            loudness(&row(&[(200, 1.0), (50, 0.1), (50, 0.01)])),
            0.0,
            1e-9,
        );
        near(
            loudness(&row(&[(200, 1.0), (100, 0.2)])),
            db(220.0 / 300.0),
            1e-9,
        );
        // A hit counts twice the rest, and one step more is no single hit.
        near(
            loudness(&row(&[(60, 1e9), (240, 1.0)])),
            db(360.0 / 300.0),
            1e-9,
        );
        near(loudness(&row(&[(61, 1e3), (239, 1.0)])), 30.0, 1e-9);
        near(
            loudness(&row(&[(60, 1.5), (240, 1.0)])),
            db(330.0 / 300.0),
            1e-9,
        );
        // The sound has only begun.
        near(loudness(&row(&[(1, 0.5)])), db(0.5), 1e-9);
        near(loudness(&row(&[(60, 0.5)])), db(0.5), 1e-9);
    }

    #[test]
    fn it_learns_what_is_louder_faster_than_what_is_softer() {
        let after = |from: f64, to: f64, seconds: usize| {
            let mut sound = tone(from, 30.0);
            sound.extend(tone(to, 40.0));
            changes(&mut leveller(), &sound)[3_000 + 100 * seconds]
        };
        // Of 4 LU, after three seconds: more than a half up, a third down.
        near(after(-22.0, -18.0, 3), -0.4, 0.2);
        near(after(-18.0, -22.0, 3), -0.8, 0.2);
        near(after(-18.0, -22.0, 20), 2.0, 0.15);
        // 14 LU softer: it waits, and then it goes.
        near(after(-14.0, -28.0, 4), -6.0, 0.5);
        // Some six seconds until it goes, three at 2 LU a second until 8 are left,
        // and six in which these get to 8 / e^1.5.
        near(after(-14.0, -28.0, 15), 6.2, 0.3);
    }

    #[test]
    fn speech_with_gaps_stays_where_it_is() {
        // A word alone in three seconds is half a hit, and gets the most.
        for (phrase, gap, most) in [
            (0.7, (-90.0, 0.5), 2.0),
            (0.7, (-90.0, 3.0), 2.0),
            (0.7, (-45.0, 3.0), 4.0),
            (0.4, (-45.0, 3.0), 7.0),
            (1.5, (-90.0, 3.0), 1.5),
            (1.5, (-45.0, 3.0), 1.5),
            (4.0, (-38.0, 3.0), 1.5),
        ] {
            let heard = changes(&mut leveller(), &phrases(-20.0, phrase, gap, 12));
            for change in &heard[500..] {
                assert!((-0.2..most).contains(change), "{phrase} {gap:?}: {change}");
            }
        }
    }

    #[test]
    fn a_single_hit_is_left_to_the_limiter() {
        let one = 1.0 / SECOND as f64;
        for (high, long) in [(0.3, 0.02), (0.2, 0.05), (0.15, 0.14), (0.1, one)] {
            for late in [0, 20, 40, 60] {
                let mut sound = tone(-30.0, 40.0);
                let hit = sound.iter_mut().skip(30 * SECOND + late);
                for (k, x) in hit.take((long * SECOND as f64) as usize).enumerate() {
                    *x = high * (TAU * 1_000.0 * (k as f64 + 0.5) / SECOND as f64).sin();
                }
                let heard = changes(&mut leveller(), &sound);
                for change in &heard[2_900..] {
                    near(*change, 10.0, 1.0);
                }
            }
        }
    }

    #[test]
    fn a_strong_hit_or_a_broken_sample_is_over_in_a_second() {
        let one = 1.0 / SECOND as f64;
        for (high, long, least) in [(1.0, 0.14, -6.0), (1e6, one, -10.5)] {
            let mut sound = tone(-30.0, 40.0);
            let hit = sound.iter_mut().skip(30 * SECOND);
            for (k, x) in hit.take((long * SECOND as f64) as usize).enumerate() {
                *x = high * (TAU * 1_000.0 * (k as f64 + 0.5) / SECOND as f64).sin();
            }
            let heard = changes(&mut leveller(), &sound);
            let deepest = heard[2_900..].iter().copied().fold(9.0, f64::min);
            assert!((least..least + 2.0).contains(&deepest), "{high}: {deepest}");
            for change in &heard[3_100..] {
                near(*change, 10.0, 1.0);
            }
        }
    }

    #[test]
    fn an_entry_of_drums_is_caught_in_part() {
        let mut sound = tone(-30.0, 30.0);
        for _ in 0..20 {
            sound.extend(tone(-3.0, 0.05));
            sound.extend(tone(-60.0, 0.45));
        }
        let heard = changes(&mut leveller(), &sound);
        // -3 in an eighth of the 400 ms are -12: 10 over the target are let
        // through, and it goes from +10 to +2. Then it learns.
        near(heard[3_010], 2.0, 0.5);
        near(heard[3_900], -8.0, 1.5);
    }

    #[test]
    fn a_hit_that_rings_is_forgotten_after_it() {
        let mut sound = tone(-30.0, 40.0);
        for (k, x) in sound.iter_mut().skip(30 * SECOND).take(SECOND).enumerate() {
            let t = k as f64 / SECOND as f64;
            *x += (-t / 0.1).exp() * (TAU * 1_000.0 * t).sin();
        }
        let heard = changes(&mut leveller(), &sound);
        for change in &heard[3_100..] {
            // All but a rest of one dB.
            near(*change, 10.0, 1.5);
        }
    }

    #[test]
    fn hits_that_come_again_are_the_programme() {
        for (every, right) in [(0.25, -0.4), (0.5, -1.1), (1.0, -3.4)] {
            // The same mean as a tone at the target, in hits of 40 ms.
            let hit = tone(-20.0 + 10.0 * (every / 0.04_f64).log10(), 0.04);
            let mut one = hit;
            one.resize((every * SECOND as f64) as usize, 0.0);
            let sound = one.repeat((40.0 / every) as usize);
            let heard = changes(&mut leveller(), &sound);
            for change in &heard[2_000..3_900] {
                // 400 ms with one hit in them are louder than the mean.
                near(*change, right, 0.6);
            }
        }
    }

    #[test]
    fn the_room_before_the_first_word_does_not_come_up_at_once() {
        for room in [-49.0, -45.0] {
            let heard = changes(&mut leveller(), &tone(room, 30.0));
            assert_eq!(heard[1_000], 0.0);
            near(heard[2_900], 10.0, 0.1);
        }
        // A soft programme is not made to wait.
        let heard = changes(&mut leveller(), &tone(-35.0, 30.0));
        assert!(heard[500] > 7.0, "{}", heard[500]);
    }

    #[test]
    fn a_room_that_is_heard_long_comes_up_after_fifteen_seconds() {
        let mut sound = tone(-20.0, 30.0);
        sound.extend(tone(-45.0, 40.0));
        let heard = changes(&mut leveller(), &sound);
        near(heard[4_400], 0.0, 0.8);
        near(heard[6_900], 10.0, 0.1);
    }

    #[test]
    fn a_loud_beginning_is_caught() {
        for rate in [44_100, 48_000, 96_000] {
            let mut leveller = Leveller::new(&TO_20, rate).unwrap();
            let step = rate as usize / 100;
            assert_eq!(leveller.latency(), step * 50);
            let high = gain(-3.0 + 0.691 - 0.65);
            let mut left: Vec<f64> = (0..step * 51)
                .map(|k| high * (TAU * 1_000.0 * k as f64 / f64::from(rate)).sin())
                .collect();
            let mut right = left.clone();
            leveller.process([&mut left, &mut right], [&[], &[]]);
            // -3 is 13 over what is let through.
            near(leveller.change_db(), -13.0, 0.7);
        }
    }

    #[test]
    fn it_is_down_before_a_loud_entry() {
        let mut sound = tone(-30.0, 60.0);
        sound.extend(tone(-12.0, 15.0));
        let heard = changes(&mut leveller(), &sound);
        near(heard[5_900], 10.0, 0.1);
        near(heard[5_949], 10.0, 0.1);
        // At the entry the sound is 4 LU over the target: -16 from -12.
        near(heard[6_000], -4.0, 0.7);
        near(heard[6_020], -4.0, 0.2);
        // On the way there it goes in small steps, and never back up.
        for pair in heard[5_900..6_020].windows(2) {
            assert!((-0.01..1.5).contains(&(pair[0] - pair[1])), "{pair:?}");
        }
        // Then the programme is learned and the rest of the way is gone.
        near(heard[7_400], -8.0, 0.2);
    }

    #[test]
    fn a_word_that_stands_out_a_little_changes_little() {
        let mut sound = tone(-20.0, 30.0);
        sound.extend(tone(-17.0, 0.5));
        sound.extend(tone(-20.0, 5.0));
        let heard = changes(&mut leveller(), &sound);
        for change in &heard[2_900..3_400] {
            // Less than a third of what it stands out by.
            assert!(change.abs() < 1.0, "{change}");
        }
    }

    #[test]
    fn in_a_pause_it_stays_where_it_is() {
        for pause in [-51.5, -90.0] {
            let mut sound = tone(-26.0, 60.0);
            sound.extend(tone(pause, 60.0));
            let heard = changes(&mut leveller(), &sound);
            near(heard[11_900], heard[6_100], 1e-9);
            near(heard[11_900], 6.0, 1.0);
        }
        // What is a little louder is no pause.
        let mut sound = tone(-26.0, 60.0);
        sound.extend(tone(-48.5, 60.0));
        let heard = changes(&mut leveller(), &sound);
        near(heard[11_900], 10.0, 0.01);
    }

    #[test]
    fn set_anew_or_switched_off_it_glides() {
        let mut leveller = leveller();
        let before = changes(&mut leveller, &tone(-26.0, 60.0));
        let louder = LevellerSettings {
            target_lufs: -18.0,
            most_db: 9.0,
        };
        leveller.set(&louder, true).unwrap();
        let up = changes(&mut leveller, &tone(-26.0, 5.0));
        leveller.set(&louder, false).unwrap();
        let off = changes(&mut leveller, &tone(-26.0, 5.0));
        near(before[5_900], 6.0, 0.15);
        near(up[400], 8.0, 0.2);
        assert_eq!(off[400], 0.0);
        for pair in up.windows(2).chain(off.windows(2)) {
            assert!((pair[1] - pair[0]).abs() < 0.6, "{pair:?}");
        }
    }

    #[test]
    fn a_setting_out_of_range_changes_nothing() {
        let mut leveller = leveller();
        for (target_lufs, most_db) in [(0.1, 3.0), (-40.1, 3.0), (-20.0, -0.1), (-20.0, 20.1)] {
            let wrong = LevellerSettings {
                target_lufs,
                most_db,
            };
            assert!(Leveller::new(&wrong, RATE).is_err());
            assert!(leveller.set(&wrong, false).is_err());
        }
        near(changes(&mut leveller, &tone(-26.0, 60.0))[5_900], 6.0, 0.15);
    }

    #[test]
    fn a_restart_forgets_the_sound_and_not_the_programme() {
        let mut leveller = leveller();
        changes(&mut leveller, &tone(-26.0, 60.0));
        let mut left = tone(-12.0, 0.45);
        let mut right = left.clone();
        leveller.process([&mut left, &mut right], [&[], &[]]);
        leveller.restart();
        let mut left = vec![0.0; SECOND / 2];
        let mut right = left.clone();
        leveller.process([&mut left, &mut right], [&[], &[]]);
        assert!(left.iter().all(|x| *x == 0.0));
        near(leveller.change_db(), 6.0, 1.5);
        // And it begins a step anew.
        assert_eq!(leveller.left, leveller.step);
        leveller.process([&mut [0.0], &mut [0.0]], [&[], &[]]);
        leveller.restart();
        assert_eq!(leveller.left, leveller.step);
    }

    #[test]
    fn the_size_of_the_blocks_makes_no_difference() {
        let mut sound = tone(-28.0, 5.0);
        sound.extend(tone(-10.0, 5.0));
        let run = |block: usize| {
            let (mut left, mut right) = (sound.clone(), sound.clone());
            let mut leveller = leveller();
            for (l, r) in left.chunks_mut(block).zip(right.chunks_mut(block)) {
                leveller.process([l, r], [&[], &[]]);
            }
            left
        };
        let whole = run(sound.len());
        for block in [1, 77, 1_024] {
            assert_eq!(run(block), whole);
        }
    }
}
