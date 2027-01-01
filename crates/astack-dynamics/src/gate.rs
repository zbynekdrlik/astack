//! A gate: it lowers what is quiet, or, turned round, what is there while
//! something else is loud.
//!
//! The settings mean what they mean on Ableton Live's gate, so that today's
//! values can be entered as they are. Live's manual does not say what the gate
//! goes by and how it moves; smixer measured both beside Live 12 on 26.12.2026
//! (tones, square waves, pulses, bursts and speech, astack#13), and this follows
//! what it found:
//!
//! - It goes by the root of a smoothed power, of the louder side in each frame,
//!   that rises in 3 ms and falls in 11 ms. A lasting level counts as it is, a
//!   tone of 1 kHz as 1.5 dB under its peak, and a pulse of one frame some 25 dB
//!   under its peak (at 96 kHz).
//! - The gain moves by one pole in the gain itself, not in decibels.

use astack_core::ramp::Ramp;
use astack_core::setting::{check, gain};
use astack_core::{Adjust, Ahead, Insert, SettingError};
use serde::{Deserialize, Serialize};

use crate::dynamics::{Pole, Share, frames, glide};

/// How fast the power it goes by rises and falls: Live's, and no settings there.
const RISES_MS: f64 = 3.0;
const FALLS_MS: f64 = 11.0;
/// The power is there when less than half of one part in so many is left, some
/// -200 dB. Silence would leave it for ever in numbers so small that a processor
/// is many times slower with them.
const FINEST_POWER: f64 = 1e20;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GateSettings {
    /// The gate opens at this level, in dB of full scale.
    pub threshold_db: f64,
    /// It closes this much under the threshold.
    #[serde(default)]
    pub return_db: f64,
    /// How fast it opens.
    pub attack_ms: f64,
    /// How long the level has to stay low before it counts as low.
    pub hold_ms: f64,
    /// How fast it closes.
    pub release_ms: f64,
    /// What the closed gate does to the sound, in dB.
    pub floor_db: f64,
    #[serde(default)]
    pub look_ahead_ms: f64,
    /// Turned round: open while the level is low, closed while it is high.
    #[serde(default)]
    pub flip: bool,
    /// Whether it goes by the key instead of its own sound.
    #[serde(default)]
    pub keyed: bool,
}

impl GateSettings {
    /// # Errors
    ///
    /// Fails for the first setting out of its range.
    pub fn check(&self) -> Result<(), SettingError> {
        check(&[
            ("a threshold (dB) of", self.threshold_db, -100.0, 6.0),
            ("a return (dB) of", self.return_db, 0.0, 24.0),
            ("an attack (ms) of", self.attack_ms, 0.01, 1000.0),
            ("a hold (ms) of", self.hold_ms, 0.0, 1000.0),
            ("a release (ms) of", self.release_ms, 0.01, 1000.0),
            ("a floor (dB) of", self.floor_db, -120.0, 0.0),
            ("a look-ahead (ms) of", self.look_ahead_ms, 0.0, 20.0),
        ])
    }
}

/// The power of a level.
fn power(db: f64) -> f64 {
    gain(2.0 * db)
}

/// A gate; one gain for both sides.
pub struct Gate {
    rate: u32,
    keyed: bool,
    flip: bool,
    /// The power it goes by, and those at which it opens and closes.
    power: Pole,
    opens_at: f64,
    closes_at: f64,
    floor: Ramp,
    share: Share,
    hold: usize,
    /// Whether the level counts as high, and for how many more frames it does
    /// so without being high.
    high: bool,
    held: usize,
    lowers: Pole,
    ahead: Ahead,
}

impl Gate {
    /// A gate for sound at `rate`; it starts as if it had been quiet.
    ///
    /// # Errors
    ///
    /// Fails when a setting is out of range.
    pub fn new(settings: &GateSettings, rate: u32) -> Result<Self, SettingError> {
        settings.check()?;
        let rest = if settings.flip {
            1.0
        } else {
            gain(settings.floor_db)
        };
        Ok(Self {
            rate,
            keyed: settings.keyed,
            flip: settings.flip,
            power: Pole::new(RISES_MS, FALLS_MS, rate, 0.0, FINEST_POWER),
            opens_at: power(settings.threshold_db),
            closes_at: power(settings.threshold_db - settings.return_db),
            floor: glide(gain(settings.floor_db), rate),
            share: Share::new(true, rate),
            hold: frames(settings.hold_ms, rate),
            high: false,
            held: 0,
            lowers: Pole::new(settings.attack_ms, settings.release_ms, rate, rest, 1e9),
            ahead: Ahead::new(frames(settings.look_ahead_ms, rate)),
        })
    }

