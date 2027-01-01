//! The half of a chain within the block that the sound runs through.

use std::sync::atomic::Ordering;
#[cfg(test)]
use std::time::Duration;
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
/// let direct = Direct {
///     rate,
///     frames,
///     key: None,
///     off: vec![],
///     names: vec![],
///     room: Room::default(),
///     variables: vec![],
/// };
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
    /// As the keeper told it last.
    told: usize,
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
            told: 0,
            patience: Patience::new(door.rate as usize / door.frames),
            memory,
        };
        chain.told = chain.told_delay();
        chain.own = chain.told;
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
        self.is_handed = frames != 0 && {
            self.last += 1;
            let is_handed = self.memory.hand(self.last, sound, key);
            self.memory.ring();
            is_handed
        };
    }

    /// Waits for the block that was handed over last until the moment `until`, and
    /// not any longer whatever the plug-ins do. `heard` is as long as that
    /// block was; what is longer is silent, and all of it without a block.
    ///
    /// It waits without sleeping, as a sleep may be longer than the block.
    pub fn take(&mut self, heard: [&mut [f64]; 2], until: Instant) {
        let block = self.pending.take().unwrap_or(0);
        let heard = heard.map(|channel| {
            let (block, rest) = channel.split_at_mut(block.min(channel.len()));
            rest.fill(0.0);
            block
        });
        let frames = heard[0].len().min(heard[1].len());
        // Nothing is heard of it, so nothing changes by it either.
        if frames == 0 {
            return;
        }
        let is_wanted = self.memory.keeps(Keeps::Off).load(Ordering::Relaxed) == 0;
        let is_there = self.is_handed && self.come(until);
        if !is_there {
            // What the keeper knows of a new start counts until the plug-ins say
            // it themselves.
            let told = self.told_delay();
            if told != self.told {
                (self.told, self.own) = (told, told);
            }
            if is_wanted {
                self.count(Sound::Dry);
            }
        }
        let [left, right] = &self.played;
        let plugins = is_there.then(|| [&left[..frames], &right[..frames]]);
        // The dry sound waits for the end of its block, that of a live chain for
        // the beginning of the next one.
        let way = self.own + block;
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
            if self.is_unsettled() {
                return false;
            }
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
        let own = own.min(self.rate as usize);
        // The dry sound goes to the new place first, without a step.
        if std::mem::replace(&mut self.own, own) != own {
            return false;
        }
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
            if Instant::now() >= until || self.is_unsettled() {
                return None;
            }
        }
    }

    /// The plug-ins do not run just now, or start again.
    fn is_unsettled(&self) -> bool {
        self.memory.keeps(Keeps::Unsettled).load(Ordering::Acquire) != 0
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
    use super::super::memory::{self, Plugins};
    use super::*;

    const FRAMES: usize = 64;

    /// The sound's half with plug-ins that are made up: half as loud, and as late
    /// as they are told.
    struct Rig {
        _path: tempfile::TempPath,
        chain: DirectChain,
        plugins: Memory,
        /// The frames so far, and the blocks.
        frame: usize,
        number: u64,
    }

    /// A tone, so that every step in it is seen.
    fn tone(frame: usize) -> f64 {
        (frame as f64 * 0.01).sin()
    }

    impl Rig {
        fn new(latency: u64) -> Self {
            let path = memory::create(FRAMES, false).expect("a file");
            let door = Door {
                file: path.to_path_buf(),
                rate: 48_000,
                frames: FRAMES,
                has_key: false,
            };
            let plugins = Memory::open(&door).expect("it is there");
            plugins
                .keeps(Keeps::Latency)
                .store(latency, Ordering::Relaxed);
            Self {
                _path: path,
                chain: DirectChain::enter(&door).expect("nobody is in it"),
                plugins,
                frame: 0,
                number: 0,
            }
        }

        fn hand(&mut self, frames: usize) {
            let sound: Vec<f64> = (self.frame..self.frame + frames).map(tone).collect();
            self.chain.hand([&sound, &sound], [&[], &[]]);
            self.frame += frames;
            self.number += 1;
        }

        fn take(&mut self, frames: usize, patience: Duration) -> Vec<f64> {
            let mut heard = [vec![9.0; frames], vec![9.0; frames]];
            let [left, right] = &mut heard;
            self.chain.take([left, right], Instant::now() + patience);
            let [left, right] = heard;
            assert_eq!(left, right);
            left
        }

        /// A block that the plug-ins gave back in time, as late as `latency`.
        fn block(&mut self, latency: u64, since: u64) -> Vec<f64> {
            self.hand(FRAMES);
            let first = self.frame - FRAMES;
            let due = |frame: usize| frame.checked_sub(latency as usize).map_or(0.0, tone);
            let side: Vec<f32> = (first..first + FRAMES)
                .map(|frame| (due(frame) / 2.0) as f32)
                .collect();
            let back = Back {
                is_sound: true,
                latency,
                since,
            };
            self.plugins.give(self.number, back, &[side.clone(), side]);
            self.take(FRAMES, Duration::ZERO)
        }

        fn said(&self, word: Sound) -> u64 {
            self.plugins.sound(word).load(Ordering::Relaxed)
        }

        fn unsettle(&self, is_unsettled: bool) {
            let word = self.plugins.keeps(Keeps::Unsettled);
            word.store(is_unsettled.into(), Ordering::Release);
        }
    }

    fn largest_step(heard: &[f64]) -> f64 {
        let steps = heard.windows(2).map(|pair| (pair[1] - pair[0]).abs());
        steps.fold(0.0, f64::max)
    }

    /// Whatever way the delay goes, heard or switched off, there is no step:
    /// between the two places lies as much as the whole sound.
    #[test]
    fn another_delay_is_reached_without_a_step() {
        for is_on in [true, false] {
            for (before, after) in [(480, 0), (480, 100), (100, 480), (0, 480)] {
                let mut rig = Rig::new(before);
                let off = rig.plugins.keeps(Keeps::Off);
                off.store(u64::from(!is_on), Ordering::Relaxed);
                let mut heard = Vec::new();
                for _ in 0..20 {
                    heard.extend(rig.block(before, ALWAYS));
                }
                for block in 0..20 {
                    heard.extend(rig.block(after, block * FRAMES as u64));
                }
                // The tone itself has steps of 0.01, and a fade is a block long.
                let step = largest_step(&heard);
                assert!(step < 0.06, "{before} to {after}, on {is_on}: {step}");
                let level = if is_on { 0.5 } else { 1.0 };
                let due = tone(rig.frame - 1 - after as usize) * level;
                let last = heard.last().expect("there is sound");
                assert!((last - due).abs() < 1e-6, "{last}, not {due}");
            }
        }
    }

    /// The keeper knows the delay of a new start before the plug-ins say it.
    #[test]
    fn the_keepers_word_counts_when_it_changes() {
        let mut rig = Rig::new(100);
        rig.block(200, ALWAYS);
        assert_eq!(rig.chain.latency(), 200);
        rig.hand(FRAMES);
        rig.take(FRAMES, Duration::ZERO);
        assert_eq!(rig.chain.latency(), 200, "nothing new was told");
        rig.plugins
            .keeps(Keeps::Latency)
            .store(300, Ordering::Relaxed);
        rig.hand(FRAMES);
        rig.take(FRAMES, Duration::ZERO);
        assert_eq!(rig.chain.latency(), 300);
    }

    #[test]
    fn while_the_plug_ins_start_nobody_waits_and_nothing_is_missed() {
        let mut rig = Rig::new(0);
        let long = Duration::from_secs(20);
        rig.unsettle(true);
        let begun = Instant::now();
        rig.hand(FRAMES);
        rig.take(FRAMES, long);
        assert!(begun.elapsed() < long);
        assert_eq!(rig.said(Sound::Missed), 0);
        assert_eq!(rig.said(Sound::Dry), 1);
        rig.unsettle(false);
        let short = Duration::from_millis(3);
        let begun = Instant::now();
        rig.hand(FRAMES);
        rig.take(FRAMES, short);
        assert!(begun.elapsed() >= short);
        assert_eq!(rig.said(Sound::Missed), 1);
        assert_eq!(rig.said(Sound::GivenUp), 2);
    }

    /// The plug-ins are told of the gap by a number that has no block.
    #[test]
    fn a_block_too_long_for_the_door_has_a_number() {
        let mut rig = Rig::new(0);
        rig.hand(FRAMES + 1);
        assert_eq!(rig.said(Sound::Newest), 1);
        let heard = rig.take(FRAMES + 1, Duration::from_secs(20));
        assert_eq!(heard[FRAMES], tone(FRAMES));
        let mut input = [Vec::with_capacity(99), Vec::with_capacity(99)];
        assert_eq!(rig.plugins.coming(1, &mut input), None);
        rig.hand(0);
        assert_eq!(rig.said(Sound::Newest), 1, "nothing is no gap");
    }

    #[test]
    fn what_is_asked_for_beyond_the_block_is_silent() {
        let mut rig = Rig::new(0);
        rig.hand(FRAMES);
        let heard = rig.take(2 * FRAMES, Duration::ZERO);
        assert_eq!(heard[FRAMES - 1], tone(FRAMES - 1));
        assert_eq!(heard[FRAMES..], [0.0; FRAMES]);
        rig.hand(FRAMES);
        let heard = rig.take(FRAMES / 2, Duration::ZERO);
        assert_eq!(heard[9], tone(FRAMES + 9), "the block's beginning");
        assert_eq!(rig.take(3, Duration::ZERO), [0.0; 3]);
    }

    /// As long as their delay has not filled, what comes of the plug-ins belongs to
    /// something else.
    #[test]
    fn what_was_inside_before_a_gap_is_not_heard() {
        let mut rig = Rig::new(480);
        rig.block(480, ALWAYS);
        rig.block(480, 479);
        let heard = rig.block(480, 479);
        assert_eq!(heard[0], 0.0, "the dry sound is not here yet");
        for _ in 0..20 {
            rig.block(480, 479);
        }
        let heard = rig.block(480, 479);
        assert_eq!(heard[0], tone(rig.frame - FRAMES - 480));
        rig.block(480, 480);
        let heard = rig.block(480, 480);
        assert!((heard[0] - tone(rig.frame - FRAMES - 480) / 2.0).abs() < 1e-6);
    }

    /// A second is the longest delay, and the longest rest.
    #[test]
    fn the_dry_sound_waits_for_a_second_at_most() {
        let mut rig = Rig::new(u64::MAX);
        assert_eq!(rig.chain.latency(), 48_000);
        assert_eq!(rig.chain.patience.second, 750);
        let mut heard = Vec::new();
        for _ in 0..800 {
            rig.hand(FRAMES);
            heard = rig.take(FRAMES, Duration::ZERO);
        }
        for (at, heard) in heard.iter().enumerate() {
            assert_eq!(*heard, tone(rig.frame - FRAMES + at - 48_000));
        }
    }

    #[test]
    fn after_a_restart_nothing_of_before_is_heard() {
        let mut rig = Rig::new(480);
        for _ in 0..20 {
            rig.block(480, ALWAYS);
        }
        rig.hand(FRAMES);
        rig.chain.restart();
        assert_eq!(rig.take(FRAMES, Duration::ZERO), [0.0; FRAMES]);
        for _ in 0..7 {
            rig.hand(FRAMES);
            assert_eq!(rig.take(FRAMES, Duration::ZERO), [0.0; FRAMES]);
        }
    }

    /// A mixer knows it only as something that computes beside the sound thread.
    #[test]
    fn a_mixer_hands_to_it_and_takes_from_it() {
        fn block(chain: &mut impl Beside, sound: f64) -> f64 {
            chain.hand([&[sound; FRAMES]; 2], [&[]; 2]);
            let mut heard = [[9.0; FRAMES]; 2];
            let [left, right] = &mut heard;
            chain.take([left, right], Instant::now());
            heard[1][FRAMES - 1]
        }
        let mut rig = Rig::new(FRAMES as u64);
        assert_eq!(Beside::latency(&rig.chain), FRAMES);
        assert_eq!(block(&mut rig.chain, 0.5), 0.0);
        assert_eq!(block(&mut rig.chain, 0.5), 0.5);
        Beside::restart(&mut rig.chain);
        assert_eq!(block(&mut rig.chain, 0.5), 0.0, "nothing of before");
    }

    /// Plug-ins that hang have all lanes full of what they never did.
    #[test]
    fn after_eight_blocks_nobody_waits_for_who_does_nothing() {
        let mut rig = Rig::new(0);
        for _ in 0..memory::LANES {
            rig.hand(FRAMES);
            rig.take(FRAMES, Duration::ZERO);
        }
        let long = Duration::from_secs(20);
        let begun = Instant::now();
        rig.hand(FRAMES);
        rig.take(FRAMES, long);
        assert!(begun.elapsed() < long);
        assert_eq!(
            rig.plugins
                .plugins(Plugins::Finished)
                .load(Ordering::Relaxed),
            0
        );
    }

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
