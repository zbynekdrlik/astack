//! A chain within the block: the sound goes from the program that has it straight
//! into the plug-ins' process, which gives the block back before it is over.
//!
//! Three programs take part. One looks after the plug-ins ([`Door::open`]) and is
//! the only one that starts processes. The plug-ins' process is its child, as
//! with every chain, and is started again when it crashes or hangs. The one with
//! the sound ([`DirectChain::enter`]) finds them by the [`Door`], a file in the
//! memory with a bell beside it ([`memory`], [`bell`]).

mod bell;
mod memory;
mod plugins;
mod sound;

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use plughost::{ChainCanceller, RealtimeConfig, RealtimeStatus};
use serde::{Deserialize, Serialize};

use crate::chain::{HostError, Places, Plugin, Sound as Loaded};
use crate::here::{self, Started};
use crate::keeper::{ANSWERS, Keeper};
use crate::room::Room;
use crate::way::Shared;
use memory::Plugins;
pub(crate) use memory::{Keeps, Memory, Sound};
pub use sound::DirectChain;

/// The variable that tells the plug-ins' process which door is theirs.
const VARIABLE: &str = "ASTACK_DOOR";

/// A chain within the block, as the program that looks after it wants it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Direct {
    /// Frames a second.
    pub rate: u32,
    /// The longest block.
    pub frames: usize,
    /// The plug-in, by its place in the chain, that gets a second input beside
    /// the sound, as a filter that takes what comes from the loudspeakers out of
    /// a microphone.
    pub key: Option<usize>,
    /// The plug-ins, by their places, that are switched off from the first block
    /// on, as by [`Keeper::set_plugin_on`].
    pub off: Vec<usize>,
    /// Where the plug-ins' process runs, also after a new start.
    pub room: Room,
    /// Environment variables for it, besides those of this process.
    pub variables: Vec<(OsString, OsString)>,
}

/// The way to plug-ins that another program looks after. It is handed to the
/// program with the sound as the application likes, as text for example, and
/// holds as long as the [`Keeper`] it came with. Both programs run in the same
/// session of the same user.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Door {
    file: PathBuf,
    rate: u32,
    frames: usize,
    has_key: bool,
}

impl Door {
    /// Starts a process with `plugins` in it, stereo, for a [`DirectChain`] in
    /// another program or in this one. `application` is the executable that calls
    /// [`run_if_helper`](crate::run_if_helper). When the process crashes or hangs,
    /// the keeper starts it again and the door stays the same.
    ///
    /// # Errors
    ///
    /// As [`Chain::open`](crate::Chain::open), for plug-ins that delay the sound
    /// by more than a second, when the plug-in at [`key`](Direct::key) has no
    /// second input, and for a place in [`off`](Direct::off) that is not there.
    pub fn open(
        application: &Path,
        plugins: &[Plugin],
        direct: &Direct,
    ) -> Result<(Self, Keeper), HostError> {
        let &Direct {
            rate,
            frames,
            key,
            ref off,
            ref room,
            ref variables,
        } = direct;
        if frames == 0 || rate == 0 {
            return Err(HostError::door("a block has no length"));
        }
        let path = memory::create(frames, key.is_some()).map_err(HostError::door)?;
        let door = Self {
            file: path.to_path_buf(),
            rate,
            frames,
            has_key: key.is_some(),
        };
        let memory = Memory::open(&door).map_err(HostError::door)?;
        let mut variables = variables.clone();
        variables.push((VARIABLE.into(), door.to_variable()));
        let loaded = Loaded {
            rate,
            block: frames,
            live: true,
        };
        let started = here::start(
            application,
            plugins,
            loaded,
            Places { key, off },
            (room, &variables),
            // No sound goes this way, so nothing may come later than it should.
            &RealtimeConfig::new(frames).with_patience(1),
            ANSWERS,
            &ChainCanceller::new(),
        )?;
        let Started {
            chain,
            snapshot,
            latency,
            ..
        } = started;
        let longest = rate as usize;
        if latency > longest {
            return Err(HostError::TooLong { frames: latency });
        }
        let shared = Arc::new(Shared::with_memory(latency, memory.keep(path)));
        let keeper = Keeper::start(chain, snapshot, shared, 0, longest, ANSWERS)?;
        Ok((door, keeper))
    }

    fn to_variable(&self) -> OsString {
        let mut text = OsString::from(format!(
            "{} {} {} ",
            self.rate,
            self.frames,
            u8::from(self.has_key)
        ));
        text.push(&self.file);
        text
    }

    fn from_variable(text: &str) -> Option<Self> {
        let mut parts = text.splitn(4, ' ');
        Some(Self {
            rate: parts.next()?.parse().ok()?,
            frames: parts.next()?.parse().ok()?,
            has_key: parts.next()? == "1",
            file: parts.next()?.into(),
        })
    }
}