    /// Works by `settings` from now on, or not at all. The look-ahead stays
    /// what it was, and so does what the gate goes by.
    ///
    /// # Errors
    ///
    /// Fails when a setting is out of range; nothing changes then.
    pub fn set(&mut self, settings: &GateSettings, on: bool) -> Result<(), SettingError> {
        settings.check()?;
        self.opens_at = power(settings.threshold_db);
        self.closes_at = power(settings.threshold_db - settings.return_db);
        self.floor.set(gain(settings.floor_db));
        self.hold = frames(settings.hold_ms, self.rate);
        self.held = self.held.min(self.hold);
        self.share.set(on);
        self.lowers
            .set_speeds(settings.attack_ms, settings.release_ms, self.rate);
        Ok(())
    }

    /// The lowest gain it gave to the sound since the last call; one when it
    /// lowered nothing.
    pub fn take_lowest(&mut self) -> f64 {
        self.share.take_lowest()
    }

    /// Whether the level counts as high after a frame with the peak `peak`.
    fn is_high(&mut self, peak: f64) -> bool {
        let now = peak * peak;
        // A broken frame is left out: an infinite one would stay for ever.
        let power = if now.is_finite() {
            self.power.towards(now)
        } else {
            self.power.at()
        };
        if power >= self.opens_at || (self.high && power >= self.closes_at) {
            self.high = true;
            self.held = self.hold;
        } else if self.held > 0 {
            self.held -= 1;
        } else {
            self.high = false;
        }
        self.high
    }
}

impl Insert for Gate {
    fn latency(&self) -> usize {
        self.ahead.frames()
    }

    fn process(&mut self, sound: [&mut [f64]; 2], key: [&[f64]; 2]) {
        let [left, right] = sound;
        let [key_left, key_right] = key;
        let key = key_left
            .iter()
            .zip(key_right)
            .map(|(l, r)| l.abs().max(r.abs()));
        // Without a key a keyed gate hears silence.
        let mut key = key.chain(core::iter::repeat(0.0));
        for (l, r) in left.iter_mut().zip(right) {
            let key = key.next().unwrap_or(0.0);
            let peak = if self.keyed {
                key
            } else {
                l.abs().max(r.abs())
            };
            let open = self.is_high(peak) != self.flip;
            let floor = self.floor.tick();
            let lowers = self.lowers.towards(if open { 1.0 } else { floor });
            let gain = self.share.of(lowers, 1.0);
            let (out_l, out_r) = self.ahead.next((*l, *r));
            *l = out_l * gain;
            *r = out_r * gain;
        }
    }

    fn restart(&mut self) {
        self.ahead.clear();
    }
}

impl Adjust for Gate {
    type Settings = GateSettings;

    fn check(settings: &GateSettings) -> Result<(), SettingError> {
        settings.check()
    }

    fn adjust(&mut self, settings: &GateSettings, on: bool) {
        // They were checked, so it takes them.
        let _ = self.set(settings, on);
    }

