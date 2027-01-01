//! On other systems there is none.

use std::io;
use std::path::Path;
use std::sync::atomic::AtomicU64;
use std::time::Duration;

/// Those who wait look by themselves.
pub(crate) struct Bell;

impl Bell {
    pub(crate) fn new(_file: &Path) -> io::Result<Self> {
        Err(io::ErrorKind::Unsupported.into())
    }

    pub(crate) fn ring(&self, _rings: &AtomicU64) {}

    pub(crate) fn wait(&self, _rings: &AtomicU64, _before: u64, longest: Duration) {
        std::thread::sleep(longest);
    }
}
