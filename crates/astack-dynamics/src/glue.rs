//! A compressor that holds a sum together, as Ableton Live's Glue Compressor.
//!
//! It is a circuit and no formula. The level is taken behind the compression:
//! what comes out is rectified and charges a capacitor through a diode and a
//! resistor, and its voltage is how many dB the sound is lowered by. So the
//! attack is the faster the further a sound is over the threshold, and the
//! automatic release, two capacitors in a row, gives a short peak back soon and
//! a loud passage slowly. The numbers were measured on renders of Live 12 at
//! 96 kHz; `goldens/README.md` says how near it is. At 48 kHz few samples make
//! a wave of the treble, and a level that is taken of them misses its peaks: a
//! tone of 8 kHz comes out up to 0.6 dB off, one of 1 kHz as at 96 kHz.
//!
//! What was not measured cannot be set: the ratio is 4 to 1, and there are two
//! attacks and two releases.

use core::f64::consts::{LN_10, PI};

use astack_core::ramp::Ramp;
use astack_core::setting::{check, gain};
use astack_core::{Adjust, Insert, SettingError};
use serde::{Deserialize, Serialize};

use crate::dynamics::{Share, flush, glide, sane};

/// How many dB the rectifier pulls for each threshold of level.
const PULL: f64 = 16.6987;
/// The part of the threshold at which it begins to.
const ONSET: f64 = 0.923_98;
/// The diodes: the voltage (dB) over them for a current e times as high, and the
/// current (dB in a millisecond) that leaks.
const DIODE: f64 = 0.157_395;
const LEAK: f64 = 2.358e-4;
/// The resistor of each side, in milliseconds as all of them: how long it would
/// take through it if it stayed as fast as it begins.
const SIDE_MS: f64 = 1.896;
/// The level is taken behind a high-pass, and the gain follows a low-pass.
const HIGH_PASS_HZ: f64 = 2.4917;
const LOW_PASS_HZ: f64 = 14_175.0;
/// The soft clip: the most that comes out, and how far under it the bend
/// begins. It ends as far over it.
const MOST_DB: f64 = -0.5;
const BEND: f64 = 0.15;
/// How often the circuit is solved for a frame at most, and the diode in each.
/// Three are enough for music; the others are for a sound far over full scale.
const ROUNDS: usize = 40;
const DIODE_ROUNDS: usize = 6;
/// It is solved when the charge moves the gain by less than so many dB.
const NEAR_DB: f64 = 1e-7;
/// A decibel as the power of e that a gain is.
const DB: f64 = LN_10 / 20.0;

/// The attacks, by what Live calls them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum GlueAttack {
    #[serde(rename = "1 ms")]
    Ms1,
    #[serde(rename = "30 ms")]
    Ms30,
}

/// The releases, by what Live calls them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum GlueRelease {
    #[serde(rename = "0.6 s")]
    Ms600,
    #[serde(rename = "auto")]
    Auto,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GlueSettings {
    /// The level that comes out above which it works, in dB of full scale.
    pub threshold_db: f64,
    pub attack: GlueAttack,
    pub release: GlueRelease,
    /// What the level is changed by behind it, in dB (Live's makeup).
    #[serde(default)]
    pub gain_db: f64,
    /// Nothing comes out over -0.5 dB; it bends from -2 dB on.
    #[serde(default)]
    pub soft_clip: bool,
}

impl GlueSettings {
    /// # Errors
    ///
    /// Fails for the first setting out of its range.
    pub fn check(&self) -> Result<(), SettingError> {
        check(&[
            ("a threshold (dB) of", self.threshold_db, -40.0, 0.0),
            ("a gain (dB) of", self.gain_db, -36.0, 36.0),
        ])
    }
}

/// What stands between the level and a capacitor, and what empties it.
#[derive(Clone, Copy)]
struct Speeds {
    /// The resistor both sides share.
    attack_ms: f64,
    /// Each capacitor's time, and how much of the charge it takes.
    cells: [(f64, f64); 2],
}

impl Speeds {
    fn of(attack: GlueAttack, release: GlueRelease) -> Self {
        Self {
            attack_ms: match attack {
                GlueAttack::Ms1 => 3.809,
                GlueAttack::Ms30 => 142.413,
            },
            cells: match release {
                // The second one only gives back what it holds.
                GlueRelease::Ms600 => [(225.027, 1.0), (225.027, 0.0)],
                GlueRelease::Auto => [(44.648, 1.0), (5_129.07, 0.077_858)],
            },
        }
    }
}

/// A capacitor: its voltage, and how fast that changes (dB in a millisecond).
#[derive(Clone, Copy, Default)]
struct Cell {
    holds: f64,
    flow: f64,
}

struct Circuit {
    /// A frame in milliseconds.
    frame_ms: f64,
    high_pass: f64,
    low_pass: f64,
    /// What the high-pass of each side holds.
    under: [f64; 2],
    cells: [Cell; 2],
    /// The current through the diode of the louder side.
    current: f64,
    /// What charged the capacitors in the last frame.
    charge: f64,
    /// How many dB the sound is lowered by.
    lowers: f64,
}

