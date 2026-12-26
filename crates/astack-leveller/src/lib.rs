//! Brings speech, a soft song and a full band to one loudness.
//!
//! It hears the sound half a second before it is heard, so it goes down before
//! a loud entry and not in it. Inside a passage it hardly moves, and in a pause
//! it stays where it is, so the room does not come up. Broken samples belong
//! into [`astack_core::sanitize`] before they come here.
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
/// Under this loudness there is a pause, in LUFS.
const PAUSE: f64 = -50.0;
/// Sound so many LU under the programme may be a tail or a prayer. It is
/// believed, but slowly.
const SOFT: f64 = 10.0;
/// How long the programme takes to go about two thirds of the way to the
/// loudness of the last three seconds, in seconds: up, down, and far down.
const LOUDER: f64 = 2.0;
const SOFTER: f64 = 4.0;
const MUCH_SOFTER: f64 = 12.0;
/// So many LU over the target are part of every programme.
const LIVELY: f64 = 4.0;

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
    /// The last loudnesses of 400 ms, in LUFS, from the one around what is
    /// heard now to the newest.
    louds: [f64; AROUND + 1],
    /// The loudness of the programme, in LUFS. At first it is taken to be right.
    programme: f64,
    /// The last decisions, in dB.
    decided: [f64; SPREAD],
    gain: Ramp,
}

impl Leveller {
    /// For sound at `rate`.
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
            louds: [f64::NEG_INFINITY; AROUND + 1],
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
        push(
            &mut self.louds,
            self.window.momentary().unwrap_or(f64::NEG_INFINITY),
        );
        let [now, ..] = self.louds;
        let coming = self.louds.into_iter().fold(f64::NEG_INFINITY, f64::max);

        if let (false, Some(loud)) = (is_pause(now), self.window.short_term()) {
            let louder = loud - self.programme;
            let steps = learns_in(louder) * f64::from(STEPS);
            self.programme += louder * (1.0 - (-1.0 / steps).exp());
        }
        let LevellerSettings {
            target_lufs,
            most_db,
        } = self.settings;
        let slow = (target_lufs - self.programme).clamp(-most_db, most_db);
        let quick = (coming + slow - target_lufs - LIVELY).max(0.0);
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

fn is_pause(loud: f64) -> bool {
    loud <= PAUSE
}

/// In how many seconds the programme goes two thirds of the way to a loudness
/// that is `louder` LU over it.
fn learns_in(louder: f64) -> f64 {
    if louder > 0.0 {
        LOUDER
    } else if louder > -SOFT {
        SOFTER
    } else {
        MUCH_SOFTER
    }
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
    fn the_sound_waits_half_a_second_and_is_the_same_at_the_target() {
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

    /// The seconds from the change of loudness until about a third is left.
    fn time(from: f64, to: f64) -> f64 {
        let mut sound = tone(from, 60.0);
        sound.extend(tone(to, 60.0));
        let heard = changes(&mut leveller(), &sound);
        let left = |at: usize| heard[at] - heard[11_900];
        // From three seconds on the last three seconds are all new.
        let start = 6_300;
        let share = left(start) / 1.0_f64.exp();
        let end = (start..12_000).find(|at| left(*at).abs() < share.abs());
        (end.unwrap() - start) as f64 / 100.0
    }

    #[test]
    fn its_bounds_are_where_it_says() {
        assert!(is_pause(-50.0) && !is_pause(-49.99) && is_pause(f64::NEG_INFINITY));
        for (louder, seconds) in [(0.1, 2.0), (0.0, 4.0), (-9.9, 4.0), (-10.0, 12.0)] {
            assert_eq!(learns_in(louder), seconds, "{louder}");
        }
    }

    #[test]
    fn it_learns_what_is_louder_faster_than_what_is_softer() {
        near(time(-22.0, -19.0), 2.0, 0.1);
        near(time(-19.0, -22.0), 4.0, 0.1);
        // Much softer at first, and slower until it is not any more.
        near(time(-15.0, -28.0), 4.3, 0.1);
    }

    #[test]
    fn what_is_much_softer_is_believed_slowly() {
        let mut sound = tone(-15.0, 60.0);
        sound.extend(tone(-33.0, 6.0));
        let heard = changes(&mut leveller(), &sound);
        // 18 dB are missing. The last three seconds are soft only bit by bit, so
        // after five a good quarter is found; at the other speed it were ten.
        near(heard[6_500] - heard[5_900], 5.1, 0.3);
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
            assert!(change.abs() < 0.6, "{change}");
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
