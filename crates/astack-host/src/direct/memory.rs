//! The memory that three programs share for one chain within the block: the one
//! with the sound, the plug-ins' process, and the one that looks after it.
//!
//! Block `n` travels in lane `n % LANES`. The sound's program writes it there and
//! then its number; the plug-ins' process writes what came of it into the same
//! lane, and the number again. So each lane belongs to one of the two at a time.
//! Every other word has one program that writes it, which its name here says.

use std::fs::{File, OpenOptions, TryLockError};
use std::io::{self, Write as _};
use std::ops::Deref;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use memmap2::{MmapOptions, MmapRaw};

use super::Door;
use super::bell::Bell;
use crate::rack::{PAGE, memory_folder};

/// The plug-ins may be so many blocks late before one of them is lost.
pub(super) const LANES: u64 = 8;

/// Words that different programs write do not share a line of the processors'
/// memory, nor two that are fetched together.
const APART: usize = 16;
/// The words before the first lane.
const HEAD: usize = 4 * APART;

/// What the sound's program writes.
#[derive(Clone, Copy)]
#[repr(usize)]
pub(crate) enum Sound {
    /// The number of the newest block.
    Newest,
    /// The last one it did not wait for any longer.
    GivenUp,
    /// Blocks heard without the plug-ins because they were not done in time.
    Missed,
    /// Blocks heard without them for whatever reason, although they were wanted.
    Dry,
    /// The gain of the chain in dB, as the bits of the number.
    Gain,
}

/// What the plug-ins' process writes.
#[derive(Clone, Copy)]
#[repr(usize)]
pub(crate) enum Plugins {
    /// Counts the processes: only the newest one writes here.
    Process = APART,
    /// The number of the last block that is done with.
    Finished,
    /// Blocks that the plug-ins worked on.
    Done,
    /// Those that were done only when nobody waited any more.
    Late,
    /// How long they worked, and the longest on one block, in ns.
    Worked,
    Longest,
    /// Blocks that they refused, or gave back as what cannot be heard, and the
    /// place of the plug-in that refused the last one, from 1; 0 is unknown.
    Unusable,
    RefusedBy,
    /// A plug-in announced another delay.
    Announced,
}

/// What the program writes that looks after the plug-ins.
#[derive(Clone, Copy)]
#[repr(usize)]
pub(crate) enum Keeps {
    /// The plug-ins do not run, or start from the beginning just now: they get
    /// no sound, and nobody waits for them.
    Unsettled = 2 * APART,
    /// The plug-ins are not wanted.
    Off,
    /// The way through them in frames, until they say it themselves.
    Latency,
}

/// Where the bell is ([`Bell`]).
const BELL: usize = 3 * APART;

// The words of a lane.
/// The number of the block that was handed over.
const HANDED: usize = 0;
const FRAMES: usize = 1;
// A line of its own again: these come from the other side.
const BACK: usize = 8;
const DONE: usize = BACK;
const IS_SOUND: usize = BACK + 1;
const LATENCY: usize = BACK + 2;
/// How many frames the plug-ins had before this block without a gap
/// ([`ALWAYS`]: all there were).
const SINCE: usize = BACK + 3;
/// Where the sound begins: a word for each frame, first there, then the second
/// input if there is one, then back.
const SOUND: usize = 16;

/// For [`Back::since`].
pub(super) const ALWAYS: u64 = u64::MAX;

/// What came of a block, apart from its sound.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Back {
    /// There is sound of it.
    pub(super) is_sound: bool,
    /// The plug-ins' own delay in frames.
    pub(super) latency: u64,
    /// So many frames came to the plug-ins before this block without a gap.
    /// What they have inside is of something else until this is as much as their
    /// own delay.
    pub(super) since: u64,
}

pub(crate) struct Memory {
    map: MmapRaw,
    frames: usize,
    has_key: bool,
    bell: Bell,
    /// Keeps the file locked, for the one program with the sound.
    file: File,
    /// The file goes with this, in the program that made it. After the others
    /// here, as it is open until then.
    path: Option<Made>,
}

