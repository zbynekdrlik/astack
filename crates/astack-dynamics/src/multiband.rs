//! A compressor with three bands, as Ableton Live's Multiband Dynamics.
//!
//! Over the upper threshold of a band its level is lowered, under the lower one
//! it is raised. It works at twice the rate, goes by the mean power of both
//! sides, and its knee is 20 dB wide, which is what Live calls soft; Live's peak
//! mode and hard knee were not measured and cannot be set. `goldens/README.md`
//! says how near it is to Live 12 at 96 kHz.
//!
//! It states no delay, as Live. What it does to the phase is that of its
//! crossovers, and the way to twice the rate and back adds 2.7 frames.

use core::f64::consts::{LN_10, PI, SQRT_2};

use astack_core::ramp::Ramp;
use astack_core::setting::{check, gain};
use astack_core::{Adjust, Insert, SettingError};
use serde::{Deserialize, Serialize};

use crate::dynamics::{Share, flush, glide, sane};
use crate::half_band::HalfBand;

/// How wide the bend at each threshold is, in dB.
const KNEE_DB: f64 = 20.0;
/// No band is raised further than this.
const MOST_UP_DB: f64 = 36.0;
/// A power under which nothing is told apart: -300 dB.
const NO_POWER: f64 = 1e-30;

/// One band. The ratios are numbers as Live keeps them: how many dB the level is
/// changed by for each dB over or under the threshold.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BandSettings {
    /// What the level is changed by in front of all else, in dB.
    #[serde(default)]
    pub input_db: f64,
    /// The level above which the band is lowered, in dB of full scale.
    pub above_db: f64,
    /// By how much for a dB over that: 0 is nothing, -0.75 is 4 to 1, -1 lets
    /// nothing over it.
    pub above_ratio: f64,
    /// The level under which the band is raised.
    pub below_db: f64,
    /// By how much for a dB under that: 0 is nothing, 1 brings all up to it.
    pub below_ratio: f64,
    /// How long it takes until a hundredth of the way is left.
    pub attack_ms: f64,
    pub release_ms: f64,
    /// What the level is changed by behind it, in dB.
    #[serde(default)]
    pub gain_db: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MultibandSettings {
    /// Where the low band ends and the high one begins.
    pub low_hz: f64,
    pub high_hz: f64,
    pub low: BandSettings,
    pub mid: BandSettings,
    pub high: BandSettings,
    /// What the level is changed by behind all of it, in dB.
    #[serde(default)]
    pub gain_db: f64,
}

/// How many dB a level `over` dB over a threshold counts as, in and behind the
/// knee.
fn knee(over: f64) -> f64 {
    let within = (over + KNEE_DB / 2.0).clamp(0.0, KNEE_DB);
    within * within / (2.0 * KNEE_DB) + (over - KNEE_DB / 2.0).max(0.0)
}

impl BandSettings {
    fn check(&self) -> Result<(), SettingError> {
        check(&[
            ("an input gain (dB) of", self.input_db, -24.0, 24.0),
            ("an upper threshold (dB) of", self.above_db, -80.0, 0.0),
            ("an upper ratio of", self.above_ratio, -1.0, 0.0),
            ("a lower threshold (dB) of", self.below_db, -80.0, 0.0),
            ("a lower ratio of", self.below_ratio, 0.0, 1.0),
            ("an attack (ms) of", self.attack_ms, 0.1, 3_000.0),
            ("a release (ms) of", self.release_ms, 0.1, 3_000.0),
            ("a band's gain (dB) of", self.gain_db, -24.0, 24.0),
        ])
    }
}

impl MultibandSettings {
    /// # Errors
    ///
    /// Fails for the first setting out of its range.
    pub fn check(&self) -> Result<(), SettingError> {
        check(&[
            ("a lower crossover (Hz) of", self.low_hz, 20.0, 20_000.0),
            (
                "an upper crossover (Hz) of",
                self.high_hz,
                self.low_hz,
                20_000.0,
            ),
            ("a gain (dB) of", self.gain_db, -36.0, 36.0),
        ])?;
        self.low.check()?;
        self.mid.check()?;
        self.high.check()
    }
}

/// A filter of second order (Simper's, with Butterworth's bend), and what it
/// holds.
#[derive(Clone, Copy, Default)]
struct Filter {
    first: f64,
    second: f64,
}

