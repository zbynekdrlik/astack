//! By Windows' own functions.
#![allow(unsafe_code)]

use windows::Win32::Foundation::HANDLE;
use windows::Win32::System::Threading::{
    AvRevertMmThreadCharacteristics, AvSetMmThreadCharacteristicsW, GetCurrentThread,
    SetThreadAffinityMask, SetThreadPriority, THREAD_PRIORITY_ABOVE_NORMAL,
    THREAD_PRIORITY_HIGHEST, THREAD_PRIORITY_NORMAL, THREAD_PRIORITY_TIME_CRITICAL,
};

pub(super) fn stay_on(processors: u64) -> Result<(), String> {
    let processors = usize::try_from(processors).map_err(|error| error.to_string())?;
    // SAFETY: the handle of the calling thread is always valid.
    match unsafe { SetThreadAffinityMask(GetCurrentThread(), processors) } {
        0 => Err(windows::core::Error::from_thread().to_string()),
        _ => Ok(()),
    }
}

/// The task of Windows' service for sound, where the thread joined it.
pub(super) struct Rank(Option<HANDLE>);

impl Rank {
    pub(super) fn take(rank: super::Rank) -> Result<Self, String> {
        let mut task = 0;
        let priority = match rank {
            super::Rank::Sound => {
                let name = windows::core::w!("Pro Audio");
                // SAFETY: the name is a constant, and the number is written during
                // the call.
                if let Ok(joined) = unsafe { AvSetMmThreadCharacteristicsW(name, &mut task) } {
                    return Ok(Self(Some(joined)));
                }
                THREAD_PRIORITY_TIME_CRITICAL
            }
            super::Rank::High => THREAD_PRIORITY_HIGHEST,
            super::Rank::AboveNormal => THREAD_PRIORITY_ABOVE_NORMAL,
            super::Rank::Normal => THREAD_PRIORITY_NORMAL,
        };
        // SAFETY: the handle of the calling thread is always valid.
        unsafe { SetThreadPriority(GetCurrentThread(), priority) }
            .map_err(|error| error.to_string())?;
        Ok(Self(None))
    }
}

impl Drop for Rank {
    fn drop(&mut self) {
        if let Some(task) = self.0 {
            // SAFETY: this thread joined it, and has not left it yet. That it
            // ends all the same is no harm.
            let _ = unsafe { AvRevertMmThreadCharacteristics(task) };
        }
    }
}
