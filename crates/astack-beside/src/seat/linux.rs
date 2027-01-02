//! By Linux' own functions. They hold for the calling thread alone.

use rustix::process::{Resource, getrlimit, setpriority_process};
use rustix::thread::{CpuSet, gettid, sched_getaffinity, sched_setaffinity};

/// As the threads of PipeWire, and as the plug-ins' own. The account's limit may
/// be lower.
const PRIORITY: u64 = 83;

pub(super) fn stay_on(processors: u64) -> Result<(), String> {
    let mut wanted = CpuSet::new();
    for processor in (0..64).filter(|processor| processors >> processor & 1 == 1) {
        wanted.set(processor);
    }
    sched_setaffinity(None, &wanted).map_err(|error| error.to_string())?;
    // Those that are not there are passed over without a word.
    match sched_getaffinity(None) {
        Ok(given) if given == wanted => Ok(()),
        _ => Err("some of them are not there".into()),
    }
}

/// Nothing has to be given back, as it ends with the thread.
pub(super) struct Rank;

impl Rank {
    pub(super) fn take(rank: super::Rank) -> Result<Self, String> {
        let nice = match rank {
            super::Rank::Sound => return before_all().map(|()| Self),
            super::Rank::High => -10,
            super::Rank::AboveNormal => -5,
            super::Rank::Normal => return Ok(Self),
        };
        let done = setpriority_process(Some(gettid()), nice);
        done.map(|()| Self).map_err(|error| error.to_string())
    }
}

#[allow(unsafe_code)]
fn before_all() -> Result<(), String> {
    let limit = getrlimit(Resource::Rtprio).current.unwrap_or(PRIORITY);
    // Of 0, which is no limit but none at all, the system says what it thinks.
    let parameters = libc::sched_param {
        sched_priority: limit.clamp(1, PRIORITY) as i32,
    };
    // SAFETY: 0 is the calling thread, and the parameters live until the call is
    // over.
    match unsafe { libc::sched_setscheduler(0, libc::SCHED_FIFO, &parameters) } {
        0 => Ok(()),
        _ => Err(std::io::Error::last_os_error().to_string()),
    }
}
