//! A plug-in for the tests: the real ones need a licence and cannot run in CI.
//!
//! It is a stereo effect with a gain and a delay that it really adds and
//! reports, both kept in its state. It learns as the real ones do: once its
//! switch is on and [`LEARNS`] frames of sound have come, its other settings are
//! others, and the switch stays on. What a test needs it to do in the middle of
//! the sound, it does at a sample of a level that no sound has: [`CRASH`],
//! [`HANG`], [`SPOIL`], [`LONGER`], [`RESTLESS`], [`stall`]. So the test knows the exact frame, and the
//! host needs no switch that only a test would throw.
//!
//! [`install`] puts it where a host finds it.

#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod plugin;
#[cfg(windows)]
mod view;

use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// A sample at which the plug-in ends its process.
pub const CRASH: f64 = 1000.0;
/// A sample at which the plug-in never comes back from its call.
pub const HANG: f64 = 2000.0;
/// A sample that the plug-in turns into one that is not a number.
pub const SPOIL: f64 = 3000.0;
/// A sample at which the plug-in tells the host that its delay is twice as long
/// from its next start on.
pub const LONGER: f64 = 4000.0;

/// A sample from which on the plug-in announces another delay in every call,
/// although it stays the same.
pub const RESTLESS: f64 = 6000.0;
const STALL: f64 = 5000.0;
/// So long the plug-in takes to say its settings.
const SAYS: Duration = Duration::from_millis(20);

/// From so many frames of sound the plug-in learns.
pub const LEARNS: usize = 24_000;
/// What it has learned then: the cut that suits every sound, and the gain that a
/// limiter chooses who wants it as loud as it goes.
pub const LEARNED: (f64, f64) = (0.5, 1.0);

/// With this variable in its environment, whatever it says, the plug-in has a
/// window on Windows, 200 pixels wide: a slider for the gain.
pub const WINDOW: &str = "ASTACK_TESTPLUG_WINDOW";

/// With this variable in its environment, whatever it says, the plug-in has a
/// second input beside the main one, and takes what comes there out of the sound.
pub const KEY: &str = "ASTACK_TESTPLUG_KEY";

/// The variable with the file in which the plug-in notes the number of its
/// process whenever it says its settings.
pub const SAID: &str = "ASTACK_TESTPLUG_SAID";

/// The variable with a file: as long as it is there, the plug-in says its
/// settings to nobody and does not answer whoever asks for them.
pub const SILENT: &str = "ASTACK_TESTPLUG_SILENT";

/// The variable with a file: as long as it is there, the plug-in does not come
/// back from the host that asks for its window, whether it has one or not.
pub const OPENING: &str = "ASTACK_TESTPLUG_OPENING";

/// The variable with a file: as long as it is there, the plug-in does not come
/// back from the host that changes one of its settings.
pub const TURNING: &str = "ASTACK_TESTPLUG_TURNING";

/// The variable with a file: as long as it is there, the plug-in's window has a
/// dialog open, a message box of Windows. The host's thread is in there.
pub const DIALOG: &str = "ASTACK_TESTPLUG_DIALOG";

/// A sample at which the plug-in takes `milliseconds` longer, up to 999.
#[must_use]
pub fn stall(milliseconds: u16) -> f64 {
    STALL + f64::from(milliseconds.min(999))
}

/// How long the plug-in stalls at a sample of this level.
fn stalled(level: f64) -> Option<Duration> {
    let milliseconds = level - STALL;
    (0.0..1000.0)
        .contains(&milliseconds)
        .then(|| Duration::from_secs_f64(milliseconds / 1000.0))
}

/// What the plug-in keeps in its state.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Settings {
    pub gain: f64,
    /// Frames.
    pub delay: u32,
    /// The share of the sound that it takes away.
    pub cut: f64,
    /// It lets no more than this level in: what is louder is cut off there, as a
    /// limiter does it that knows no better.
    pub most: f64,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            gain: 0.5,
            delay: 480,
            cut: 0.0,
            most: f64::INFINITY,
        }
    }
}

const MAGIC: [u8; 4] = *b"sxtp";
const STATE_BYTES: usize = 32;

impl Settings {
    /// A state with these settings. The plug-in itself puts something behind it
    /// that is another one each time, as the stream's real ones do.
    #[must_use]
    pub fn to_state(self) -> Vec<u8> {
        let mut state = MAGIC.to_vec();
        state.extend_from_slice(&self.delay.to_le_bytes());
        state.extend_from_slice(&self.gain.to_le_bytes());
        state.extend_from_slice(&self.cut.to_le_bytes());
        state.extend_from_slice(&self.most.to_le_bytes());
        state
    }