/// The current through a diode and a resistor of `ms` that `over` dB push,
/// looked for from `current` on.
fn through_a_diode(mut current: f64, over: f64, ms: f64) -> f64 {
    for _ in 0..DIODE_ROUNDS {
        let miss = current * ms + DIODE * (current / LEAK).ln_1p() - over;
        current = (current - miss / (ms + DIODE / (LEAK + current))).max(0.0);
    }
    current
}

impl Circuit {
    fn new(rate: u32) -> Self {
        let rate = f64::from(rate);
        Self {
            frame_ms: 1_000.0 / rate,
            high_pass: (PI * HIGH_PASS_HZ / rate).tan(),
            low_pass: (PI * LOW_PASS_HZ / rate).tan(),
            under: [0.0; 2],
            cells: [Cell::default(); 2],
            current: 0.0,
            charge: 0.0,
            lowers: 0.0,
        }
    }

    /// The current into capacitors that hold `held` dB, when the two sides pull
    /// with `pulls`, and how much it grows with each dB they pull more.
    fn charge(&mut self, [a, b]: [f64; 2], held: f64, attack_ms: f64) -> (f64, f64) {
        let over = a.max(b) - held;
        self.current = through_a_diode(self.current, over, attack_ms + SIDE_MS);
        // When the quieter side pulls too, each diode has half of it.
        let drop = DIODE * (self.current / 2.0 / LEAK).ln_1p();
        let both = f64::midpoint(a, b) - held - drop;
        let least_ms = attack_ms + SIDE_MS / 2.0;
        (self.current.max(both / least_ms), 1.0 / least_ms)
    }

    /// The gain for the next frame `sound`. `heard` is what the level is taken
    /// of, when so much comes out of the compression.
    ///
    /// The more charges the capacitors, the less comes out and the less charges
    /// them. So one charge fits itself. It is looked for from where it was, in
    /// steps that are never too long upwards: too much charge would come back as
    /// a gain over one.
    fn next(
        &mut self,
        sound: [f64; 2],
        threshold: f64,
        speeds: &Speeds,
        heard: impl Fn(f64) -> f64,
    ) -> f64 {
        let held: f64 = self.cells.iter().map(|cell| cell.holds).sum();
        let (half, p) = (self.frame_ms / 2.0, self.low_pass);
        // What the capacitors hold and the sound is lowered by without a charge,
        // and how much more of both there is for each of it.
        let empty = |ms: f64| 1.0 + half / ms;
        let each = || self.cells.into_iter().zip(speeds.cells);
        let least: f64 = each()
            .map(|(cell, (ms, _))| (cell.holds + half * cell.flow) / empty(ms))
            .sum();
        let more: f64 = each()
            .map(|(_, (ms, takes))| half * takes / empty(ms))
            .sum();
        let least_lowers = (self.lowers * (1.0 - p) + p * (held + least)) / (1.0 + p);
        let more_lowers = more * p / (1.0 + p);

        let mut charge = self.charge;
        let mut over = self.under;
        for _ in 0..ROUNDS {
            let gain = (-(least_lowers + charge * more_lowers) * DB).exp();
            let mut steepest = 0.0_f64;
            for ((over, under), x) in over.iter_mut().zip(self.under).zip(sound) {
                let level = x * gain;
                *over = (heard(level) - under) / (1.0 + self.high_pass);
                steepest = steepest.max(level.abs());
            }
            let pulls = over.map(|x| PULL * (x.abs() / threshold - ONSET));
            let (fits, grows) = self.charge(pulls, least + charge * more, speeds.attack_ms);
            let falls = more + PULL / threshold * steepest * DB * more_lowers;
            let step = (fits - charge) / (1.0 + grows * falls);
            charge = (charge + step).max(0.0);
            if step.abs() * more < NEAR_DB {
                break;
            }
        }
        for (under, over) in self.under.iter_mut().zip(over) {
            *under = flush(*under + 2.0 * self.high_pass * over);
        }
        for (cell, (ms, takes)) in self.cells.iter_mut().zip(speeds.cells) {
            let holds = (cell.holds + half * (cell.flow + charge * takes)) / empty(ms);
            *cell = Cell {
                holds: flush(holds),
                flow: flush(charge * takes - holds / ms),
            };
        }
        self.charge = charge;
        self.lowers = flush(least_lowers + charge * more_lowers);
        (-self.lowers * DB).exp()
    }
}

/// The soft clip.
fn clip(x: f64, most: f64) -> f64 {
    // How far it is through the bend. There it rises ever less: by 1 at its
    // beginning, by 0 at its end.
    let way = ((x.abs() - most) / (2.0 * BEND) + 0.5).clamp(0.0, 1.0);
    let bent = most - BEND + 2.0 * BEND * (way - way.powi(3) + way.powi(4) / 2.0);
    bent.min(x.abs()).copysign(x)
}

/// A compressor for a sum; one gain for both sides, and no delay.
pub struct Glue {
    threshold_db: Ramp,
    /// The threshold as a level, as of now.
    threshold: f64,
    after: Ramp,
    clips: Ramp,
    most: f64,
    speeds: Speeds,
    share: Share,
    circuit: Circuit,
}