impl Filter {
    /// What is under, at and over the frequency of `split`.
    fn next(&mut self, x: f64, split: &Split) -> (f64, f64, f64) {
        let k = split.at.value();
        let over = (x - (SQRT_2 + k) * self.first - self.second) * split.norm;
        let at = k * over + self.first;
        let under = k * at + self.second;
        self.first = flush(k * over + at);
        self.second = flush(k * at + under);
        (under, at, over)
    }
}

/// A frequency, as the filters need it.
struct Split {
    at: Ramp,
    norm: f64,
    /// The rate inside.
    rate: f64,
}

impl Split {
    fn new(hz: f64, rate: u32) -> Self {
        let inside = 2.0 * f64::from(rate);
        let mut split = Self {
            at: glide((PI * hz / inside).tan(), rate),
            norm: 0.0,
            rate: inside,
        };
        split.tick();
        split
    }

    fn set(&mut self, hz: f64) {
        self.at.set((PI * hz / self.rate).tan());
    }

    fn tick(&mut self) {
        let k = self.at.tick();
        self.norm = 1.0 / (1.0 + k * (k + SQRT_2));
    }
}

/// The crossovers of one side (Linkwitz and Riley's, of fourth order).
#[derive(Clone, Copy, Default)]
struct Crossovers {
    first: Filter,
    low: Filter,
    rest: Filter,
    /// Turns the phase of the low band as the upper crossover does the others'.
    turn: Filter,
    second: Filter,
    mid: Filter,
    high: Filter,
}

impl Crossovers {
    fn next(&mut self, x: f64, lower: &Split, upper: &Split) -> [f64; 3] {
        let (under, _, over) = self.first.next(x, lower);
        let (low, _, _) = self.low.next(under, lower);
        let (_, _, rest) = self.rest.next(over, lower);
        let (under, at, over) = self.turn.next(low, upper);
        let low = under - SQRT_2 * at + over;
        let (under, _, over) = self.second.next(rest, upper);
        let (mid, _, _) = self.mid.next(under, upper);
        let (_, _, high) = self.high.next(over, upper);
        [low, mid, high]
    }
}

/// What makes the gain of a band.
struct Band {
    input: Ramp,
    above_db: Ramp,
    above_ratio: Ramp,
    below_db: Ramp,
    below_ratio: Ramp,
    after: Ramp,
    /// How much of the way is done in a frame inside, up and down.
    attack: f64,
    release: f64,
    power: f64,
}

/// How much of the way is done in a frame at `rate` when `ms` milliseconds leave
/// a hundredth of the level, which is a ten thousandth of the power.
fn done_in_a_frame(ms: f64, rate: f64) -> f64 {
    -(-4.0 * LN_10 * 1_000.0 / (ms * rate)).exp_m1()
}

impl Band {
    fn new(settings: &BandSettings, rate: u32) -> Self {
        let inside = 2.0 * f64::from(rate);
        Self {
            input: glide(gain(settings.input_db), rate),
            above_db: glide(settings.above_db, rate),
            above_ratio: glide(settings.above_ratio, rate),
            below_db: glide(settings.below_db, rate),
            below_ratio: glide(settings.below_ratio, rate),
            after: glide(gain(settings.gain_db), rate),
            attack: done_in_a_frame(settings.attack_ms, inside),
            release: done_in_a_frame(settings.release_ms, inside),
            power: NO_POWER,
        }
    }

    fn set(&mut self, settings: &BandSettings, rate: f64) {
        self.input.set(gain(settings.input_db));
        self.above_db.set(settings.above_db);
        self.above_ratio.set(settings.above_ratio);
        self.below_db.set(settings.below_db);
        self.below_ratio.set(settings.below_ratio);
        self.after.set(gain(settings.gain_db));
        self.attack = done_in_a_frame(settings.attack_ms, rate);
        self.release = done_in_a_frame(settings.release_ms, rate);
    }

    fn tick(&mut self) {
        for ramp in [
            &mut self.input,
            &mut self.above_db,
            &mut self.above_ratio,
            &mut self.below_db,
            &mut self.below_ratio,
            &mut self.after,
        ] {
            ramp.tick();
        }
    }

    /// The gain of the band, without those that are fixed, when its two sides are
    /// `l` and `r`.
    fn next(&mut self, l: f64, r: f64) -> f64 {
        let way = f64::midpoint(l * l, r * r) * self.input.value().powi(2) - self.power;
        let done = self.attack * way.max(0.0) + self.release * way.min(0.0);
        self.power = (self.power + done).max(NO_POWER);
        let level_db = 10.0 * self.power.log10();
        let lowers = self.above_ratio.value() * knee(level_db - self.above_db.value());
        let raises = self.below_ratio.value() * knee(self.below_db.value() - level_db);
        gain((lowers + raises).min(MOST_UP_DB))
    }
}