impl Drop for Memory {
    fn drop(&mut self) {
        // Closing the file is not enough: a process that this program starts just
        // now has it open too, until it is another program.
        let _ = self.file.unlock();
    }
}

fn lane_words(frames: usize, has_key: bool) -> usize {
    let words = SOUND + (2 + usize::from(has_key)) * frames;
    // So that the next one begins on a line of its own.
    words.next_multiple_of(APART)
}

fn bytes(frames: usize, has_key: bool) -> u64 {
    8 * (HEAD + LANES as usize * lane_words(frames, has_key)) as u64
}

/// Opens the file as one that is only ever in the memory, as far as the system
/// knows such files.
fn options() -> OpenOptions {
    let mut options = File::options();
    options.read(true).write(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt as _;
        options.attributes(windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_TEMPORARY.0);
    }
    options
}

/// Beside each file of a door lies an empty one, which the program that made both
/// keeps locked as long as it lives. Linux and Wine do not see each other's locks:
/// a program under Wine must not make its doors in the folder of those of Linux.
const GUARD: &str = "astack-guard-";
const DOOR: &str = "astack-door-";

/// The file of a door, which goes with this.
pub(super) struct Made {
    door: PathBuf,
    guard: PathBuf,
    lock: File,
}

impl Drop for Made {
    fn drop(&mut self) {
        remove(&self.door, &self.guard);
        // As with the file of the door, so that the next one can do it at once.
        let _ = self.lock.unlock();
    }
}

impl Deref for Made {
    type Target = Path;

    fn deref(&self) -> &Path {
        &self.door
    }
}

/// Makes the file of a door, and clears away those of programs that were killed.
pub(super) fn create(frames: usize, has_key: bool) -> io::Result<Made> {
    let folder = memory_folder();
    clear_away(&folder);
    create_in(&folder, bytes(frames, has_key))
}

/// The file is written as a whole: one that has no room would only be found out by
/// the sound, which such a file would end the program of.
fn create_in(folder: &Path, size: u64) -> io::Result<Made> {
    let (lock, guard) = tempfile::Builder::new()
        .prefix(GUARD)
        .make_in(folder, |path| {
            let file = options().create_new(true).open(path)?;
            match locks(&file, path) {
                Ok(true) => Ok(file),
                // Then it is tried with another name.
                Ok(false) => Err(io::ErrorKind::AlreadyExists.into()),
                Err(error) => {
                    let _ = std::fs::remove_file(path);
                    Err(error)
                }
            }
        })?
        .into_parts();
    let door = door_of(&guard).ok_or_else(|| io::Error::other("its name"))?;
    let made = Made {
        door,
        guard: guard.keep()?,
        lock,
    };
    let mut file = options().create_new(true).open(&made.door)?;
    file.write_all(&vec![0; usize::try_from(size).map_err(io::Error::other)?])?;
    Ok(made)
}

/// Locks a guard that was just made. False when somebody else took it for a dead
/// one's before that, and has cleared it away or is about to.
fn locks(guard: &File, path: &Path) -> io::Result<bool> {
    match guard.try_lock() {
        Ok(()) => Ok(path.exists()),
        Err(TryLockError::WouldBlock) => Ok(false),
        Err(TryLockError::Error(error)) => Err(error),
    }
}

/// Removes the file of a door and then its guard. While the first cannot be
/// removed, as Windows does not when somebody has it still, the guard stays too,
/// for the next time.
fn remove(door: &Path, guard: &Path) {
    let is_gone = match std::fs::remove_file(door) {
        Ok(()) => true,
        Err(error) => error.kind() == io::ErrorKind::NotFound,
    };
    if is_gone {
        let _ = std::fs::remove_file(guard);
    }
}

