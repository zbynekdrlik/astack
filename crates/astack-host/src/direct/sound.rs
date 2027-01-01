//! The half of a chain within the block that the sound runs through.

use std::sync::atomic::Ordering;
use std::time::Instant;

use astack_core::Beside;

use super::Door;
use super::memory::{ALWAYS, Back, Keeps, Memory, Sound};
use crate::chain::HostError;
use crate::cover::Cover;
use crate::gain::Gain;
use crate::gather::Single;

/// Between two looks at the clock, which costs more than one at the memory.
const LOOKS: usize = 8;

/// Plug-ins in a row in another program, which give a block back within its own
/// time: **the sound thread waits for them** in [`take`](Self::take), up to a
/// moment that the application gives. They add no delay but their own.
///
/// It is the other end of a [`Door`]. Several of them compute beside each other:
/// hand every one its block first ([`hand`](Self::hand)), then take them one
/// after the other with the same moment for all.
///
/// Plug-ins that gave nothing back for eight blocks get no more until they do, and
/// are not waited for either, so that one that hangs costs no more than these.
///
/// What is not there in time is replaced by the dry sound of the same moment, as
/// loud as [`stand_in_at`](Self::stand_in_at) says, and every change takes one
/// block. Plug-ins that are late again and again are left out for a while that
/// grows up to a second, so that the sound does not go back and forth.
///
/// This program starts none for it, so it may have an ASIO driver loaded.
///
/// ```no_run
/// # use std::time::{Duration, Instant};
/// # use astack_host::{Direct, DirectChain, Door, HostError, Plugin, Room};
/// # fn looks_after(application: &std::path::Path, equaliser: &[Plugin]) -> Result<(), HostError> {
/// // In the program that looks after the plug-ins:
/// let (rate, frames) = (96_000, 128);
/// let direct = Direct { rate, frames, key: None, room: Room::default(), variables: vec![] };
/// let (door, keeper) = Door::open(application, equaliser, &direct)?;
/// # let _ = (door, keeper);
/// # Ok(())
/// # }
/// # fn has_the_sound(doors: &[Door; 2]) -> Result<(), HostError> {
/// // In the one with the sound, which was told the doors:
/// let mut chains = [DirectChain::enter(&doors[0])?, DirectChain::enter(&doors[1])?];
/// // And in its sound thread, for each block:
/// # let sound = [0.0; 128];
/// # let mut heard = [[0.0; 128]; 2];
/// let until = Instant::now() + Duration::from_micros(1000);
/// for chain in &mut chains {
///     chain.hand([&sound, &sound], [&[], &[]]);
/// }
/// for chain in &mut chains {
///     let [left, right] = &mut heard;
///     chain.take([left, right], until);
/// }
/// # Ok(())
/// # }
/// ```
/// Give it back to a thread other than the sound's to drop it: that frees memory.
pub struct DirectChain {
    memory: Memory,
    cover: Cover,
    gain: Gain,
    rate: u32,
    played: Single,
    /// The number of the last block.
    last: u64,
    /// Its frames, as long as it was not taken.
    pending: Option<usize>,
    /// It was given to the plug-ins.
    is_handed: bool,
    /// The plug-ins' own delay.
    own: usize,
    patience: Patience,
}

impl DirectChain {
    /// Enters by `door`, which another program opened. There is one at a time,
    /// and one that ended, however that was, makes room for the next.
    ///
    /// # Errors
    ///
    /// Fails when there is one already, and when the door is not there (any
    /// more).
    pub fn enter(door: &Door) -> Result<Self, HostError> {
        let memory = Memory::open(door).map_err(HostError::door)?;
        if !memory.claim().map_err(HostError::door)? {
            return Err(HostError::door("somebody else is in it"));
        }
        let longest = door.rate as usize;
        let quantum = || vec![0.0; door.frames];
        let last = memory.sound(Sound::Newest).load(Ordering::Acquire);
        let mut chain = Self {
            cover: Cover::new(longest + door.frames),
            gain: Gain::default(),
            rate: door.rate,
            played: [quantum(), quantum()],
            last,
            pending: None,
            is_handed: false,
            own: 0,
            patience: Patience::new(door.rate as usize / door.frames),
            memory,
        };
        chain.own = chain.told_delay();
        Ok(chain)
    }

    /// What the dry sound is multiplied by where it stands in for the plug-ins: 1
    /// until this is called, 0 is silence. A microphone without its filter may
    /// howl at the level it has with it. Where the plug-ins are switched off
    /// ([`Keeper::set_on`](crate::Keeper::set_on)) the dry sound is heard as it is.
    pub fn stand_in_at(&mut self, level: f64) {
        self.cover.stand_in_at(level);
    }

    /// The plug-ins' own delay in frames, which is all there is.
    #[must_use]
    pub fn latency(&self) -> usize {
        self.own
    }

    /// Hands the next block to the plug-ins, and does not wait. `key` is for their
    /// second input, if the door has one. A block longer than the door's is not
    /// for them: of it there is the dry sound.
    pub fn hand(&mut self, sound: [&[f64]; 2], key: [&[f64]; 2]) {
        // One that nobody took is gone.
        let frames = sound[0].len().min(sound[1].len());
        let sound = sound.map(|channel| &channel[..frames]);
        self.cover.push(sound);
        self.pending = Some(frames);
        self.is_handed = (1..=self.memory.frames()).contains(&frames) && {
            self.last += 1;
            let is_handed = self.memory.hand(self.last, sound, key);
            self.memory.ring();
            is_handed
        };
    }

