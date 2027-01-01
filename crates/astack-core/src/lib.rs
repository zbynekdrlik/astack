//! What every part of astack needs: the trait of whatever sound runs through,
//! linear ramps, peak meters and the guard against broken samples.
//!
//! Numbers are `f64`. What runs in the sound thread allocates nothing, locks
//! nothing, waits for nothing and cannot panic.

#![forbid(unsafe_code)]
#![cfg_attr(
    not(test),
    deny(
        clippy::indexing_slicing,
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic
    )
)]

mod ahead;
mod insert;
pub mod meter;
mod moment;
pub mod ramp;
pub mod sanitize;
pub mod setting;
mod true_peak;

pub use ahead::Ahead;
pub use insert::{Adjust, Beside, Insert};
pub use moment::{Choice, is_due};
pub use setting::SettingError;
pub use true_peak::TruePeak;
