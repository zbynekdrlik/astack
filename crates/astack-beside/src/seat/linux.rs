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
            super::Rank::High => Some(-10),
            super::Rank::AboveNormal => Some(-5),
            super::Rank::Normal => None,
        };
        // A thread of sound may have made this one.
        schedule(libc::SCHED_OTHER, 0)?;
        if let Some(nice) = nice {
            setpriority_process(Some(gettid()), nice).map_err(|error| error.to_string())?;
        }
        Ok(Self)
    }
}

fn before_all() -> Result<(), String> {
    // The limit does not hold for an account that may do everything.
    schedule(libc::SCHED_FIFO, PRIORITY).or_else(|_| {
        let limit = getrlimit(Resource::Rtprio).current.unwrap_or(PRIORITY);
        schedule(libc::SCHED_FIFO, limit.clamp(1, PRIORITY))
    })
}

#[allow(unsafe_code)]
fn schedule(policy: i32, priority: u64) -> Result<(), String> {
    let parameters = libc::sched_param {
        sched_priority: priority as i32,
    };
    // SAFETY: 0 is the calling thread, and the parameters live until the call is
    // over.
    let done = unsafe { libc::sched_setscheduler(0, policy, &parameters) };
    if done == 0 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error().to_string())
    }
}