/// The file of the door that is guarded by this one, if it is such a file.
fn door_of(guard: &Path) -> Option<PathBuf> {
    let name = guard.file_name()?.to_str()?.strip_prefix(GUARD)?;
    Some(guard.with_file_name(format!("{DOOR}{name}")))
}

/// Removes the files of programs that do not live any more, but for those of other
/// users.
fn clear_away(folder: &Path) {
    for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
        let guard = entry.path();
        let Some(door) = door_of(&guard) else {
            continue;
        };
        let Ok(lock) = options().open(&guard) else {
            continue;
        };
        if lock.try_lock().is_ok() {
            remove(&door, &guard);
        }
    }
}

impl Memory {
    pub(super) fn open(door: &Door) -> io::Result<Self> {
        let (frames, has_key) = (door.frames, door.has_key);
        let file = options().open(&door.file)?;
        if file.metadata()?.len() != bytes(frames, has_key) {
            return Err(io::Error::other("the file for the sound has another size"));
        }
        let map = MmapOptions::new().map_raw(&file)?;
        let memory = Self {
            map,
            frames,
            has_key,
            bell: Bell::new(&door.file)?,
            file,
            path: None,
        };
        // The system gives the memory at the first use. That is now, and not
        // when the sound comes.
        for word in memory.words().iter().step_by(PAGE) {
            word.fetch_add(0, Ordering::Relaxed);
        }
        Ok(memory)
    }

    /// Keeps the file until the end, and no longer.
    pub(super) fn keep(mut self, path: Made) -> Self {
        self.path = Some(path);
        self
    }

    /// Makes this the one program with the sound. False when there is one.
    pub(super) fn claim(&self) -> io::Result<bool> {
        match self.file.try_lock() {
            Ok(()) => Ok(true),
            Err(TryLockError::WouldBlock) => Ok(false),
            Err(TryLockError::Error(error)) => Err(error),
        }
    }

    fn words(&self) -> &[AtomicU64] {
        let (first, bytes) = (self.map.as_mut_ptr(), self.map.len());
        // SAFETY: a mapping begins with a page, so its words are aligned, lives
        // as long as `self` and may be written. Only this type touches the file,
        // in every program and by these atomics alone (and the bell by one of
        // half the size, in a word of its own); its name is known to nobody
        // else, and nobody cuts it off.
        #[allow(unsafe_code)]
        unsafe {
            std::slice::from_raw_parts(first.cast::<AtomicU64>(), bytes / 8)
        }
    }

    pub(crate) fn sound(&self, word: Sound) -> &AtomicU64 {
        &self.words()[word as usize]
    }

    pub(crate) fn plugins(&self, word: Plugins) -> &AtomicU64 {
        &self.words()[word as usize]
    }

    pub(crate) fn keeps(&self, word: Keeps) -> &AtomicU64 {
        &self.words()[word as usize]
    }

    /// Wakes the plug-ins' process.
    pub(super) fn ring(&self) {
        self.bell.ring(&self.words()[BELL]);
    }

    /// How often it was rung so far.
    pub(super) fn rings(&self) -> u64 {
        self.words()[BELL].load(Ordering::Acquire)
    }

    /// Sleeps until it is rung, unless that was done since `rings`, and no longer
    /// than `longest`.
    pub(super) fn wait(&self, rings: u64, longest: Duration) {
        self.bell.wait(&self.words()[BELL], rings, longest);
    }

    fn lane(&self, number: u64) -> &[AtomicU64] {
        let words = lane_words(self.frames, self.has_key);
        let from = HEAD + (number % LANES) as usize * words;
        &self.words()[from..from + words]
    }

