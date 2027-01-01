//! What the plug-ins' process does for a chain within the block: its worker takes
//! the blocks straight out of the memory the sound's program writes them into.

use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use plughost_helper::{Done, Source};

use super::memory::{ALWAYS, Back, Keeps, Memory, Plugins, Sound};

/// The program that looks after the plug-ins has no bell, so what it wants of
/// them waits no longer than this while there is no sound.
const LOOK: Duration = Duration::from_millis(5);

pub(super) struct Blocks {
    memory: Memory,
    /// Which of the processes this one is, and whether there was none before it.
    process: u64,
    /// The number of the last block, and of its frames.
    last: u64,
    frames: usize,
    /// When the plug-ins got it.
    begun: Instant,
    /// Frames since the last gap.
    since: u64,
}

impl Blocks {
    pub(super) fn new(memory: Memory) -> Self {
        // The plug-ins' process before this one has been ended.
        let process = memory
            .plugins(Plugins::Process)
            .fetch_add(1, Ordering::AcqRel)
            + 1;
        let last = memory.sound(Sound::Newest).load(Ordering::Acquire);
        // What is older than this one nobody waits for.
        (memory.plugins(Plugins::Finished)).store(last, Ordering::Release);
        Self {
            memory,
            process,
            last,
            frames: 0,
            begun: Instant::now(),
            since: if last == 0 { ALWAYS } else { 0 },
        }
    }

    fn add(&self, word: Plugins, more: u64) {
        self.memory.plugins(word).fetch_add(more, Ordering::Relaxed);
    }

    /// Gives back a block that the plug-ins did not get.
    fn lost(&mut self) {
        self.since = 0;
        let back = Back {
            is_sound: false,
            latency: 0,
            since: 0,
        };
        self.memory.give(self.last, back, &[]);
    }

    fn unusable(&mut self, slot: Option<usize>) {
        let place = slot.map_or(0, |slot| slot as u64 + 1);
        (self.memory.plugins(Plugins::RefusedBy)).store(place, Ordering::Relaxed);
        self.add(Plugins::Unusable, 1);
        self.lost();
    }

    /// One that was ended, but came back from a plug-in once more before that,
    /// must not touch what belongs to the next one.
    fn is_the_one(&self) -> bool {
        (self.memory.plugins(Plugins::Process)).load(Ordering::Acquire) == self.process
    }
}

impl Source for Blocks {
    fn began(&mut self) {
        if self.last != 0 {
            self.since = 0;
        }
        (self.memory.plugins(Plugins::Announced)).store(0, Ordering::Relaxed);
    }

    fn wait(&mut self) {
        let rings = self.memory.rings();
        if self.memory.sound(Sound::Newest).load(Ordering::Acquire) == self.last {
            self.memory.wait(rings, LOOK);
        }
    }

    fn next(&mut self, input: &mut [Vec<f32>]) -> Option<usize> {
        while self.is_the_one()
            && self.last < self.memory.sound(Sound::Newest).load(Ordering::Acquire)
        {
            self.last += 1;
            let is_settled = self.memory.keeps(Keeps::Unsettled).load(Ordering::Acquire) == 0;
            let coming = if is_settled {
                self.memory.coming(self.last, input)
            } else {
                None
            };
            if let Some(frames) = coming {
                (self.frames, self.begun) = (frames, Instant::now());
                return Some(frames);
            }
            self.lost();
        }
        None
    }

