//! Where the thread of a device runs on its computer, and before whom.

#[cfg(target_os = "linux")]
mod linux;
#[cfg(not(any(windows, target_os = "linux")))]
mod other;
#[cfg(windows)]
mod windows;

#[cfg(target_os = "linux")]
use linux as system;
#[cfg(not(any(windows, target_os = "linux")))]
use other as system;
#[cfg(windows)]
use windows as system;

/// The processors a thread may use and its rank. Without a word it runs wherever
/// the program may, at the rank of sound. On Linux it begins where the thread is
/// that makes it: on the same processors, and as nice.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Seat {
    /// They count from 0 to 63, and have to be there; on Windows they have to be
    /// among those of the program.
    pub processors: Option<Vec<u32>>,
    pub rank: Rank,
}

/// Before whom a thread gets a processor.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Rank {
    /// As the thread of a sound card: before all ordinary threads. On Windows
    /// that is its service for sound (MMCSS, "Pro Audio"), and where that is
    /// switched off time critical; on Linux `SCHED_FIFO`, if the limit
    /// `RLIMIT_RTPRIO` of the account allows it.
    #[default]
    Sound,
    /// Before the other ordinary threads of the program.
    High,
    AboveNormal,
    Normal,
}

/// Why a thread cannot have its processors.
#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum SeatError {
    #[error("there is no processor {0}: they count from 0 to 63")]
    Processor(u32),
    #[error("processors are given, but not one of them")]
    NoProcessor,
    #[error("the thread cannot have all of these processors: {0}")]
    Refused(String),
}

/// A seat that the thread has. Whoever drops it gives it back.
pub(crate) struct Taken {
    rank: Result<system::Rank, String>,
}

impl Taken {
    /// Why the thread does not have the rank.
    pub(crate) fn refused(&self) -> Option<&str> {
        self.rank.as_ref().err().map(String::as_str)
    }
}

impl Seat {
    /// Puts the calling thread there.
    pub(crate) fn take(&self) -> Result<Taken, SeatError> {
        if let Some(processors) = &self.processors {
            system::stay_on(bits(processors)?).map_err(SeatError::Refused)?;
        }
        Ok(Taken {
            rank: system::Rank::take(self.rank),
        })
    }
}

/// One bit for each processor.
fn bits(processors: &[u32]) -> Result<u64, SeatError> {
    let mut bits = 0;
    for &processor in processors {
        bits |= (1_u64.checked_shl(processor)).ok_or(SeatError::Processor(processor))?;
    }
    if bits == 0 {
        return Err(SeatError::NoProcessor);
    }
    Ok(bits)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn processors_that_cannot_be_are_refused() {
        assert_eq!(bits(&[0, 2, 63, 2]), Ok(1 << 63 | 5));
        assert_eq!(bits(&[1, 64]), Err(SeatError::Processor(64)));
        assert_eq!(bits(&[]), Err(SeatError::NoProcessor));
    }
}