    /// The settings in `state`, or `None` when it is not one of this plug-in.
    #[must_use]
    pub fn from_state(state: &[u8]) -> Option<Self> {
        let settings = state.strip_prefix(&MAGIC)?;
        let (delay, settings) = settings.split_first_chunk()?;
        let (gain, settings) = settings.split_first_chunk()?;
        let (cut, most) = settings.split_first_chunk()?;
        Some(Self {
            gain: f64::from_le_bytes(*gain),
            delay: u32::from_le_bytes(*delay),
            cut: f64::from_le_bytes(*cut),
            most: f64::from_le_bytes(*most.first_chunk()?),
        })
    }
}

/// What the plug-in and the program that installs it have in common, when they
/// are of one build.
const BUILD: &str = env!("ASTACK_TESTPLUG_BUILD");

/// The library of this build. Cargo writes a hash into its name when this crate
/// comes from git, and folders may have those of other builds besides.
fn library() -> io::Result<PathBuf> {
    let program = std::env::current_exe()?;
    // The programs of tests are where the libraries are, those of examples are
    // beside that folder. A newer cargo (1.101) gives everything it builds
    // a folder of its own, beside that of the build script.
    let mut folders = vec![
        program.with_file_name(""),
        program.with_file_name("..").join("deps"),
    ];
    let builds = Path::new(env!("ASTACK_TESTPLUG_FOLDER")).ancestors().nth(2);
    if let Some(builds) = builds.and_then(|builds| builds.read_dir().ok()) {
        folders.extend(builds.flatten().map(|build| build.path().join("out")));
    }
    let prefix = format!("{}astack_testplug", std::env::consts::DLL_PREFIX);
    let is_named = |path: &Path| {
        let name = path.file_name().and_then(|name| name.to_str());
        let rest = name.and_then(|name| name.strip_prefix(&prefix));
        let hash = rest.and_then(|rest| rest.strip_suffix(std::env::consts::DLL_SUFFIX));
        hash.is_some_and(|hash| hash.is_empty() || hash.starts_with('-'))
    };
    let entries = folders.iter().filter_map(|folder| folder.read_dir().ok());
    let mut named: Vec<PathBuf> = (entries.flatten().flatten())
        .map(|entry| entry.path())
        .filter(|path| is_named(path))
        .collect();
    named.sort_by_cached_key(|path| path.metadata().and_then(|file| file.modified()).ok());
    let is_own = |path: &PathBuf| {
        let bytes = std::fs::read(path).unwrap_or_default();
        let mut places = bytes.windows(BUILD.len());
        places.any(|place| place == BUILD.as_bytes())
    };
    named.into_iter().rev().find(is_own).ok_or_else(|| {
        let folders: Vec<_> = folders.iter().map(|folder| folder.display()).collect();
        let error = format!("no {prefix} of this build in {folders:?}");
        io::Error::new(io::ErrorKind::NotFound, error)
    })
}

/// Puts the plug-in into `folder` as a host expects it and returns its path.
///
/// # Errors
///
/// Fails when the plug-in was not built next to the running program, which
/// cargo does for the tests of a crate that depends on this one, and when
/// `folder` has it already: writing over a library takes down whoever runs it.
pub fn install(folder: &Path) -> io::Result<PathBuf> {
    let library = library()?;
    let bundle = folder.join("astack-testplug.vst3");
    // One file on Windows, a folder with the library in it on Linux.
    let place = if cfg!(windows) {
        bundle.clone()
    } else {
        bundle.join("Contents/x86_64-linux/astack-testplug.so")
    };
    if let Some(parent) = place.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let named = |path: &Path, error: io::Error| {
        io::Error::new(error.kind(), format!("{}: {error}", path.display()))
    };
    let mut from = File::open(&library).map_err(|error| named(&library, error))?;
    let mut to = File::create_new(&place).map_err(|error| named(&place, error))?;
    io::copy(&mut from, &mut to)?;
    Ok(bundle)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_survive_their_state() {
        let settings = Settings {
            gain: 0.3,
            delay: 6144,
            cut: 0.2,
            most: 0.7,
        };
        assert_eq!(Settings::from_state(&settings.to_state()), Some(settings));
        assert_eq!(settings.to_state().len(), STATE_BYTES);
    }

    #[test]
    fn only_a_stall_stalls() {
        assert_eq!(stalled(stall(45)), Some(Duration::from_millis(45)));
        for level in [0.0, 1.0, CRASH, HANG, SPOIL, LONGER, RESTLESS] {
            assert_eq!(stalled(level), None);
        }
    }

    #[test]
    fn other_bytes_are_no_state() {
        let state = Settings::default().to_state();
        assert_eq!(Settings::from_state(&state[..STATE_BYTES - 1]), None);
        assert_eq!(Settings::from_state(b"sxtq then twenty bytes "), None);
        assert_eq!(Settings::from_state(b""), None);
    }
}
