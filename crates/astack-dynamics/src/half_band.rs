//! Twice the rate and back, without a wait for it: the two halves of a
//! polyphase half-band filter, each a row of first-order all-passes.

use crate::dynamics::flush;

/// The all-passes of an elliptic half-band whose bend is a hundredth of the
/// rate wide (Valenzuela and Constantinides 1983): by turns for the one half
/// and the other.
const EVEN: [f64; 4] = [
    0.077_115_079_832_416_22,
    0.482_070_625_061_047_2,
    0.796_820_471_331_579_7,
    0.941_251_427_774_047_1,
];
const ODD: [f64; 4] = [
    0.265_968_526_521_094_6,
    0.665_104_153_263_495_7,
    0.884_101_508_550_615_9,
    0.982_005_414_188_607_5,
];

/// One half: a row of all-passes, with what went into each last and came out.
#[derive(Clone, Copy, Default)]
struct Half {
    last: [(f64, f64); 4],
}

impl Half {
    fn next(&mut self, sound: f64, row: &[f64; 4]) -> f64 {
        let mut x = sound;
        for ((came, went), a) in self.last.iter_mut().zip(row) {
            let out = flush(a * (x - *went) + *came);
            *came = x;
            *went = out;
            x = out;
        }
        x
    }
}

/// One side's way up and down.
#[derive(Clone, Copy, Default)]
pub(crate) struct HalfBand {
    up: [Half; 2],
    down: [Half; 2],
    /// The second of the last two frames, which goes down with the next first.
    waits: f64,
}

impl HalfBand {
    /// The two frames in the place of `sound`.
    pub fn up(&mut self, sound: f64) -> [f64; 2] {
        let [even, odd] = &mut self.up;
        [even.next(sound, &EVEN), odd.next(sound, &ODD)]
    }

    /// The frame in the place of two.
    pub fn down(&mut self, [first, second]: [f64; 2]) -> f64 {
        let [even, odd] = &mut self.down;
        let waits = core::mem::replace(&mut self.waits, second);
        f64::midpoint(even.next(first, &EVEN), odd.next(waits, &ODD))
    }
}
