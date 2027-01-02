//! A limiter for a sum, as Ableton Live's Limiter with its automatic release
//! and its shortest look-ahead.
//!
//! What the louder side asks for is held until that sound is heard, and two
//! means in a row make a soft slope of it that ends right there. The release
//! has no memory: the further the level is down, the faster it comes back. So a
//! short peak is over soon, and what is left of a loud passage goes slowly. The
//! numbers were measured on a render of Live 12 at 96 kHz; `goldens/README.md`
//! says how near it is.
//!
//! What was not measured cannot be set: a release of a fixed time, a longer
//! look-ahead, the other modes.

use astack_core::ramp::Ramp;
use astack_core::setting::{check, gain};
use astack_core::{Adjust, Ahead, Insert, SettingError};
use serde::{Deserialize, Serialize};

use crate::dynamics::{Lowest, Share, flush, frames, glide, left_after_a_frame, sane};

/// Half of how far it looks ahead: 64 frames at 96 kHz.
const HALF_MS: f64 = 2.0 / 3.0;
/// The release while the level is down by `DEEP` or more (as a part of it), and
/// by `SHALLOW` or less. Between them the speed changes evenly.
const FAST_MS: f64 = 5.0;
const SLOW_MS: f64 = 250.0;
const DEEP: f64 = 0.15;
const SHALLOW: f64 = 0.08;
/// The steps a loss of level is counted in. Whole steps add up exactly, so the
/// gain comes back to exactly one. They are so fine that a sound of +150 dB is
/// held too, and so few that the sums fit up to a rate of 768 kHz.
const STEPS: f64 = (1_u64 << 44) as f64;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SumLimiterSettings {
    /// What the level is changed by in front of it, in dB.
    #[serde(default)]
    pub gain_db: f64,
    /// The highest sample that comes out, in dB of full scale.
    pub ceiling_db: f64,
}

impl SumLimiterSettings {
    /// # Errors
    ///
    /// Fails for the first setting out of its range.
    pub fn check(&self) -> Result<(), SettingError> {
        check(&[
            ("a gain (dB) of", self.gain_db, -36.0, 36.0),
            ("a ceiling (dB) of", self.ceiling_db, -36.0, 0.0),
        ])
    }
}

/// The sum of the last numbers, as many as it was made for.
struct Sum {
    last: Box<[u64]>,
    at: usize,
    all: u64,
}

impl Sum {
    fn new(window: usize) -> Self {
        Self {
            last: vec![0; window].into(),
            at: 0,
            all: 0,
        }
    }

    fn next(&mut self, newest: u64) -> u64 {
        if let Some(slot) = self.last.get_mut(self.at) {
            self.all += newest;
            self.all -= core::mem::replace(slot, newest);
        }
        self.at += 1;
        if self.at == self.last.len() {
            self.at = 0;
        }
        self.all
    }
}

/// A limiter for a sum; one gain for both sides.
pub struct SumLimiter {
    before: Ramp,
    ceiling: Ramp,
    share: Share,
    /// The sound that waits, as it came and behind the gain in front.
    plain: Ahead,
    louder: Ahead,
    /// The lowest gain asked for until its sound is heard.
    lowest: Lowest,
    /// By how much the level is down, as a part of it, before the two means.
    down: f64,
    /// What part of that is over after a frame, at its fastest and slowest.
    fast: f64,
    slow: f64,
    means: [Sum; 2],
    /// What the two means add up to when nothing is left of the sound.
    whole: f64,
}

impl SumLimiter {
    /// A limiter for sound at `rate`.
    ///
    /// # Errors
    ///
    /// Fails when a setting is out of range.
    pub fn new(settings: &SumLimiterSettings, rate: u32) -> Result<Self, SettingError> {
        settings.check()?;
        let half = frames(HALF_MS, rate);
        let window = half + 1;
        Ok(Self {
            before: glide(gain(settings.gain_db), rate),
            ceiling: glide(gain(settings.ceiling_db), rate),
            share: Share::new(true, rate),
            plain: Ahead::new(2 * half),
            louder: Ahead::new(2 * half),
            lowest: Lowest::new(2 * half + 1),
            down: 0.0,
            fast: 1.0 - left_after_a_frame(FAST_MS, rate),
            slow: 1.0 - left_after_a_frame(SLOW_MS, rate),
            means: [Sum::new(window), Sum::new(window)],
            whole: STEPS * (window * window) as f64,
        })
    }

    /// Works by `settings` from now on, or not at all. They count for the sound
    /// that comes in from now on; what waits is still held by the old ones.
    ///
    /// # Errors
    ///
    /// Fails when a setting is out of range; nothing changes then.
    pub fn set(&mut self, settings: &SumLimiterSettings, on: bool) -> Result<(), SettingError> {
        settings.check()?;
        self.before.set(gain(settings.gain_db));
        self.ceiling.set(gain(settings.ceiling_db));
        self.share.set(on);
        Ok(())
    }

    /// The lowest gain it gave to the sound since the last call, without the
    /// gain in front; one when it lowered nothing.
    pub fn take_lowest(&mut self) -> f64 {
        self.share.take_lowest()
    }

    /// Takes the level of the newest frame and the ceiling for it; gives the
    /// gain of the oldest one.
    fn lowers(&mut self, level: f64, ceiling: f64) -> f64 {
        let held = 1.0 - self.lowest.next((ceiling / level).min(1.0));
        let way = ((self.down - SHALLOW) / (DEEP - SHALLOW)).clamp(0.0, 1.0);
        let over = self.slow + (self.fast - self.slow) * way;
        self.down = held.max(flush(self.down - self.down * over));
        let [first, second] = &mut self.means;
        let sum = second.next(first.next((self.down * STEPS).round() as u64));
        1.0 - sum as f64 / self.whole
    }
}

impl Insert for SumLimiter {
    fn latency(&self) -> usize {
        self.plain.frames()
    }

    fn process(&mut self, sound: [&mut [f64]; 2], _key: [&[f64]; 2]) {
        let [left, right] = sound;
        for (l, r) in left.iter_mut().zip(right) {
            let (before, ceiling) = (self.before.tick(), self.ceiling.tick());
            let louder = (*l * before, *r * before);
            let level = sane(louder.0).abs().max(sane(louder.1).abs());
            let lowers = self.lowers(level, ceiling);
            let part = self.share.part(lowers);
            let plain = self.plain.next((*l, *r));
            let louder = self.louder.next(louder);
            *l = plain.0 + (louder.0 * lowers - plain.0) * part;
            *r = plain.1 + (louder.1 * lowers - plain.1) * part;
        }
    }

    fn restart(&mut self) {
        self.plain.clear();
        self.louder.clear();
    }
}

impl Adjust for SumLimiter {
    type Settings = SumLimiterSettings;

    fn check(settings: &SumLimiterSettings) -> Result<(), SettingError> {
        settings.check()
    }

    fn adjust(&mut self, settings: &SumLimiterSettings, on: bool) {
        // They were checked, so it takes them.
        let _ = self.set(settings, on);
    }

    fn take_lowest(&mut self) -> f64 {
        Self::take_lowest(self)
    }
}