    /// Waits for the block that was handed over last until the moment `until`, and
    /// not any longer whatever the plug-ins do. `heard` is as long as that
    /// block was; without one there is silence.
    ///
    /// It waits without sleeping, as a sleep may be longer than the block.
    pub fn take(&mut self, heard: [&mut [f64]; 2], until: Instant) {
        let Some(frames) = self.pending.take() else {
            return heard.into_iter().for_each(|channel| channel.fill(0.0));
        };
        // Nothing is heard of it, so nothing changes by it either.
        if frames == 0 {
            return;
        }
        let is_wanted = self.memory.keeps(Keeps::Off).load(Ordering::Relaxed) == 0;
        let is_there = self.is_handed && self.come(until);
        if !is_there {
            self.own = self.told_delay();
            if is_wanted {
                self.count(Sound::Dry);
            }
        }
        let [left, right] = &self.played;
        let plugins = is_there.then(|| [&left[..frames], &right[..frames]]);
        // The dry sound waits for the end of its block, that of a live chain for
        // the beginning of the next one.
        let way = self.own + frames;
        let energy = self.cover.hear(plugins, is_wanted, way, heard);
        let gain = self.gain.add(energy, frames, f64::from(self.rate));
        let gain = gain.unwrap_or(f64::NAN).to_bits();
        self.memory
            .sound(Sound::Gain)
            .store(gain, Ordering::Relaxed);
    }

    /// Forgets the sound before now, as at a jump. The plug-ins are not started
    /// again, which would take them out for longer: what they still have from
    /// before is not heard.
    pub fn restart(&mut self) {
        self.cover.restart(0);
        self.pending = None;
    }

    /// Waits for the block, and says whether it is sound that can be heard.
    fn come(&mut self, until: Instant) -> bool {
        let Some(back) = self.wait(until) else {
            (self.memory.sound(Sound::GivenUp)).store(self.last, Ordering::Release);
            self.count(Sound::Missed);
            self.patience.missed();
            return false;
        };
        if !back.is_sound {
            return false;
        }
        // No more than the dry sound can wait for.
        let own = usize::try_from(back.latency).unwrap_or(usize::MAX);
        self.own = own.min(self.rate as usize);
        let is_filled = back.since == ALWAYS || back.since >= back.latency;
        is_filled && self.patience.came()
    }

    fn wait(&mut self, until: Instant) -> Option<Back> {
        loop {
            for _ in 0..LOOKS {
                let [left, right] = &mut self.played;
                let back = self.memory.take(self.last, [left, right]);
                if back.is_some() {
                    return back;
                }
                std::hint::spin_loop();
            }
            if Instant::now() >= until {
                return None;
            }
        }
    }

    fn told_delay(&self) -> usize {
        let told = self.memory.keeps(Keeps::Latency).load(Ordering::Relaxed);
        usize::try_from(told)
            .unwrap_or(usize::MAX)
            .min(self.rate as usize)
    }

    fn count(&self, word: Sound) {
        self.memory.sound(word).fetch_add(1, Ordering::Relaxed);
    }
}

/// How long plug-ins that were late are left out. Once in a while costs the one
/// block; again within a second costs more each time.
struct Patience {
    /// The blocks of a second.
    second: usize,
    /// So many blocks were left out the last time, and so many still are.
    rest: usize,
    left: usize,
    /// Blocks heard since.
    well: usize,
}

impl Patience {
    /// The first time that is more than the one block.
    const FIRST: usize = 8;

    fn new(second: usize) -> Self {
        Self {
            second,
            rest: 0,
            left: 0,
            well: second,
        }
    }

    fn missed(&mut self) {
        // Still late, not late again.
        if self.left > 0 {
            self.left = self.rest;
            return;
        }
        self.rest = if self.well >= self.second {
            0
        } else {
            (2 * self.rest).clamp(Self::FIRST, self.second.max(Self::FIRST))
        };
        (self.left, self.well) = (self.rest, 0);
    }

    /// A block came in time: whether it is heard.
    fn came(&mut self) -> bool {
        let is_heard = self.left == 0;
        if is_heard {
            self.well = self.well.saturating_add(1);
        } else {
            self.left -= 1;
        }
        is_heard
    }
}

impl Beside for DirectChain {
    fn latency(&self) -> usize {
        Self::latency(self)
    }

    fn hand(&mut self, sound: [&[f64]; 2], key: [&[f64]; 2]) {
        Self::hand(self, sound, key);
    }

    fn take(&mut self, heard: [&mut [f64]; 2], until: Instant) {
        Self::take(self, heard, until);
    }

    fn restart(&mut self) {
        Self::restart(self);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn who_is_late_again_and_again_is_left_out_for_longer() {
        let mut patience = Patience::new(100);
        // Blocks left out after one that was late, when `heard` came before it.
        let mut left_out = |heard: usize| {
            for _ in 0..heard {
                assert!(patience.came());
            }
            patience.missed();
            (0..1000).position(|_| patience.came()).inspect(|_| {
                // That one is counted below as the first one heard.
                patience.well = 0;
            })
        };
        assert_eq!(left_out(0), Some(0), "once in a while");
        let waits = [99, 0, 5, 99, 1, 1].map(&mut left_out);
        assert_eq!(waits, [8, 16, 32, 64, 100, 100].map(Some));
        assert_eq!(left_out(100), Some(0), "a second without is well again");
        assert_eq!(left_out(3), Some(8));
    }

    #[test]
    fn who_misses_many_in_a_row_rests_once_from_the_last_one_on() {
        let mut patience = Patience::new(100);
        for _ in 0..50 {
            patience.missed();
        }
        let heard: Vec<bool> = (0..10).map(|_| patience.came()).collect();
        assert_eq!(heard.iter().filter(|heard| !**heard).count(), 8);
        assert!(heard[8] && heard[9]);
    }
}
