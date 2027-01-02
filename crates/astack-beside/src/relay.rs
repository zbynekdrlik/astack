//! One device beside the sound after another.

use std::time::Instant;

use astack_core::Beside;
use rtrb::{Consumer, Producer, RingBuffer};

use crate::aside::Aside;

/// Holds the [`Aside`] that plays, in the place of a graph, and takes another one
/// while the sound goes on: after a panic, or for a new network.
///
/// The next one goes on where the one before was, without a step. First the dry
/// sound is heard, at the level that the next one was given with
/// [`stand_in_at`](Aside::stand_in_at): for one block, and until the delay of its
/// device has filled.
///
/// ```
/// # use astack_beside::{Aside, AsideError, Relay, Seat};
/// # use astack_core::Insert;
/// # fn again(filter: fn() -> Box<dyn Insert>) -> Result<(), AsideError> {
/// # struct Filter(Box<dyn Insert>);
/// # impl Insert for Filter {
/// #     fn latency(&self) -> usize { self.0.latency() }
/// #     fn process(&mut self, sound: [&mut [f64]; 2], key: [&[f64]; 2]) { self.0.process(sound, key) }
/// #     fn restart(&mut self) { self.0.restart() }
/// # }
/// # let filter = || Filter(filter());
/// let make = || Aside::new(filter(), 96_000, 128, &Seat::default());
/// let (first, mut watch) = make()?;
/// let (relay, mut handover) = Relay::new(first);
/// // The graph gets `relay`. In an ordinary thread, now and then:
/// drop(handover.take_back());
/// if watch.look().panic.is_some() && !handover.is_waiting() {
///     let (next, its) = make()?;
///     if handover.give(next).is_ok() {
///         watch = its;
///     }
/// }
/// # drop((relay, watch));
/// # Ok(())
/// # }
/// ```
pub struct Relay {
    playing: Aside,
    coming: Consumer<Aside>,
    gone: Producer<Aside>,
}

/// Gives a [`Relay`] the next [`Aside`]. For one ordinary thread.
pub struct Handover {
    next: Producer<Aside>,
    back: Consumer<Aside>,
    /// The rate and the longest block of the first one.
    sound: (usize, usize),
}

/// Why the next one is not taken. It is dropped.
#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum HandoverError {
    #[error("the sound thread has not taken the one before yet")]
    Waiting,
    #[error("it is made for another rate or other blocks than the first one")]
    Sound,
}

impl Relay {
    #[must_use]
    pub fn new(first: Aside) -> (Self, Handover) {
        let sound = first.sound();
        let (next, coming) = RingBuffer::new(1);
        // Who gives the next one empties this first. But one that was taken just
        // then may still be on its way here, and the next one sends another.
        let (gone, back) = RingBuffer::new(2);
        let relay = Self {
            playing: first,
            coming,
            gone,
        };
        (relay, Handover { next, back, sound })
    }
}

impl Beside for Relay {
    fn latency(&self) -> usize {
        self.playing.latency()
    }

    fn hand(&mut self, sound: [&[f64]; 2], key: [&[f64]; 2]) {
        if let Ok(mut next) = self.coming.pop() {
            next.follow(&mut self.playing);
            // There is a place for it, as who gives the next one empties it.
            let _ = (self.gone).push(std::mem::replace(&mut self.playing, next));
        }
        self.playing.hand(sound, key);
    }

    fn take(&mut self, heard: [&mut [f64]; 2], until: Instant) {
        self.playing.take(heard, until);
    }

    fn restart(&mut self) {
        self.playing.restart();
    }
}

impl Handover {
    /// Gives the next one, which plays from the next block on. Those that came
    /// back are dropped here.
    ///
    /// # Errors
    ///
    /// Fails while the one given before [waits](Self::is_waiting), and for one of
    /// another rate or other blocks than the first.
    pub fn give(&mut self, next: Aside) -> Result<(), HandoverError> {
        if next.sound() != self.sound {
            return Err(HandoverError::Sound);
        }
        while self.back.pop().is_ok() {}
        self.next.push(next).map_err(|_| HandoverError::Waiting)
    }

    /// Whether the one that was given last is not taken yet, as no block came
    /// since.
    #[must_use]
    pub fn is_waiting(&self) -> bool {
        self.next.is_full()
    }

    /// One that does not play any more. It can be given again, and has then
    /// forgotten the sound of before. As long as nobody takes it back, its
    /// thread sleeps and its memory is kept.
    pub fn take_back(&mut self) -> Option<Aside> {
        self.back.pop().ok()
    }
}
