//! Listening: the sound of a place, for another thread.

use astack_core::ramp::{Ramp, samples};
use rtrb::{Consumer, Producer, RingBuffer};

use crate::layout::Tap;
use crate::stereo::Stereo;

/// How long a change of place takes, out and in again.
const CHANGE_MS: f64 = 5.0;

/// The far end of a listener. It hears nothing until it is given a place
/// ([`Change::listen`](crate::Change::listen)), and then every block.
pub struct Ears(Consumer<f32>);

impl Ears {
    /// Moves the oldest sound into `to`, left and right in turn, as far as there
    /// is some, and says how many samples that were.
    pub fn take(&mut self, to: &mut [f32]) -> usize {
        // Whole frames only.
        let samples = self.0.slots().min(to.len()) & !1;
        let Ok(chunk) = self.0.read_chunk(samples) else {
            return 0;
        };
        for (to, from) in to.iter_mut().zip(chunk) {
            *to = from;
        }
        samples
    }
}

/// The near end.
pub(crate) struct Listener {
    /// Where it listens, and where it is to.
    pub at: Option<Tap>,
    pub asked: Option<Tap>,
    gain: Ramp,
    /// The sound of this block; silence when nothing came.
    pub sound: Stereo,
    ring: Producer<f32>,
}

impl Listener {
    pub fn new(rate: u32, block: usize, frames: usize) -> (Self, Ears) {
        let (ring, far) = RingBuffer::new(2 * frames.max(block));
        let near = Self {
            at: None,
            asked: None,
            gain: Ramp::new(0.0, samples(CHANGE_MS, f64::from(rate))),
            sound: Stereo::new(block),
            ring,
        };
        (near, Ears(far))
    }

    /// Before a block.
    pub fn begin(&mut self, frames: usize) {
        if self.at != self.asked {
            if self.gain.value() == 0.0 {
                self.at = self.asked;
            } else {
                self.gain.set(0.0);
            }
        }
        if self.at == self.asked && self.at.is_some() {
            self.gain.set(1.0);
        }
        self.sound.silence(frames);
    }

    /// Gives the block away; how many frames had no room comes back.
    pub fn end(&mut self, frames: usize) -> u64 {
        if self.at.is_none() {
            return 0;
        }
        let Ok(chunk) = self.ring.write_chunk_uninit(2 * frames) else {
            return frames as u64;
        };
        let gain = &mut self.gain;
        let [left, right] = self.sound.first(frames);
        let frames = left.iter().zip(right).flat_map(|(l, r)| {
            let gain = gain.tick();
            [(l * gain) as f32, (r * gain) as f32]
        });
        chunk.fill_from_iter(frames);
        0
    }
}
