//! By the word itself.

use std::io;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

/// The word itself is what is waited on.
pub(crate) struct Bell;

impl Bell {
    pub(crate) fn new(_file: &Path) -> io::Result<Self> {
        Ok(Self)
    }

    pub(crate) fn ring(&self, rings: &AtomicU64) {
        rings.fetch_add(1, Ordering::AcqRel);
        // The word is there, so nothing can go wrong with this.
        let _ = rustix::thread::futex::wake(lower(rings), rustix::thread::futex::Flags::empty(), 1);
    }

    pub(crate) fn wait(&self, rings: &AtomicU64, before: u64, longest: Duration) {
        use rustix::thread::futex::{Flags, Timespec, wait};
        let longest = Timespec {
            tv_sec: i64::try_from(longest.as_secs()).unwrap_or(i64::MAX),
            tv_nsec: longest.subsec_nanos().into(),
        };
        // It comes back when it was rung, when it has been since `before`, at the
        // end of the time and when it is interrupted. All are the same here.
        let _ = wait(lower(rings), Flags::empty(), before as u32, Some(&longest));
    }
}

/// The half of the word that counts.
fn lower(word: &AtomicU64) -> &std::sync::atomic::AtomicU32 {
    let halves = word.as_ptr().cast::<u32>();
    let place = usize::from(cfg!(target_endian = "big"));
    // SAFETY: half of a live word, aligned for it. It is only handed to the
    // system, which compares it; this program changes the word as a whole.
    #[allow(unsafe_code)]
    unsafe {
        std::sync::atomic::AtomicU32::from_ptr(halves.add(place))
    }
}
