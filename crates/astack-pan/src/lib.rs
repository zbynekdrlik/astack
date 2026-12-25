//! Pan laws. Each is the measured or published law of one program, under its
//! name, because mixes were made on it.
//!
//! Nothing here allocates, locks, waits or can panic.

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

pub mod reaper;
