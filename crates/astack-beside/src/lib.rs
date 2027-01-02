//! What computes beside the sound thread.

#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod cover;
mod patience;

pub use cover::{Cover, Energy};
pub use patience::Patience;