    /// Hands block `number` over; they are counted from 1. False when it is
    /// longer than a lane, or the plug-ins are so far behind that there is no
    /// room: then this one is lost to them, and they are told so by its number.
    pub(super) fn hand(&self, number: u64, sound: [&[f64]; 2], key: [&[f64]; 2]) -> bool {
        let lane = self.lane(number);
        let frames = sound[0].len();
        let is_free = self.plugins(Plugins::Finished).load(Ordering::Acquire) + LANES >= number;
        let is_taken = is_free && frames <= self.frames;
        if is_taken {
            write(&lane[SOUND..SOUND + frames], sound);
            if self.has_key {
                write(
                    &lane[SOUND + self.frames..SOUND + self.frames + frames],
                    key,
                );
            }
            lane[FRAMES].store(frames as u64, Ordering::Relaxed);
            lane[HANDED].store(number, Ordering::Release);
        }
        self.sound(Sound::Newest).store(number, Ordering::Release);
        is_taken
    }

    /// The plug-ins' process takes block `number` and says how long it is.
    /// Nothing when it was lost.
    pub(super) fn coming(&self, number: u64, input: &mut [Vec<f32>]) -> Option<usize> {
        let lane = self.lane(number);
        if lane[HANDED].load(Ordering::Acquire) != number {
            return None;
        }
        let frames = usize::try_from(lane[FRAMES].load(Ordering::Relaxed)).ok()?;
        // They have the room, so this takes no memory.
        let fits = |channel: &Vec<f32>| channel.capacity() >= frames;
        if !(1..=self.frames).contains(&frames) || !input.iter().all(fits) {
            return None;
        }
        input
            .iter_mut()
            .for_each(|channel| channel.resize(frames, 0.0));
        for ([left, right], pair) in input.as_chunks_mut().0.iter_mut().zip(0..) {
            let from = SOUND + pair * self.frames;
            for ((word, left), right) in lane[from..from + frames].iter().zip(left).zip(right) {
                [*left, *right] = frame(word);
            }
        }
        Some(frames)
    }

    /// The plug-ins' process gives back what came of block `number`, in the
    /// order of their numbers.
    pub(super) fn give(&self, number: u64, back: Back, output: &[Vec<f32>]) {
        let lane = self.lane(number);
        if let ([left, right], true) = (output, back.is_sound) {
            let words = &lane[self.back_at()..];
            for ((word, left), right) in words.iter().zip(left).zip(right) {
                word.store(bits([*left, *right]), Ordering::Relaxed);
            }
        }
        lane[IS_SOUND].store(u64::from(back.is_sound), Ordering::Relaxed);
        lane[LATENCY].store(back.latency, Ordering::Relaxed);
        lane[SINCE].store(back.since, Ordering::Relaxed);
        lane[DONE].store(number, Ordering::Release);
        (self.plugins(Plugins::Finished)).store(number, Ordering::Release);
    }

    fn back_at(&self) -> usize {
        SOUND + (1 + usize::from(self.has_key)) * self.frames
    }

    /// What came of block `number`, with its sound in `sound`; nothing while it
    /// is not done.
    pub(super) fn take(&self, number: u64, sound: [&mut [f32]; 2]) -> Option<Back> {
        let lane = self.lane(number);
        if lane[DONE].load(Ordering::Acquire) != number {
            return None;
        }
        let back = Back {
            is_sound: lane[IS_SOUND].load(Ordering::Relaxed) == 1,
            latency: lane[LATENCY].load(Ordering::Relaxed),
            since: lane[SINCE].load(Ordering::Relaxed),
        };
        if back.is_sound {
            let [left, right] = sound;
            let words = &lane[self.back_at()..];
            for ((word, left), right) in words.iter().zip(left).zip(right) {
                [*left, *right] = frame(word);
            }
        }
        Some(back)
    }
}

/// A frame is one word: left in its lower half, right in the upper one.
fn bits([left, right]: [f32; 2]) -> u64 {
    u64::from(left.to_bits()) | u64::from(right.to_bits()) << 32
}

fn frame(word: &AtomicU64) -> [f32; 2] {
    let bits = word.load(Ordering::Relaxed);
    [
        f32::from_bits(bits as u32),
        f32::from_bits((bits >> 32) as u32),
    ]
}

