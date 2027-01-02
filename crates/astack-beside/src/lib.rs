//! Runs a device in a thread of its own beside the sound thread, and has its
//! sound back within the same block: an [`Aside`]. Several of them compute at
//! once, and as they live in one program they can share what is large, as the
//! weights of a network.
//!
//! One that is late is passed over with the dry sound, and one that panics is
//! out of the way for good, which its [`Watch`] tells. In a [`Relay`] another one
//! takes its place while the sound goes on. A crash that is no panic
//! takes the program along: for what may crash there are the processes of
//! `astack-host`.
//!
//! ```
//! # use std::time::{Duration, Instant};
//! use astack_beside::{Aside, AsideError, Seat};
//! use astack_core::{Beside, Insert};
//! # fn two(filters: [impl Insert + 'static; 2]) -> Result<(), AsideError> {
//! let (rate, frames) = (96_000, 128);
//! let [first, second] = filters;
//! let (first, watch) = Aside::new(first, rate, frames, &Seat::default())?;
//! let (second, _) = Aside::new(second, rate, frames, &Seat::default())?;
//! let mut asides = [first, second];
//! // In the sound thread, for each block:
//! # let sound = [0.0; 128];
//! # let mut heard = [[0.0; 128]; 2];
//! let until = Instant::now() + Duration::from_micros(1000);
//! for aside in &mut asides {
//!     aside.hand([&sound, &sound], [&[], &[]]);
//! }
//! for aside in &mut asides {
//!     let [left, right] = &mut heard;
//!     aside.take([left, right], until);
//! }
//! // Anywhere else, now and then:
//! if let Some(words) = watch.look().panic {
//!     println!("the filter is gone: {words}");
//! }
//! # Ok(())
//! # }
//! ```

#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod aside;
mod cover;
mod patience;
mod relay;
mod seat;
mod watch;
mod worker;

pub use aside::{Aside, AsideError};
pub use cover::{Cover, Energy};
pub use patience::Patience;
pub use relay::{Handover, HandoverError, Relay};
pub use seat::{Rank, Seat, SeatError};
pub use watch::{Look, Watch};

#[cfg(test)]
#[global_allocator]
static ALLOCATOR: assert_no_alloc::AllocDisabler = assert_no_alloc::AllocDisabler;