    fn take_lowest(&mut self) -> f64 {
        Self::take_lowest(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: u32 = 96_000;
    /// Frames in a millisecond.
    const MS: usize = 96;

    fn settings() -> GateSettings {
        GateSettings {
            threshold_db: -40.0,
            return_db: 6.0,
            attack_ms: 2.0,
            hold_ms: 50.0,
            release_ms: 20.0,
            floor_db: -10.0,
            look_ahead_ms: 0.0,
            flip: false,
            keyed: false,
        }
    }

    fn db(gain: f64) -> f64 {
        20.0 * gain.log10()
    }

    /// The gain the gate gives to sound of the level `level`, frame by frame.
    fn gains(gate: &mut Gate, level: f64, frames: usize) -> Vec<f64> {
        let (mut left, mut right) = (vec![level; frames], vec![-level / 2.0; frames]);
        gate.process([&mut left, &mut right], [&[], &[]]);
        for (l, r) in left.iter().zip(&right) {
            assert!((l + 2.0 * r).abs() < 1e-15, "one gain for both sides");
        }
        left.iter().map(|x| x / level).collect()
    }

    /// The gain in the middle of a way from `from` to `to`, one time after its
    /// beginning.
    fn on_the_way(from: f64, to: f64) -> f64 {
        to + (from - to) * (-1.0_f64).exp()
    }

    /// After how many frames a power that goes from `from` to `to` in `ms` is
    /// at `at`.
    fn frames_until(from: f64, to: f64, at: f64, ms: usize) -> usize {
        (((from - to) / (at - to)).ln() * (ms * MS) as f64).ceil() as usize
    }

    #[test]
    fn it_opens_in_its_attack_holds_and_closes_in_its_release() {
        let mut gate = Gate::new(&settings(), RATE).unwrap();
        let floor = gain(-10.0);
        // Quiet: closed from the start.
        assert!(
            gains(&mut gate, 0.009, 1_000)
                .iter()
                .all(|g| (g - floor).abs() < 1e-12)
        );
        let open = gains(&mut gate, 0.5, 100 * MS);
        assert!((open[2 * MS - 1] - on_the_way(floor, 1.0)).abs() < 1e-9);
        assert_eq!(open.last(), Some(&1.0));
        // A little under the threshold it stays open for good.
        assert!(gains(&mut gate, 0.0052, 200 * MS).iter().all(|g| *g == 1.0));
        // Under the return it stays open for the hold and closes then.
        let (from, to) = (0.0052_f64.powi(2), 0.0049_f64.powi(2));
        let low = frames_until(from, to, gain(-46.0).powi(2), 11);
        let close = gains(&mut gate, 0.0049, 400 * MS);
        let begins = close.iter().position(|g| *g < 1.0).unwrap();
        assert!(begins.abs_diff(low - 1 + 50 * MS) <= 1, "{begins}, {low}");
        let part = close[begins + 20 * MS - 1];
        assert!((part - on_the_way(1.0, floor)).abs() < 1e-9);
        assert!((close[400 * MS - 1] - floor).abs() < 1e-6);
        // From there the threshold counts again, not the return.
        assert!(
            gains(&mut gate, 0.0099, 100 * MS)
                .iter()
                .all(|g| (g - floor).abs() < 1e-6)
        );
    }

    #[test]
    fn the_level_of_the_threshold_opens_and_that_of_the_return_holds() {
        let settings = GateSettings {
            hold_ms: 0.0,
            ..settings()
        };
        let mut gate = Gate::new(&settings, RATE).unwrap();
        let mut last = |db| *gains(&mut gate, gain(db), 200 * MS).last().unwrap();
        assert!(last(-40.01) < 0.32);
        assert_eq!(last(-39.99), 1.0);
        assert_eq!(last(-45.99), 1.0);
        assert!(last(-46.01) < 1.0);
    }

    #[test]
    fn the_level_it_goes_by_rises_in_three_milliseconds() {
        let mut gate = Gate::new(&settings(), RATE).unwrap();
        // Twice the threshold: four times its power.
        let wanted = frames_until(0.0, 4.0, 1.0, 3);
        let heard = gains(&mut gate, 0.02, 10 * MS);
        let closed = heard.iter().filter(|g| db(**g) < -9.9999).count();
        assert!(closed.abs_diff(wanted - 1) <= 1, "{closed}, {wanted}");
    }

    #[test]
    fn a_tone_opens_it_when_its_peak_is_1_5_db_over_the_threshold() {
        let opens = |over_db: f64| {
            let mut gate = Gate::new(&settings(), RATE).unwrap();
            let step = core::f64::consts::TAU * 1_000.0 / f64::from(RATE);
            let mut left: Vec<f64> = (0..500 * MS)
                .map(|k| gain(over_db - 40.0) * (step * k as f64).sin())
                .collect();
            let mut right = vec![0.0; left.len()];
            gate.process([&mut left, &mut right], [&[], &[]]);
            gate.take_lowest();
            gate.process([&mut [0.0], &mut [0.0]], [&[], &[]]);
            gate.take_lowest() > 0.99
        };
        assert!(!opens(1.50) && opens(1.57));
    }

    #[test]
    fn short_pulses_do_not_open_it() {
        let settings = GateSettings {
            threshold_db: -20.0,
            ..settings()
        };
        let mut gate = Gate::new(&settings, RATE).unwrap();
        // One loud frame, a hundred times a second, 20 dB over the threshold.
        let mut left: Vec<f64> = (0..1_000 * MS)
            .map(|k| if k % (10 * MS) == 0 { 1.0 } else { 0.001 })
            .collect();
        let sound = left.clone();
        let mut right = vec![0.0; left.len()];
        gate.process([&mut left, &mut right], [&[], &[]]);
        for (out, x) in left.iter().zip(&sound) {
            assert!((out - x * gain(-10.0)).abs() < 1e-9);
        }
    }

    #[test]
    fn the_louder_side_counts() {
        for loud_left in [true, false] {
            let mut gate = Gate::new(&settings(), RATE).unwrap();
            let (mut loud, mut quiet) = (vec![0.0101; 100 * MS], vec![0.001; 100 * MS]);
            if loud_left {
                gate.process([&mut loud, &mut quiet], [&[], &[]]);
            } else {
                gate.process([&mut quiet, &mut loud], [&[], &[]]);
            }
            assert_eq!(loud.last(), Some(&0.0101));
        }
    }

    #[test]
    fn a_broken_frame_is_left_out() {
        for broken in [f64::INFINITY, f64::NEG_INFINITY, f64::NAN, 1e200] {
            let mut gate = Gate::new(&settings(), RATE).unwrap();
            let floor = gain(-10.0);
            gate.process([&mut [broken], &mut [broken]], [&[], &[]]);
            let after = gains(&mut gate, 0.001, MS);
            assert!(after.iter().all(|g| (g - floor).abs() < 1e-9), "{broken}");
            // An open one goes on as if nothing had been there.
            assert_eq!(gains(&mut gate, 0.5, 100 * MS).last(), Some(&1.0));
            gate.process([&mut [broken], &mut [broken]], [&[], &[]]);
            let after = gains(&mut gate, 0.001, 600 * MS);
            assert!(after[0] == 1.0 && (after[600 * MS - 1] - floor).abs() < 1e-9);
        }
    }

    #[test]
    fn silence_ends_as_nothing() {
        // A number that never gets to nothing costs a processor many times more.
        let mut gate = Gate::new(&settings(), RATE).unwrap();
        gains(&mut gate, 1.0, 100 * MS);
        gate.process(
            [&mut vec![0.0; 600 * MS], &mut vec![0.0; 600 * MS]],
            [&[], &[]],
        );
        assert_eq!(gate.power.at(), 0.0);
        // What the lowest settings open at is far over that.
        assert!(gain(-124.0).powi(2) > 1e6 / FINEST_POWER);
    }

    #[test]
    fn a_short_loud_part_begins_the_hold_anew() {
        let mut gate = Gate::new(&settings(), RATE).unwrap();
        gains(&mut gate, 0.5, 1);
        // One such frame counts as high for 39 ms, and then comes the hold.
        gains(&mut gate, 0.001, 20 * MS);
        gains(&mut gate, 0.5, 1);
        for _ in 0..5 {
            assert!(gains(&mut gate, 0.001, 85 * MS).iter().all(|g| *g > 0.999));
            gains(&mut gate, 0.5, 1);
        }
        assert!(gains(&mut gate, 0.001, 95 * MS).last() < Some(&0.95));
    }

    #[test]
    fn turned_round_it_ducks_while_the_key_is_loud() {
        let settings = GateSettings {
            flip: true,
            keyed: true,
            attack_ms: 100.0,
            hold_ms: 200.0,
            ..settings()
        };
        let mut gate = Gate::new(&settings, RATE).unwrap();
        let mut run = |key: f64, frames: usize| {
            let (mut left, mut right) = (vec![0.5; frames], vec![0.5; frames]);
            let keys = (vec![0.0; frames], vec![key; frames]);
            gate.process([&mut left, &mut right], [&keys.0, &keys.1]);
            left.iter().map(|x| x / 0.5).collect::<Vec<_>>()
        };
        let floor = gain(-10.0);
        assert!(
            run(0.0, 1_000).iter().all(|g| *g == 1.0),
            "its own sound does not count"
        );
        let duck = run(-0.02, 400 * MS);
        let begins = duck.iter().position(|g| *g < 1.0).unwrap();
        let wanted = frames_until(0.0, 4.0, 1.0, 3);
        assert!(begins.abs_diff(wanted - 1) <= 1, "{begins}");
        let part = duck[begins + 20 * MS - 1];
        assert!((part - on_the_way(1.0, floor)).abs() < 1e-9);
        assert!((duck[400 * MS - 1] - floor).abs() < 1e-6);
        let back = run(0.0, 3_000 * MS);
        let low = frames_until(4.0, 0.0, gain(-6.0).powi(2), 11);
        let begins = back.iter().position(|g| g - floor > 1e-5).unwrap();
        assert!(begins.abs_diff(low + 200 * MS) <= 2, "{begins}, {low}");
        let part = back[low - 1 + 300 * MS - 1];
        assert!((part - on_the_way(floor, 1.0)).abs() < 1e-3);
        assert_eq!(back.last(), Some(&1.0));
    }

    #[test]
    fn a_keyed_gate_without_a_key_hears_silence() {
        let keyed = GateSettings {
            keyed: true,
            ..settings()
        };
        let mut gate = Gate::new(&keyed, RATE).unwrap();
        assert!(
            gains(&mut gate, 0.5, 1_000)
                .iter()
                .all(|g| (db(*g) + 10.0).abs() < 1e-9)
        );
    }

    #[test]
    fn the_look_ahead_is_its_delay_and_opens_before_the_sound() {
        let settings = GateSettings {
            look_ahead_ms: 1.5,
            attack_ms: 0.1,
            ..settings()
        };
        let mut gate = Gate::new(&settings, RATE).unwrap();
        assert_eq!(gate.latency(), 144);
        let mut left = vec![0.0; 1_000];
        left[300..].fill(0.5);
        let mut right = left.clone();
        gate.process([&mut left, &mut right], [&[], &[]]);
        assert_eq!(left[443], 0.0);
        assert!((left[444] - 0.5).abs() < 1e-6, "{}", left[444]);
        // What waited is forgotten when it starts again.
        gate.restart();
        gate.process([&mut left, &mut right], [&[], &[]]);
        assert!(left[..144].iter().chain(&right[..144]).all(|x| *x == 0.0));
        assert!(left[144..].iter().any(|x| *x != 0.0));
    }

    #[test]
    fn the_size_of_the_blocks_makes_no_difference() {
        let sound: Vec<f64> = (0..40_000)
            .map(|k: u32| {
                f64::from(k).sin()
                    * if (k / 9_000).is_multiple_of(2) {
                        0.5
                    } else {
                        0.001
                    }
            })
            .collect();
        let run = |block: usize| {
            let mut gate = Gate::new(&settings(), RATE).unwrap();
            let (mut left, mut right) = (sound.clone(), sound.clone());
            for (l, r) in left.chunks_mut(block).zip(right.chunks_mut(block)) {
                gate.process([l, r], [&[], &[]]);
            }
            (left, right)
        };
        let whole = run(40_000);
        assert!(run(1) == whole && run(128) == whole && run(333) == whole);
    }

    #[test]
    fn settings_out_of_range_are_refused() {
        assert_eq!(settings().check(), Ok(()));
        type Change = fn(&mut GateSettings);
        let changes: [(Change, &str); 7] = [
            (|s| s.threshold_db = 6.5, "a threshold (dB) of 6.5"),
            (|s| s.return_db = -1.0, "a return (dB) of -1"),
            (|s| s.attack_ms = 0.0, "an attack (ms) of 0"),
            (|s| s.hold_ms = -1.0, "a hold (ms) of -1"),
            (|s| s.release_ms = 0.0, "a release (ms) of 0"),
            (|s| s.floor_db = 1.0, "a floor (dB) of 1"),
            (|s| s.look_ahead_ms = 21.0, "a look-ahead (ms) of 21"),
        ];
        for (change, said) in changes {
            let mut wrong = settings();
            change(&mut wrong);
            let error = Gate::new(&wrong, RATE).err().unwrap().to_string();
            assert!(error.starts_with(said), "{error}");
        }
    }

    #[test]
    fn set_anew_it_opens_and_closes_at_the_new_levels() {
        let mut gate = Gate::new(&settings(), RATE).unwrap();
        let settings = GateSettings {
            threshold_db: -20.0,
            hold_ms: 0.0,
            ..settings()
        };
        gate.set(&settings, true).unwrap();
        let mut last = |level| *gains(&mut gate, level, 300 * MS).last().unwrap();
        assert!(db(last(0.099)) < -9.9);
        assert_eq!(last(0.101), 1.0);
        assert_eq!(last(0.0502), 1.0);
        assert!(db(last(0.0500)) < -9.9);
    }
}
