//! How a mixer is set, as it goes to the sound thread: always all of it, so that
//! what was changed together counts from the same sample on.

use astack_core::ramp::{GAIN_MS, Ramp, samples};

use crate::device::Settings;
use crate::layout::Tap;

/// The lowest gain that a fade knows; it goes from there to nothing in one step,
/// at -100 dB.
const FLOOR: f64 = 1e-5;

/// A gain that was written.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Move {
    pub gain: f64,
    /// How long it takes; 0 is as fast as it goes without a click.
    pub frames: u32,
    /// Counts what was written, so that the same value written once more is a
    /// write too, which ends a fade.
    pub stamp: u64,
}

impl Move {
    pub const fn resting(gain: f64) -> Self {
        Self {
            gain,
            frames: 0,
            stamp: 0,
        }
    }
}

#[derive(Clone)]
pub(crate) struct DeviceValues {
    pub settings: Settings,
    pub on: bool,
    pub stamp: u64,
}

/// What a player is told.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Play {
    pub on: bool,
    /// It goes on with this frame, counted from the first one it was ever fed.
    /// Counted with `jumps`, as it may be told the same one twice.
    pub from: u64,
    pub jumps: u64,
}

#[derive(Clone)]
pub(crate) struct StripValues {
    pub trim: Move,
    pub fader: Move,
    /// The gain of each side.
    pub sides: [f64; 2],
    pub muted: bool,
    /// Frames its sound comes later than its stamp says.
    pub late: usize,
    pub devices: Vec<Option<DeviceValues>>,
    pub play: Play,
}

impl StripValues {
    pub fn new(devices: usize) -> Self {
        Self {
            trim: Move::resting(1.0),
            fader: Move::resting(1.0),
            sides: [1.0; 2],
            muted: true,
            late: 0,
            devices: vec![None; devices],
            play: Play::default(),
        }
    }
}

#[derive(Clone)]
pub(crate) struct Values {
    pub strips: Vec<StripValues>,
    pub sends: Vec<Move>,
    pub outputs: Vec<Move>,
    pub listeners: Vec<Option<Tap>>,
}

/// A gain on its way: in a straight line within some ms, or evenly in decibels
/// over as long as it is told.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Glide {
    ramp: Ramp,
    fade: Option<Fade>,
    stamp: u64,
}

#[derive(Clone, Copy, Debug)]
struct Fade {
    factor: f64,
    left: u32,
    to: f64,
}

impl Glide {
    pub fn new(rate: u32, by: Move) -> Self {
        Self {
            ramp: Ramp::new(by.gain, samples(GAIN_MS, f64::from(rate))),
            fade: None,
            stamp: by.stamp,
        }
    }

    pub fn follow(&mut self, by: Move) {
        if by.stamp == self.stamp {
            return;
        }
        self.stamp = by.stamp;
        self.fade = None;
        if by.frames == 0 {
            self.ramp.set(by.gain);
            return;
        }
        let from = self.ramp.value().max(FLOOR);
        let ratio = by.gain.max(FLOOR) / from;
        self.fade = Some(Fade {
            factor: ratio.powf(1.0 / f64::from(by.frames)),
            left: by.frames,
            to: by.gain,
        });
        self.ramp.jump(from);
    }

    /// Is there at once, when there is no sound yet that could click.
    pub fn jump(&mut self, by: Move) {
        self.stamp = by.stamp;
        self.fade = None;
        self.ramp.jump(by.gain);
    }

    /// The gain while it rests.
    pub fn resting(&self) -> Option<f64> {
        (self.fade.is_none() && !self.ramp.is_moving()).then(|| self.ramp.value())
    }

    pub fn tick(&mut self) -> f64 {
        let Some(fade) = &mut self.fade else {
            return self.ramp.tick();
        };
        fade.left -= 1;
        let gain = if fade.left == 0 {
            fade.to
        } else {
            self.ramp.value() * fade.factor
        };
        if fade.left == 0 {
            self.fade = None;
        }
        self.ramp.jump(gain);
        gain
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: u32 = 96_000;

    fn to(gain: f64, frames: u32, stamp: u64) -> Move {
        Move {
            gain,
            frames,
            stamp,
        }
    }

    fn db(gain: f64) -> f64 {
        20.0 * gain.log10()
    }

    #[test]
    fn a_fade_goes_evenly_in_decibels_and_lands_on_its_end() {
        let mut glide = Glide::new(RATE, Move::resting(1.0));
        glide.follow(to(0.01, 1000, 1));
        let gains: Vec<f64> = (0..1001).map(|_| glide.tick()).collect();
        assert!((db(gains[499]) + 20.0).abs() < 1e-9);
        assert!((db(gains[249]) + 10.0).abs() < 1e-9);
        assert_eq!(gains[999..], [0.01, 0.01]);
        assert_eq!(glide.resting(), Some(0.01));
    }

    #[test]
    fn a_fade_reaches_nothing_and_comes_back_from_it() {
        let mut glide = Glide::new(RATE, Move::resting(1.0));
        glide.follow(to(0.0, 100, 1));
        let gains: Vec<f64> = (0..100).map(|_| glide.tick()).collect();
        assert!((db(gains[49]) + 50.0).abs() < 1e-9);
        assert_eq!(gains[99], 0.0);
        glide.follow(to(1.0, 100, 2));
        let gains: Vec<f64> = (0..100).map(|_| glide.tick()).collect();
        assert!((db(gains[49]) + 50.0).abs() < 1e-9);
        assert_eq!(gains[99], 1.0);
    }

    #[test]
    fn any_other_write_ends_a_fade_where_it_is_and_the_same_one_does_not() {
        let mut glide = Glide::new(RATE, Move::resting(1.0));
        let fade = to(0.01, 1000, 1);
        glide.follow(fade);
        for _ in 0..500 {
            glide.tick();
        }
        glide.follow(fade);
        let here = glide.tick();
        assert!((db(here) + 20.04).abs() < 1e-9, "it goes on");
        // Written with the value that the fade goes to: that is a write too.
        glide.follow(to(0.01, 0, 2));
        let gains: Vec<f64> = (0..960).map(|_| glide.tick()).collect();
        assert!((gains[0] - (here + (0.01 - here) / 960.0)).abs() < 1e-12);
        assert_eq!(gains[959], 0.01);
        assert_eq!(glide.resting(), Some(0.01));
    }
}
