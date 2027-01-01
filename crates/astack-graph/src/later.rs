//! What computes beside is handed a block now and asked for it in the next one.

use std::time::Instant;

use astack_core::{Beside, Insert};

use crate::stereo::Stereo;

/// Never waited for, and as many frames later as a block may have, whatever
/// length the blocks are of.
pub(crate) struct Later<B> {
    beside: B,
    block: usize,
    /// How many frames were handed over and not taken yet.
    handed: usize,
    /// What is to be heard next, and how much there is of it. Before each block
    /// that is as much as a block may have, less what is still handed over.
    line: Stereo,
    there: usize,
}

impl<B> Later<B> {
    pub fn new(beside: B, block: usize) -> Self {
        Self {
            beside,
            block,
            handed: 0,
            line: Stereo::new(2 * block),
            there: block,
        }
    }
}

impl<B: Beside> Insert for Later<B> {
    fn latency(&self) -> usize {
        self.block + self.beside.latency()
    }

    fn process(&mut self, sound: [&mut [f64]; 2], key: [&[f64]; 2]) {
        let frames = sound[0].len().min(sound[1].len());
        let (from, to) = (self.there, self.there + self.handed);
        let new = (self.line.first_mut(2 * self.block))
            .map(|side| side.get_mut(from..to).unwrap_or_default());
        if self.handed > 0 {
            self.beside.take(new, Instant::now());
        }
        self.there = to;
        self.beside.hand(sound.each_ref().map(|side| &**side), key);
        self.handed = frames;
        for (side, line) in sound.into_iter().zip(self.line.first_mut(self.there)) {
            if let Some(first) = line.get(..frames) {
                side.copy_from_slice(first);
                line.copy_within(frames.., 0);
            }
        }
        self.there = self.there.saturating_sub(frames);
    }

    fn restart(&mut self) {
        self.beside.restart();
        self.line.silence(2 * self.block);
        (self.handed, self.there) = (0, self.block);
    }
}