/// In the plug-ins' process: has its worker take the sound from the door, when
/// it was told one.
pub(crate) fn use_door() -> Result<(), String> {
    let Some(text) = std::env::var_os(VARIABLE) else {
        return Ok(());
    };
    let door = text.to_str().and_then(Door::from_variable);
    let door = door.ok_or("its door has no meaning")?;
    let memory = Memory::open(&door).map_err(|error| format!("its door: {error}"))?;
    plughost_helper::install(Box::new(plugins::Blocks::new(memory)));
    Ok(())
}

/// Whether the program with the sound still hands blocks over.
#[derive(Default)]
pub(crate) struct Pulse {
    newest: u64,
    at: Option<Instant>,
}

impl Pulse {
    /// After so long without a block there is none.
    const GONE: Duration = Duration::from_millis(500);

    pub(crate) fn is_there(&mut self, memory: &Memory, now: Instant) -> bool {
        let newest = memory.sound(Sound::Newest).load(Ordering::Acquire);
        if newest != self.newest {
            (self.newest, self.at) = (newest, Some(now));
        }
        (self.at).is_some_and(|at| now.duration_since(at) < Self::GONE)
    }
}

/// Puts what the two other programs say into `status`.
pub(crate) fn tell(memory: &Memory, status: &mut RealtimeStatus) {
    let sound = |word| memory.sound(word).load(Ordering::Acquire);
    let plugins = |word| memory.plugins(word).load(Ordering::Acquire);
    // In this order: what is finished was handed over before.
    let finished = plugins(Plugins::Finished);
    let newest = sound(Sound::Newest);
    status.stalled = Duration::from_nanos(newest.saturating_sub(finished));
    status.callbacks = newest;
    status.completions = plugins(Plugins::Done);
    status.missed = sound(Sound::Missed);
    status.late = plugins(Plugins::Late);
    status.processing_time = Duration::from_nanos(plugins(Plugins::Worked));
    status.longest_processing = Duration::from_nanos(plugins(Plugins::Longest));
    status.failures = plugins(Plugins::Unusable);
    status.latency_changed = plugins(Plugins::Announced) == 1;
}

/// The plug-in that refused the sound last, if it is known.
pub(crate) fn refused_by(memory: &Memory) -> Option<usize> {
    let place = memory.plugins(Plugins::RefusedBy).load(Ordering::Relaxed);
    usize::try_from(place).ok()?.checked_sub(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_door_is_told_to_the_plug_ins_process_as_text() {
        for (file, has_key) in [("/dev/shm/a b", true), ("x", false)] {
            let door = Door {
                file: file.into(),
                rate: 96_000,
                frames: 128,
                has_key,
            };
            let text = door.to_variable();
            let text = text.to_str().expect("it is text");
            assert_eq!(Door::from_variable(text), Some(door));
        }
        assert_eq!(Door::from_variable("96000 128 1"), None);
        assert_eq!(Door::from_variable("x 128 1 file"), None);
    }

    #[test]
    fn a_door_has_a_length_and_a_rate() {
        for (rate, frames) in [(0, 128), (48_000, 0)] {
            let direct = Direct {
                rate,
                frames,
                key: None,
                off: Vec::new(),
                room: Room::default(),
                variables: Vec::new(),
            };
            let error = Door::open(Path::new("nowhere"), &[], &direct).err();
            let error = error.expect("it cannot be").to_string();
            assert!(error.contains("no length"), "{error}");
        }
    }

    #[test]
    fn who_refused_is_counted_from_one() {
        let path = memory::create(4, false).expect("a file");
        let door = Door {
            file: path.to_path_buf(),
            rate: 48_000,
            frames: 4,
            has_key: false,
        };
        let memory = Memory::open(&door).expect("it is there");
        for (said, known) in [(0, None), (1, Some(0)), (3, Some(2))] {
            (memory.plugins(Plugins::RefusedBy)).store(said, Ordering::Relaxed);
            assert_eq!(refused_by(&memory), known);
        }
    }

    /// A gain is told only while there is sound that has one.
    #[test]
    fn the_sound_is_gone_half_a_second_after_its_last_block() {
        let path = memory::create(4, false).expect("a file");
        let door = Door {
            file: path.to_path_buf(),
            rate: 48_000,
            frames: 4,
            has_key: false,
        };
        let memory = Memory::open(&door).expect("it is there");
        let mut pulse = Pulse::default();
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        assert!(!pulse.is_there(&memory, at(0)), "nobody has come yet");
        memory.sound(Sound::Newest).store(7, Ordering::Relaxed);
        assert!(pulse.is_there(&memory, at(100)));
        assert!(pulse.is_there(&memory, at(599)));
        assert!(!pulse.is_there(&memory, at(600)));
        memory.sound(Sound::Newest).store(8, Ordering::Relaxed);
        assert!(pulse.is_there(&memory, at(900)));
    }
}
