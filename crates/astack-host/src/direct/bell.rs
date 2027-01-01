//! By which the sound's program wakes the plug-ins' process. The word beside it
//! counts how often it was rung, so that no ring is missed by somebody who was
//! about to fall asleep.

#[cfg_attr(target_os = "linux", path = "bell/linux.rs")]
#[cfg_attr(windows, path = "bell/windows.rs")]
#[cfg_attr(not(any(windows, target_os = "linux")), path = "bell/other.rs")]
mod system;

pub(super) use system::Bell;
