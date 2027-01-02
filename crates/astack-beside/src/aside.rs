//! The half of a device beside the sound thread that the sound runs through.

use std::io;
use std::sync::atomic::Ordering;
use std::sync::{Arc, mpsc};
use std::thread::{Builder, Thread};
use std::time::Instant;

use astack_core::{Beside, Insert};
use rtrb::{Consumer, Producer, RingBuffer};

use crate::cover::Cover;
use crate::patience::Patience;
use crate::seat::{Seat, SeatError};
use crate::watch::{Shared, Watch, count};
use crate::worker::{Block, Worker};

/// The device may be so many blocks late before one of them is lost.
const BLOCKS: usize = 8;
/// Between two looks at the clock, which costs more than one at the ring.
const LOOKS: usize = 8;

/// Why a device cannot run beside the sound.
#[derive(Debug, thiserror::Error)]
pub enum AsideError {
    #[error("blocks of {frames} frames at a rate of {rate} cannot be")]
    Sound { rate: u32, frames: usize },
    #[error(transparent)]
    Seat(#[from] SeatError),
    #[error("there is no thread to be had: {0}")]
    Thread(#[from] io::Error),
}

/// A device in a thread of its own, which gives a block back within its own
/// time: **the sound thread waits for it** in [`take`](Beside::take), up to a
/// moment that the application gives. It adds no delay but its own.
///
/// What is not there in time is replaced by the dry sound of the same moment, as
/// loud as [`stand_in_at`](Self::stand_in_at) says, and every change takes one
/// block. A device that is late again and again is left out for a while that
/// grows up to a second. It still gets the blocks it was late with, so that its
/// memory of the sound has no hole, until it is eight of them behind. Then it
/// gets no more until it gives one back, and is not waited for either.
///
/// Dropping it frees memory, so give it back to another thread than the sound's
/// for that. It waits for nobody: the device is dropped in its own thread, when
/// it is done with the block it has.
pub struct Aside {
    hand: Producer<Block>,
    back: Consumer<Block>,
    /// Those that are on no way.
    free: Vec<Block>,
    thread: Thread,
    shared: Arc<Shared>,
    cover: Cover,
    patience: Patience,
    frames: usize,
    /// The longest delay that the dry sound can wait for.
    longest: usize,
    /// The number of the last block that the device got.
    last: u64,
    /// The frames of the last block, as long as it was not taken.
    pending: Option<usize>,
    /// It was given to the device.
    is_handed: bool,
    /// For the next block the device gets: nothing is missing before it, and it
    /// is to forget what was before.
    follows: bool,
    restarts: bool,
    /// The device's own delay.
    own: usize,
    /// It took over from another one and was not heard yet.
    begins: bool,
}

impl Aside {
    /// Gives `insert` a thread, for blocks of up to `frames` frames. A delay of
    /// its own is kept up to a second. It is never told
    /// [`heard_at`](Insert::heard_at), and who sets it does so by its own means,
    /// as a graph knows nothing of it but that it is beside.
    ///
    /// # Errors
    ///
    /// Fails without a rate or frames, for processors that the thread cannot
    /// have, and when the system gives no thread.
    pub fn new(
        insert: impl Insert + 'static,
        rate: u32,
        frames: usize,
        seat: &Seat,
    ) -> Result<(Self, Watch), AsideError> {
        if rate == 0 || frames == 0 {
            return Err(AsideError::Sound { rate, frames });
        }
        let shared = Arc::new(Shared::default());
        let (hand, coming) = RingBuffer::new(BLOCKS);
        let (done, back) = RingBuffer::new(BLOCKS);
        let longest = rate as usize;
        let own = insert.latency().min(longest);
        let worker = Worker::new(insert, coming, done, Arc::clone(&shared));
        let (says, hears) = mpsc::channel();
        let (seat, known) = (seat.clone(), Arc::clone(&shared));
        let thread = Builder::new().name("beside".into()).spawn(move || {
            // Held until the end, as the thread's rank is.
            let taken = match seat.take() {
                Ok(taken) => taken,
                Err(error) => return drop(says.send(Err(error))),
            };
            if let Some(why) = taken.refused() {
                let _ = known.refused.set(why.into());
            }
            let _ = says.send(Ok(()));
            worker.run();
        })?;
        hears.recv().map_err(io::Error::other)??;
        let aside = Self {
            hand,
            back,
            free: (0..BLOCKS).map(|_| Block::new(frames)).collect(),
            thread: thread.thread().clone(),
            shared: Arc::clone(&shared),
            cover: Cover::new(longest + frames),
            patience: Patience::new(longest / frames),
            frames,
            longest,
            last: 0,
            pending: None,
            is_handed: false,
            follows: true,
            restarts: false,
            own,
            begins: false,
        };
        Ok((aside, Watch { shared }))
    }

    /// What the dry sound is multiplied by where it stands in for the device: 1
    /// until this is called, 0 is silence. A microphone without its filter may
    /// howl at the level it has with it.
    pub fn stand_in_at(&mut self, level: f64) {
        self.cover.stand_in_at(level);
    }

    /// The rate and the longest block.
    pub(crate) fn sound(&self) -> (usize, usize) {
        (self.longest, self.frames)
    }

    /// Goes on where `before` was, between two blocks. The dry sound comes first,
    /// from the same place until the device says another one.
    pub(crate) fn follow(&mut self, before: &mut Self) {
        self.cover.follow(&mut before.cover);
        self.own = before.own;
        // It has not heard what came before.
        (self.follows, self.begins) = (false, true);
        // One that played before still has the sound of then.
        self.restarts = self.last > 0;
    }

    /// Takes what came back until now, and gives the last block if it is there.
    fn collect(&mut self) -> Option<Block> {
        while let Ok(block) = self.back.pop() {
            if block.number == self.last {
                return Some(block);
            }
            self.free.push(block);
        }
        None
    }

    fn wait(&mut self, until: Instant) -> Option<Block> {
        loop {
            for _ in 0..LOOKS {
                // Asked first, as the device may give one back and then end.
                let is_gone = self.back.is_abandoned();
                let block = self.collect();
                if block.is_some() || is_gone {
                    return block;
                }
                std::hint::spin_loop();
            }
            if Instant::now() >= until {
                count(&self.shared.missed);
                self.patience.missed();
                return None;
            }
        }
    }

    /// Whether what came back is sound that can be heard.
    fn is_usable(&mut self, block: &Block) -> bool {
        let Some(back) = block.back else {
            return false;
        };
        // No more than the dry sound can wait for.
        let own = back.latency.min(self.longest);
        // The dry sound goes to the new place first, without a step.
        if std::mem::replace(&mut self.own, own) != own {
            return false;
        }
        back.since >= back.latency as u64 && self.patience.came()
    }
}

impl Beside for Aside {
    fn latency(&self) -> usize {
        self.own
    }

    /// A block longer than the device was made for is not for it: of it there is
    /// the dry sound.
    fn hand(&mut self, sound: [&[f64]; 2], key: [&[f64]; 2]) {
        let frames = sound[0].len().min(sound[1].len());
        let sound = sound.map(|side| side.get(..frames).unwrap_or(side));
        self.cover.push(sound);
        // One that nobody took is gone, and its place is free again.
        let untaken = self.collect();
        self.free.extend(untaken);
        self.pending = Some(frames);
        self.is_handed = false;
        if frames == 0 {
            return;
        }
        count(&self.shared.blocks);
        let free = (frames <= self.frames).then(|| self.free.pop()).flatten();
        let Some(mut block) = free else {
            self.follows = false;
            return;
        };
        self.last += 1;
        block.fill(self.last, sound, key, (self.follows, self.restarts));
        (self.follows, self.restarts) = (true, false);
        // There is a place for each block.
        self.is_handed = self.hand.push(block).is_ok();
        self.thread.unpark();
    }

    /// `heard` is as long as the block was; what is longer is silent, and all of
    /// it without a block. It waits without sleeping, as a sleep may be longer
    /// than the block.
    fn take(&mut self, heard: [&mut [f64]; 2], until: Instant) {
        let block = self.pending.take().unwrap_or(0);
        let heard = heard.map(|side| {
            let (block, rest) = side.split_at_mut(block.min(side.len()));
            rest.fill(0.0);
            block
        });
        let frames = heard[0].len().min(heard[1].len());
        // Nothing is heard of it, so nothing changes by it either.
        if frames == 0 {
            return;
        }
        let back = self.is_handed.then(|| self.wait(until)).flatten();
        let is_usable = back.as_ref().is_some_and(|back| self.is_usable(back));
        let is_usable = !std::mem::take(&mut self.begins) && is_usable;
        if !is_usable {
            count(&self.shared.dry);
        }
        let made = back.as_ref().filter(|_| is_usable);
        let made = made.map(|back| back.sound.each_ref().map(|side| &side[..frames]));
        // The dry sound waits for the end of its block.
        self.cover.hear(made, true, self.own + block, heard);
        self.free.extend(back);
    }

    /// The device is told with the next block it gets.
    fn restart(&mut self) {
        self.cover.restart(0);
        self.pending = None;
        self.restarts = true;
    }
}

impl Drop for Aside {
    fn drop(&mut self) {
        self.shared.is_over.store(true, Ordering::Release);
        self.thread.unpark();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Wire;

    impl Insert for Wire {
        fn latency(&self) -> usize {
            0
        }
        fn process(&mut self, _: [&mut [f64]; 2], _: [&[f64]; 2]) {}
        fn restart(&mut self) {}
    }

    /// As with plug-ins that are late again and again.
    #[test]
    fn it_is_left_out_for_a_second_at_most() {
        let (aside, _) = Aside::new(Wire, 48_000, 64, &Seat::default()).expect("it can be");
        assert_eq!(aside.patience.longest(), 750);
    }
}