impl Glue {
    /// A glue compressor for sound at `rate`, 44.1 kHz or more.
    ///
    /// # Errors
    ///
    /// Fails when a setting is out of range.
    pub fn new(settings: &GlueSettings, rate: u32) -> Result<Self, SettingError> {
        settings.check()?;
        Ok(Self {
            threshold_db: glide(settings.threshold_db, rate),
            threshold: gain(settings.threshold_db),
            after: glide(gain(settings.gain_db), rate),
            clips: glide(f64::from(u8::from(settings.soft_clip)), rate),
            most: gain(MOST_DB),
            speeds: Speeds::of(settings.attack, settings.release),
            share: Share::new(true, rate),
            circuit: Circuit::new(rate),
        })
    }

    /// Works by `settings` from now on, or not at all.
    ///
    /// # Errors
    ///
    /// Fails when a setting is out of range; nothing changes then.
    pub fn set(&mut self, settings: &GlueSettings, on: bool) -> Result<(), SettingError> {
        settings.check()?;
        self.threshold_db.set(settings.threshold_db);
        self.after.set(gain(settings.gain_db));
        self.clips.set(f64::from(u8::from(settings.soft_clip)));
        self.speeds = Speeds::of(settings.attack, settings.release);
        self.share.set(on);
        Ok(())
    }

    /// The lowest gain it gave to the sound since the last call, without what it
    /// changes the level by behind that; one when it lowered nothing.
    pub fn take_lowest(&mut self) -> f64 {
        self.share.take_lowest()
    }
}

impl Insert for Glue {
    fn latency(&self) -> usize {
        0
    }

    fn process(&mut self, sound: [&mut [f64]; 2], _key: [&[f64]; 2]) {
        let [left, right] = sound;
        for (l, r) in left.iter_mut().zip(right) {
            if self.threshold_db.is_moving() {
                self.threshold = gain(self.threshold_db.tick());
            }
            let (after, clips, most) = (self.after.tick(), self.clips.tick(), self.most);
            // What comes out for `x` behind the compression.
            let out = |x: f64| {
                let x = x * after;
                x + (clip(x, most) - x) * clips
            };
            let whole = [sane(*l), sane(*r)];
            let lowers = self
                .circuit
                .next(whole, self.threshold, &self.speeds, |x| out(x) / after);
            let part = self.share.part(lowers);
            for x in [l, r] {
                *x += (out(*x * lowers) - *x) * part;
            }
        }
    }

    fn restart(&mut self) {
        self.circuit.under = [0.0; 2];
    }
}

impl Adjust for Glue {
    type Settings = GlueSettings;

    fn check(settings: &GlueSettings) -> Result<(), SettingError> {
        settings.check()
    }

    fn adjust(&mut self, settings: &GlueSettings, on: bool) {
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

    /// How often the circuit is solved for a frame of a sound at `level`, on
    /// average and at most.
    fn rounds(attack: GlueAttack, level: f64, clips: bool) -> (f64, usize) {
        let speeds = Speeds::of(attack, GlueRelease::Auto);
        let mut circuit = Circuit::new(96_000);
        let (mut all, mut most, frames) = (0, 0, 9_600);
        for k in 0..frames {
            let x = level * (f64::from(k) * 0.7).sin();
            let heard = core::cell::Cell::new(0);
            circuit.next([x, 0.9 * x], if clips { 0.01 } else { 0.1 }, &speeds, |x| {
                heard.set(heard.get() + 1);
                if clips {
                    clip(63.0 * x, 0.94) / 63.0
                } else {
                    x
                }
            });
            // Once for each side.
            let rounds = heard.get() / 2;
            (all, most) = (all + rounds, rounds.max(most));
        }
        (all as f64 / f64::from(frames), most)
    }

    /// The steps lead to the same charge when they are too short, but later.
    #[test]
    fn it_is_solved_in_few_rounds() {
        for (attack, level, clips, wanted, longest) in [
            (GlueAttack::Ms1, 0.05, false, 1.0, 1),
            (GlueAttack::Ms1, 0.5, false, 2.214, 4),
            (GlueAttack::Ms1, 1.0, false, 2.252, 4),
            (GlueAttack::Ms1, 100.0, false, 2.450, 6),
            (GlueAttack::Ms1, 1e6, false, 1.713, 15),
            (GlueAttack::Ms30, 1.0, false, 2.011, 3),
            (GlueAttack::Ms30, 1e6, false, 2.105, 10),
            (GlueAttack::Ms1, 3.0, true, 4.0, 15),
            (GlueAttack::Ms1, 100.0, true, 4.0, 15),
            (GlueAttack::Ms1, 1e6, true, 4.0, 15),
        ] {
            let (mean, most) = rounds(attack, level, clips);
            assert!(mean < 1.005 * wanted, "{mean} for {attack:?} at {level}");
            assert!(most <= longest, "{most} for {attack:?} at {level}");
        }
    }
}