/// Writes all of `words`; where there is no sound, silence.
fn write(words: &[AtomicU64], sides: [&[f64]; 2]) {
    let [left, right] = sides.map(|side| side.iter().chain(std::iter::repeat(&0.0)));
    for (word, (left, right)) in words.iter().zip(left.zip(right)) {
        word.store(bits([*left as f32, *right as f32]), Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    const FRAMES: usize = 4;

    /// Two programs' views of one door.
    fn both(has_key: bool) -> (Made, Memory, Memory) {
        let path = create(FRAMES, has_key).expect("a file");
        let door = Door {
            file: path.to_path_buf(),
            rate: 48_000,
            frames: FRAMES,
            has_key,
        };
        let open = || Memory::open(&door).expect("it is there");
        (path, open(), open())
    }

    fn back(since: u64) -> Back {
        Back {
            is_sound: true,
            latency: 7,
            since,
        }
    }

    fn room(channels: usize) -> Vec<Vec<f32>> {
        // Not by cloning, which leaves the room behind.
        (0..channels).map(|_| Vec::with_capacity(FRAMES)).collect()
    }

    #[test]
    fn a_block_goes_there_with_its_key_and_comes_back() {
        for has_key in [false, true] {
            let (_path, sound, plugins) = both(has_key);
            let block = [&[1.0, 2.0, 3.0][..], &[-1.0, -2.0, -3.0]];
            let key = [&[0.1, 0.2, 0.3][..], &[0.4, 0.5, 0.6]];
            assert!(sound.hand(1, block, key));
            assert_eq!(sound.sound(Sound::Newest).load(Ordering::Relaxed), 1);

            let mut input = room(if has_key { 4 } else { 2 });
            assert_eq!(plugins.coming(1, &mut input), Some(3));
            assert_eq!(input[0], [1.0, 2.0, 3.0]);
            assert_eq!(input[1], [-1.0, -2.0, -3.0]);
            if has_key {
                assert_eq!(input[2], [0.1, 0.2, 0.3]);
                assert_eq!(input[3], [0.4, 0.5, 0.6]);
            }

            let [mut left, mut right] = [[0.0; 3]; 2];
            assert_eq!(sound.take(1, [&mut left, &mut right]), None, "not yet");
            let output = [vec![4.0, 5.0, 6.0, 9.0], vec![7.0, 8.0, 9.0, 9.0]];
            plugins.give(1, back(5), &output);
            assert_eq!(sound.take(1, [&mut left, &mut right]), Some(back(5)));
            assert_eq!([left, right], [[4.0, 5.0, 6.0], [7.0, 8.0, 9.0]]);
            // What was handed over is still as it was: each way has a place.
            assert_eq!(plugins.coming(1, &mut input), Some(3));
            assert_eq!(input[0], [1.0, 2.0, 3.0]);
        }
    }

    /// Words that different programs write lie apart, and nothing twice.
    #[test]
    fn everything_has_its_place() {
        let heads = [
            Sound::Newest as usize,
            Plugins::Process as usize,
            Keeps::Unsettled as usize,
            BELL,
        ];
        assert_eq!(heads, [0, 16, 32, 48]);
        assert_eq!([DONE, IS_SOUND, LATENCY, SINCE], [8, 9, 10, 11]);
        // Two channels there and back, and the second input.
        assert_eq!(lane_words(FRAMES, false), 16 + 16);
        assert_eq!(lane_words(128, false), 16 + 2 * 128);
        assert_eq!(lane_words(128, true), 16 + 3 * 128);
        assert_eq!(bytes(128, true), 8 * (64 + 8 * 400));
        let (_path, sound, _) = both(true);
        let words = sound.words().len() as u64;
        assert!(8 * words >= bytes(FRAMES, true) && words < 9999, "{words}");
    }

    #[test]
    fn who_waits_sleeps_until_it_is_rung() {
        let (_path, sound, plugins) = both(false);
        let long = Duration::from_millis(50);
        let begun = Instant::now();
        // The system may wake it for nothing, but not as often as this.
        for _ in 0..3 {
            plugins.wait(plugins.rings(), long);
        }
        assert!(begun.elapsed() >= long);
        let before = plugins.rings();
        sound.ring();
        let begun = Instant::now();
        plugins.wait(before, Duration::from_secs(20));
        assert!(begun.elapsed() < Duration::from_secs(10), "it was rung");
    }

    /// What is not given is silence, not what was there eight blocks ago.
    #[test]
    fn a_key_that_is_too_short_goes_on_in_silence() {
        let (_path, sound, plugins) = both(true);
        let block = [1.0; FRAMES];
        for (number, key) in [
            (1, &block[..]),
            (1 + LANES, &block[..2]),
            (1 + 2 * LANES, &[]),
        ] {
            (plugins.plugins(Plugins::Finished)).store(number - 1, Ordering::Relaxed);
            assert!(sound.hand(number, [&block, &block], [key, key]));
            let mut input = room(4);
            plugins.coming(number, &mut input);
            let mut expected = vec![0.0; FRAMES];
            expected[..key.len()].fill(1.0);
            assert_eq!(input[2], expected);
            assert_eq!(input[3], expected);
        }
    }

    #[test]
    fn blocks_keep_apart_and_the_ninth_waits_for_the_first() {
        let (_path, sound, plugins) = both(false);
        let hand = |number: u64| {
            let block = [number as f64; FRAMES];
            sound.hand(number, [&block, &block], [&[], &[]])
        };
        for number in 1..=LANES {
            assert!(hand(number), "{number}");
        }
        assert!(!hand(LANES + 1), "the plug-ins have not done the first one");
        let mut input = room(2);
        for number in 1..=LANES {
            assert_eq!(plugins.coming(number, &mut input), Some(FRAMES));
            assert_eq!(input[1], [number as f32; FRAMES]);
        }
        assert_eq!(plugins.coming(LANES + 1, &mut input), None, "it was lost");
        plugins.give(1, back(0), &[vec![0.0; FRAMES], vec![0.0; FRAMES]]);
        assert!(hand(LANES + 1));
        assert!(!hand(LANES + 2));
    }

    #[test]
    fn what_has_no_sound_leaves_what_is_heard_alone() {
        let (_path, sound, plugins) = both(false);
        let none = Back {
            is_sound: false,
            latency: 0,
            since: 0,
        };
        plugins.give(1, none, &[vec![4.0; FRAMES], vec![4.0; FRAMES]]);
        let [mut left, mut right] = [[1.0; FRAMES]; 2];
        assert_eq!(sound.take(1, [&mut left, &mut right]), Some(none));
        assert_eq!([left, right], [[1.0; FRAMES]; 2]);
    }

    /// Room that is too small would take memory in the sound thread.
    #[test]
    fn a_block_without_room_for_it_is_not_taken() {
        let (_path, sound, plugins) = both(false);
        let block = [0.5; FRAMES];
        sound.hand(1, [&block, &block], [&[], &[]]);
        let mut input = vec![Vec::with_capacity(FRAMES), Vec::new()];
        assert_eq!(plugins.coming(1, &mut input), None);
    }

    #[test]
    fn a_file_of_another_size_is_no_door() {
        // Long enough that none of them is rounded up to another one's size.
        const LONG: usize = 64;
        let path = create(LONG, false).expect("a file");
        let door = |frames, has_key| Door {
            file: path.to_path_buf(),
            rate: 48_000,
            frames,
            has_key,
        };
        assert!(Memory::open(&door(LONG, false)).is_ok());
        assert!(Memory::open(&door(LONG, true)).is_err());
        assert!(Memory::open(&door(10 * LONG, false)).is_err());
    }

    #[test]
    fn one_program_has_the_sound_until_it_lets_go() {
        let (_path, first, second) = both(false);
        assert!(first.claim().expect("it is asked"));
        assert!(!second.claim().expect("it is asked"));
        // As a process has it that is just being started.
        let _also = first.file.try_clone().expect("the same file");
        drop(first);
        assert!(second.claim().expect("it is asked"));
    }

    #[test]
    fn only_what_nobody_keeps_is_cleared_away() {
        let folder = tempfile::tempdir().expect("a folder");
        let there = |name: &str| folder.path().join(name).exists();
        for name in [
            "astack-guard-dead",
            "astack-door-dead",
            "astack-guard-alone",
        ] {
            std::fs::write(folder.path().join(name), "").expect("a file");
        }
        // Of an older version, or of somebody else.
        for name in ["astack-door-old", "other"] {
            std::fs::write(folder.path().join(name), "").expect("a file");
        }
        // What is no file cannot be removed: its guard stays too.
        std::fs::write(folder.path().join("astack-guard-held"), "").expect("a file");
        std::fs::create_dir(folder.path().join("astack-door-held")).expect("a folder");
        let living = create_in(folder.path(), 100).expect("a file");
        clear_away(folder.path());
        for name in [
            "astack-guard-dead",
            "astack-door-dead",
            "astack-guard-alone",
        ] {
            assert!(!there(name), "{name}");
        }
        for name in [
            "astack-door-old",
            "other",
            "astack-guard-held",
            "astack-door-held",
        ] {
            assert!(there(name), "{name}");
        }
        assert_eq!(std::fs::metadata(&*living).expect("it is there").len(), 100);
        drop(living);
        assert_eq!(folder.path().read_dir().expect("a folder").count(), 4);
    }

    /// Windows does not remove a file that the sound's program still has.
    #[test]
    fn a_door_that_cannot_be_removed_now_is_removed_later() {
        let folder = tempfile::tempdir().expect("a folder");
        let count = || folder.path().read_dir().expect("a folder").count();
        let made = create_in(folder.path(), 100).expect("a file");
        let door = made.to_path_buf();
        // A folder in its place cannot be removed as a file either.
        std::fs::remove_file(&door).expect("it is there");
        std::fs::create_dir(&door).expect("a folder");
        drop(made);
        assert_eq!(count(), 2, "its guard stays too");
        std::fs::remove_dir(&door).expect("it is there");
        std::fs::write(&door, "").expect("a file");
        clear_away(folder.path());
        assert_eq!(count(), 0);
    }

    #[test]
    fn a_guard_that_another_program_takes_is_no_guard() {
        let folder = tempfile::tempdir().expect("a folder");
        let path = folder.path().join("guard");
        std::fs::write(&path, "").expect("a file");
        let open = || options().open(&path).expect("it is there");
        let (ours, other) = (open(), open());
        other.try_lock().expect("it is free");
        assert!(
            !locks(&ours, &path).expect("it is asked"),
            "another one has it"
        );
        other.unlock().expect("it was locked");
        assert!(locks(&ours, &path).expect("it is asked"));
        ours.unlock().expect("it was locked");
        assert!(!locks(&ours, &folder.path().join("gone")).expect("it is asked"));
    }

    #[test]
    fn a_ring_wakes_who_waits_and_is_not_missed() {
        let (_path, sound, plugins) = both(false);
        let long = Duration::from_secs(20);
        let rings = plugins.rings();
        let begun = std::time::Instant::now();
        std::thread::scope(|scope| {
            scope.spawn(|| {
                std::thread::sleep(Duration::from_millis(30));
                sound.ring();
            });
            while plugins.rings() == rings {
                plugins.wait(rings, long);
            }
        });
        assert_eq!(plugins.rings(), rings + 1);
        plugins.wait(rings, long);
        assert!(begun.elapsed() < long / 2, "it was rung before");
        // Nobody rings: it ends by itself, and sleeps until then.
        let begun = std::time::Instant::now();
        while begun.elapsed() < Duration::from_millis(20) {
            plugins.wait(rings + 1, Duration::from_millis(20));
        }
        assert!(begun.elapsed() < long / 2);
    }
}
