//! By which the sound's program wakes the plug-ins' process. The word beside it
//! counts how often it was rung, so that no ring is missed by somebody who was
//! about to fall asleep.

#[cfg(target_os = "linux")]
mod linux;
#[cfg(not(any(windows, target_os = "linux")))]
mod other;
#[cfg(windows)]
mod windows;

#[cfg(target_os = "linux")]
pub(super) use linux::Bell;
#[cfg(not(any(windows, target_os = "linux")))]
pub(super) use other::Bell;
#[cfg(windows)]
pub(super) use windows::Bell;