/// A compressor with three bands; one gain for both sides in each.
///
/// The crossovers turn the phase of what goes through them. So while it is
/// switched on or off, for the 10 ms in which both are heard, the sound is up
/// to 12 dB softer near them.
pub struct Multiband {
    lower: Split,
    upper: Split,
    bands: [Band; 3],
    after: Ramp,
    share: Share,
    ways: [HalfBand; 2],
    crossovers: [Crossovers; 2],
}

impl Multiband {
    /// A multiband compressor for sound at `rate`, 44.1 kHz or more.
    ///
    /// # Errors
    ///
    /// Fails when a setting is out of range.
    pub fn new(settings: &MultibandSettings, rate: u32) -> Result<Self, SettingError> {
        settings.check()?;
        Ok(Self {
            lower: Split::new(settings.low_hz, rate),
            upper: Split::new(settings.high_hz, rate),
            bands: [&settings.low, &settings.mid, &settings.high].map(|b| Band::new(b, rate)),
            after: glide(gain(settings.gain_db), rate),
            share: Share::new(true, rate),
            ways: [HalfBand::default(); 2],
            crossovers: [Crossovers::default(); 2],
        })
    }

    /// Works by `settings` from now on, or not at all.
    ///
    /// # Errors
    ///
    /// Fails when a setting is out of range; nothing changes then.
    pub fn set(&mut self, settings: &MultibandSettings, on: bool) -> Result<(), SettingError> {
        settings.check()?;
        self.lower.set(settings.low_hz);
        self.upper.set(settings.high_hz);
        let each = [&settings.low, &settings.mid, &settings.high];
        for (band, settings) in self.bands.iter_mut().zip(each) {
            band.set(settings, self.lower.rate);
        }
        self.after.set(gain(settings.gain_db));
        self.share.set(on);
        Ok(())
    }

    /// The lowest gain it gave to a band since the last call, without those that
    /// are fixed; one when it lowered none.
    pub fn take_lowest(&mut self) -> f64 {
        self.share.take_lowest()
    }

    /// One frame at twice the rate; gives the lowest gain of a band too.
    fn inside(&mut self, sound: [f64; 2]) -> ([f64; 2], f64) {
        let [a, b] = &mut self.crossovers;
        let [l, r] = sound;
        let left = a.next(l, &self.lower, &self.upper);
        let right = b.next(r, &self.lower, &self.upper);
        let (mut out, mut lowest) = ([0.0; 2], 1.0_f64);
        for ((band, l), r) in self.bands.iter_mut().zip(left).zip(right) {
            let gives = band.next(l, r);
            lowest = lowest.min(gives);
            let gain = band.input.value() * gives * band.after.value();
            for (out, x) in out.iter_mut().zip([l, r]) {
                *out += x * gain;
            }
        }
        (out, lowest)
    }
}

impl Insert for Multiband {
    fn latency(&self) -> usize {
        0
    }

    fn process(&mut self, sound: [&mut [f64]; 2], _key: [&[f64]; 2]) {
        let [left, right] = sound;
        for (l, r) in left.iter_mut().zip(right) {
            self.lower.tick();
            self.upper.tick();
            for band in &mut self.bands {
                band.tick();
            }
            let after = self.after.tick();
            let [way_l, way_r] = &mut self.ways;
            let ([l_1, l_2], [r_1, r_2]) = (way_l.up(sane(*l)), way_r.up(sane(*r)));
            let ([l_1, r_1], lowest_1) = self.inside([l_1, r_1]);
            let ([l_2, r_2], lowest_2) = self.inside([l_2, r_2]);
            let part = self.share.part(lowest_1.min(lowest_2));
            let [way_l, way_r] = &mut self.ways;
            *l += (way_l.down([l_1, l_2]) * after - *l) * part;
            *r += (way_r.down([r_1, r_2]) * after - *r) * part;
        }
    }

    fn restart(&mut self) {
        self.ways = [HalfBand::default(); 2];
        self.crossovers = [Crossovers::default(); 2];
    }
}

impl Adjust for Multiband {
    type Settings = MultibandSettings;

    fn check(settings: &MultibandSettings) -> Result<(), SettingError> {
        settings.check()
    }

    fn adjust(&mut self, settings: &MultibandSettings, on: bool) {
        // They were checked, so it takes them.
        let _ = self.set(settings, on);
    }

    fn take_lowest(&mut self) -> f64 {
        Self::take_lowest(self)
    }
}
