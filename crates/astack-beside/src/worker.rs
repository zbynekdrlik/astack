//! The device's half: its thread and the blocks that travel between the two.

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::thread;
use std::time::Instant;

use astack_core::Insert;
use rtrb::{Consumer, Producer};

use crate::watch::{Shared, count};

/// One block on its way to the device and back. It belongs to one of the two
/// threads at a time, and its memory is made at the start.
pub(crate) struct Block {
    pub(crate) number: u64,
    pub(crate) sound: [Vec<f64>; 2],
    key: [Vec<f64>; 2],
    /// Nothing is missing between the one before and this one.
    follows: bool,
    /// Forget all sound before this one.
    restart: bool,
    pub(crate) back: Option<Back>,
}

/// What the device says with its sound.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Back {
    /// Its delay in frames.
    pub(crate) latency: usize,
    /// The frames it had before this block since the last hole or another delay.
    /// As long as they are fewer than its delay, its sound belongs to something
    /// else.
    pub(crate) since: u64,
}

/// Before the first block there is silence, which has no hole.
const ALWAYS: u64 = u64::MAX;

impl Block {
    pub(crate) fn new(frames: usize) -> Self {
        let side = || Vec::with_capacity(frames);
        Self {
            number: 0,
            sound: [side(), side()],
            key: [side(), side()],
            follows: true,
            restart: false,
            back: None,
        }
    }

    /// Becomes the next one. No slice may be longer than the block was made for;
    /// what the key has more than the sound is left out.
    pub(crate) fn fill(
        &mut self,
        number: u64,
        sound: [&[f64]; 2],
        key: [&[f64]; 2],
        (follows, restart): (bool, bool),
    ) {
        (self.number, self.follows, self.restart) = (number, follows, restart);
        self.back = None;
        let frames = sound[0].len();
        let (to, from) = (self.sound.iter_mut().chain(&mut self.key), [sound, key]);
        for (to, from) in to.zip(from.into_iter().flatten()) {
            to.clear();
            to.extend_from_slice(from.get(..frames).unwrap_or(from));
        }
    }
}

pub(crate) struct Worker<I> {
    // Dropped first, by which the sound thread knows that nothing comes any more.
    pub(crate) done: Producer<Block>,
    pub(crate) coming: Consumer<Block>,
    insert: I,
    latency: usize,
    since: u64,
    shared: Arc<Shared>,
}

impl<I: Insert> Worker<I> {
    pub(crate) fn new(
        insert: I,
        coming: Consumer<Block>,
        done: Producer<Block>,
        shared: Arc<Shared>,
    ) -> Self {
        Self {
            done,
            coming,
            latency: insert.latency(),
            insert,
            since: ALWAYS,
            shared,
        }
    }

    /// What the thread does until the sound's half is gone or the device panics.
    /// The device ends here too, whatever it says to that.
    pub(crate) fn run(mut self) {
        let shared = Arc::clone(&self.shared);
        shared.guard(|| {
            while !shared.is_over.load(Ordering::Acquire) {
                if !self.turn() {
                    // Who woke it since the look at the ring is not missed.
                    thread::park();
                }
            }
        });
        shared.guard(|| drop(self));
    }

    /// Does one block, if there is one.
    pub(crate) fn turn(&mut self) -> bool {
        let Ok(mut block) = self.coming.pop() else {
            return false;
        };
        self.work(&mut block);
        // There is a place for each block.
        let _ = self.done.push(block);
        true
    }

    fn work(&mut self, block: &mut Block) {
        if block.restart {
            self.insert.restart();
        }
        if !block.follows {
            self.since = 0;
        }
        let begun = Instant::now();
        let key = block.key.each_ref().map(|side| &**side);
        let sound = block.sound.each_mut().map(|side| &mut **side);
        self.insert.process(sound, key);
        let took = u64::try_from(begun.elapsed().as_nanos()).unwrap_or(u64::MAX);
        self.shared.worked.fetch_add(took, Ordering::Relaxed);
        self.shared.longest.fetch_max(took, Ordering::Relaxed);
        if block
            .sound
            .iter()
            .flatten()
            .all(|sample| sample.is_finite())
        {
            let latency = self.insert.latency();
            if std::mem::replace(&mut self.latency, latency) != latency {
                // The new delay is not filled yet.
                self.since = 0;
            }
            block.back = Some(Back {
                latency,
                since: self.since,
            });
            self.since = self.since.saturating_add(block.sound[0].len() as u64);
        } else {
            // It would stay in there for good.
            self.insert.restart();
            self.since = 0;
            count(&self.shared.unusable);
        }
    }
}

#[cfg(test)]
mod tests {
    use assert_no_alloc::{assert_no_alloc, violation_count};
    use rtrb::RingBuffer;

    use super::*;

    struct Wire;

    impl Insert for Wire {
        fn latency(&self) -> usize {
            7
        }
        fn process(&mut self, _: [&mut [f64]; 2], _: [&[f64]; 2]) {}
        fn restart(&mut self) {}
    }

    /// What the thread does for a block, on a thread that is looked at.
    #[test]
    fn a_turn_makes_no_memory() {
        const FRAMES: usize = 4;
        let (mut hand, coming) = RingBuffer::new(1);
        let (done, mut back) = RingBuffer::new(1);
        let mut worker = Worker::new(Wire, coming, done, Arc::default());
        let mut block = Some(Block::new(FRAMES));
        let side = [0.5; FRAMES];
        // A hole before the third one, and a sound in the last that is none.
        let cases = [
            (true, 0.5, Some(ALWAYS)),
            (true, 0.5, Some(ALWAYS)),
            (false, 0.5, Some(0)),
            (true, 0.5, Some(4)),
            (true, f64::NAN, None),
            (true, 0.5, Some(0)),
        ];
        for (number, (follows, sample, since)) in cases.into_iter().enumerate() {
            let broken = [0.5, 0.5, 0.5, sample];
            assert_no_alloc(|| {
                let mut next = block.take().expect("it came back");
                let sides = [&side[..], &broken[..]];
                next.fill(number as u64, sides, [&side, &[]], (follows, number == 1));
                assert!(hand.push(next).is_ok());
                assert!(worker.turn());
                assert!(!worker.turn());
                block = back.pop().ok();
            });
            let told = block.as_ref().expect("it is done").back;
            assert_eq!(told, since.map(|since| Back { latency: 7, since }));
        }
        assert_eq!(violation_count(), 0, "memory was made");
    }
}
