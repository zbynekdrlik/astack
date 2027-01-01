//! By which the sound's program wakes the plug-ins' process. The word beside it
//! counts how often it was rung, so that no ring is missed by somebody who was
//! about to fall asleep.

use std::io;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

/// On Linux the word itself is what is waited on.
#[cfg(target_os = "linux")]
pub(super) struct Bell;

#[cfg(target_os = "linux")]
impl Bell {
    pub(super) fn new(_file: &Path) -> io::Result<Self> {
        Ok(Self)
    }

    pub(super) fn ring(&self, rings: &AtomicU64) {
        rings.fetch_add(1, Ordering::AcqRel);
        // The word is there, so nothing can go wrong with this.
        let _ = rustix::thread::futex::wake(lower(rings), rustix::thread::futex::Flags::empty(), 1);
    }

    pub(super) fn wait(&self, rings: &AtomicU64, before: u64, longest: Duration) {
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
#[cfg(target_os = "linux")]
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

/// On Windows an event that the programs of one session find by its name.
#[cfg(windows)]
pub(super) struct Bell(std::os::windows::io::OwnedHandle);

#[cfg(windows)]
impl Bell {
    pub(super) fn new(file: &Path) -> io::Result<Self> {
        use std::os::windows::io::{FromRawHandle as _, OwnedHandle};
        use windows::Win32::System::Threading::CreateEventW;
        use windows::core::HSTRING;

        let name = file.file_name().unwrap_or_default().to_string_lossy();
        let name = HSTRING::from(format!("Local\\{name}"));
        // SAFETY: the name lives as long as the call. Whoever comes second gets the
        // same event. The handle is owned here alone.
        #[allow(unsafe_code)]
        let event = unsafe {
            let event = CreateEventW(None, false, false, &name)?;
            OwnedHandle::from_raw_handle(event.0)
        };
        Ok(Self(event))
    }

    fn event(&self) -> windows::Win32::Foundation::HANDLE {
        use std::os::windows::io::AsRawHandle as _;
        windows::Win32::Foundation::HANDLE(self.0.as_raw_handle())
    }

    pub(super) fn ring(&self, rings: &AtomicU64) {
        rings.fetch_add(1, Ordering::AcqRel);
        // SAFETY: the event is open as long as `self`.
        #[allow(unsafe_code)]
        // It is an event, so nothing can go wrong with this.
        let _ = unsafe { windows::Win32::System::Threading::SetEvent(self.event()) };
    }

    pub(super) fn wait(&self, rings: &AtomicU64, before: u64, longest: Duration) {
        if rings.load(Ordering::Acquire) != before {
            return;
        }
        let longest = u32::try_from(longest.as_millis()).unwrap_or(u32::MAX);
        // SAFETY: as in `ring`.
        #[allow(unsafe_code)]
        unsafe {
            windows::Win32::System::Threading::WaitForSingleObject(self.event(), longest)
        };
    }
}

/// On other systems there is none, so those who wait look by themselves.
#[cfg(not(any(windows, target_os = "linux")))]
pub(super) struct Bell;

#[cfg(not(any(windows, target_os = "linux")))]
impl Bell {
    pub(super) fn new(_file: &Path) -> io::Result<Self> {
        Err(io::ErrorKind::Unsupported.into())
    }

    pub(super) fn ring(&self, _rings: &AtomicU64) {}

    pub(super) fn wait(&self, _rings: &AtomicU64, _before: u64, longest: Duration) {
        std::thread::sleep(longest);
    }
}