    fn done(&mut self, done: Done<'_>) {
        if !self.is_the_one() {
            return;
        }
        let Done::Sound {
            output,
            latency,
            latency_changed,
        } = done
        else {
            let Done::Refused(slot) = done else { return };
            return self.unusable(slot);
        };
        let is_number = |channel: &Vec<f32>| channel[..self.frames].iter().all(|s| s.is_finite());
        if !output.iter().all(is_number) {
            return self.unusable(None);
        }
        let back = Back {
            is_sound: true,
            latency: latency.into(),
            since: self.since,
        };
        self.memory.give(self.last, back, output);
        if self.since != ALWAYS {
            self.since += self.frames as u64;
        }
        let took = u64::try_from(self.begun.elapsed().as_nanos()).unwrap_or(u64::MAX);
        self.add(Plugins::Worked, took);
        (self.memory.plugins(Plugins::Longest)).fetch_max(took, Ordering::Relaxed);
        if self.memory.sound(Sound::GivenUp).load(Ordering::Acquire) >= self.last {
            self.add(Plugins::Late, 1);
        }
        if latency_changed {
            (self.memory.plugins(Plugins::Announced)).store(1, Ordering::Release);
        }
        self.add(Plugins::Done, 1);
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Door, memory};
    use super::*;

    const FRAMES: usize = 4;
    const SOUND: [f64; FRAMES] = [0.5; FRAMES];

    struct Rig {
        path: tempfile::TempPath,
        sound: Memory,
        number: u64,
    }

    impl Rig {
        fn new() -> Self {
            let path = memory::create(FRAMES, false).expect("a file");
            let sound = open(&path);
            Self {
                path,
                sound,
                number: 0,
            }
        }

        /// A process of plug-ins.
        fn blocks(&self) -> Blocks {
            Blocks::new(open(&self.path))
        }

        fn hand(&mut self) {
            self.number += 1;
            assert!((self.sound).hand(self.number, [&SOUND, &SOUND], [&[], &[]]));
        }

        fn back(&self, number: u64) -> Option<Back> {
            let [mut left, mut right] = [[0.0; FRAMES]; 2];
            self.sound.take(number, [&mut left, &mut right])
        }

        fn said(&self, word: Plugins) -> u64 {
            self.sound.plugins(word).load(Ordering::Relaxed)
        }
    }

    fn open(path: &std::path::Path) -> Memory {
        let door = Door {
            file: path.to_path_buf(),
            rate: 48_000,
            frames: FRAMES,
            has_key: false,
        };
        Memory::open(&door).expect("it is there")
    }

    fn next(blocks: &mut Blocks) -> Option<usize> {
        blocks.next(&mut [Vec::with_capacity(FRAMES), Vec::with_capacity(FRAMES)])
    }

    fn done(blocks: &mut Blocks, sample: f32, latency_changed: bool) {
        // The output has room for more than the block, and that is of no account.
        let mut output = [vec![0.25; FRAMES + 1], vec![0.25; FRAMES + 1]];
        (output[0][FRAMES], output[1][FRAMES - 1]) = (f32::NAN, sample);
        blocks.done(Done::Sound {
            output: &output,
            latency: 3,
            latency_changed,
        });
    }

    fn sound(since: u64) -> Option<Back> {
        Some(Back {
            is_sound: true,
            latency: 3,
            since,
        })
    }

    const NONE: Option<Back> = Some(Back {
        is_sound: false,
        latency: 0,
        since: 0,
    });

    #[test]
    fn blocks_are_done_in_their_order_and_counted() {
        let mut rig = Rig::new();
        let mut blocks = rig.blocks();
        blocks.began();
        assert_eq!(next(&mut blocks), None);
        rig.hand();
        rig.hand();
        for number in [1, 2] {
            assert_eq!(next(&mut blocks), Some(FRAMES));
            assert_eq!(rig.back(number), None);
            std::thread::sleep(Duration::from_millis(1));
            done(&mut blocks, 0.0, false);
            assert_eq!(rig.back(number), sound(ALWAYS));
            assert_eq!(rig.said(Plugins::Finished), number);
            assert_eq!(rig.said(Plugins::Done), number);
        }
        assert_eq!(next(&mut blocks), None);
        let longest = rig.said(Plugins::Longest);
        assert!(longest >= 1_000_000 && longest < rig.said(Plugins::Worked));
        assert_eq!(rig.said(Plugins::Late), 0);
        assert_eq!(rig.said(Plugins::Unusable), 0);
    }

