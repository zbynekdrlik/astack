//! By an event of the system.

use std::io;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

/// An event that the programs of one session find by its name.
pub(crate) struct Bell(std::os::windows::io::OwnedHandle);

impl Bell {
    pub(crate) fn new(file: &Path) -> io::Result<Self> {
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

    pub(crate) fn ring(&self, rings: &AtomicU64) {
        rings.fetch_add(1, Ordering::AcqRel);
        // SAFETY: the event is open as long as `self`.
        #[allow(unsafe_code)]
        // It is an event, so nothing can go wrong with this.
        let _ = unsafe { windows::Win32::System::Threading::SetEvent(self.event()) };
    }

    pub(crate) fn wait(&self, rings: &AtomicU64, before: u64, longest: Duration) {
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