    #[test]
    fn what_nobody_waited_for_was_late() {
        let mut rig = Rig::new();
        let mut blocks = rig.blocks();
        rig.hand();
        rig.hand();
        rig.sound.sound(Sound::GivenUp).store(1, Ordering::Release);
        for _ in 0..2 {
            next(&mut blocks);
            done(&mut blocks, 0.0, false);
        }
        assert_eq!(rig.said(Plugins::Late), 1);
    }

    #[test]
    fn what_is_refused_or_no_number_comes_back_without_sound() {
        let mut rig = Rig::new();
        let mut blocks = rig.blocks();
        for number in 1..=4 {
            rig.hand();
            next(&mut blocks);
            match number {
                1 => blocks.done(Done::Refused(Some(1))),
                2 => blocks.done(Done::Refused(None)),
                3 => done(&mut blocks, f32::NAN, false),
                _ => done(&mut blocks, 0.0, false),
            }
            let by = rig.said(Plugins::RefusedBy);
            assert_eq!(by, if number == 1 { 2 } else { 0 });
            assert_eq!(rig.said(Plugins::Unusable), number.min(3));
            let expected = if number == 4 { sound(0) } else { NONE };
            assert_eq!(rig.back(number), expected);
        }
    }

    /// The frames since a gap are counted, so that the other side knows when the
    /// plug-ins' delay has filled.
    #[test]
    fn while_they_are_unsettled_the_plug_ins_get_nothing() {
        let mut rig = Rig::new();
        let mut blocks = rig.blocks();
        rig.sound
            .keeps(Keeps::Unsettled)
            .store(1, Ordering::Release);
        rig.hand();
        assert_eq!(next(&mut blocks), None);
        assert_eq!(rig.back(1), NONE);
        rig.sound
            .keeps(Keeps::Unsettled)
            .store(0, Ordering::Release);
        for since in [0, 4, 8] {
            rig.hand();
            next(&mut blocks);
            done(&mut blocks, 0.0, false);
            assert_eq!(rig.back(rig.number), sound(since));
        }
        // Started from the beginning.
        blocks.began();
        rig.hand();
        next(&mut blocks);
        done(&mut blocks, 0.0, false);
        assert_eq!(rig.back(rig.number), sound(0));
    }

    #[test]
    fn another_delay_is_announced_until_they_start_with_it() {
        let mut rig = Rig::new();
        let mut blocks = rig.blocks();
        rig.hand();
        next(&mut blocks);
        done(&mut blocks, 0.0, true);
        assert_eq!(rig.said(Plugins::Announced), 1);
        blocks.began();
        assert_eq!(rig.said(Plugins::Announced), 0);
    }

    /// The new process takes what comes from now on, and the one before it, if it
    /// is still there, touches nothing.
    #[test]
    fn a_new_process_takes_the_place_of_the_one_before() {
        let mut rig = Rig::new();
        let mut old = rig.blocks();
        rig.hand();
        next(&mut old);
        let mut new = rig.blocks();
        assert_eq!(rig.said(Plugins::Finished), 1, "nobody waits for that one");
        done(&mut old, 0.0, false);
        assert_eq!(rig.back(1), None);
        rig.hand();
        assert_eq!(next(&mut old), None);
        assert_eq!(next(&mut new), Some(FRAMES));
        done(&mut new, 0.0, false);
        assert_eq!(rig.back(2), sound(0), "it has nothing of what was before");
    }

    #[test]
    fn it_sleeps_only_while_there_is_nothing() {
        let mut rig = Rig::new();
        let mut blocks = rig.blocks();
        let begun = Instant::now();
        for _ in 0..3 {
            blocks.wait();
        }
        assert!(begun.elapsed() >= LOOK);
        rig.hand();
        rig.sound.ring();
        let begun = Instant::now();
        for _ in 0..1000 {
            blocks.wait();
        }
        assert!(begun.elapsed() < 500 * LOOK, "a block is there");
    }
}
