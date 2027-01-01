//! The graph of a mixer.
//!
//! It has one kind of strip, for an input as for a bus: the sound comes in by a
//! trim, runs through a row of devices, pan, fader and mute. Strips differ only
//! in where their sound is from: two channels that the application fills, a
//! player, or the sum of other strips. Whatever takes sound from a strip (a sum,
//! an output, a listener, a device that is steered by it) takes it at a named
//! [`Place`].
//!
//! [`Layout`] says what there is. [`Layout::build`] works out the order once and
//! gives the [`Engine`] to the sound thread and the [`Control`] to whoever
//! changes the mixer.
//!
//! ```
//! use astack_graph::{Layout, Place, Plan};
//!
//! let mut layout = Layout::new(96_000, 128, Plan::Early);
//! let hand = layout.input();
//! let sum = layout.bus();
//! layout.send(hand.at(Place::AfterMute), sum);
//! let loudspeakers = layout.output(sum.at(Place::AfterMute), None);
//! let (mut engine, mut control) = layout.build()?;
//!
//! // Whoever changes it. All of it counts from the same sample on.
//! control.change().fader(hand, -6.0).mute(hand, false).mute(sum, false).give()?;
//!
//! // In the sound thread, for each block:
//! let [left, right] = engine.input(hand, 128);
//! left.fill(0.5);
//! right.fill(0.5);
//! engine.process(0, 128, &[]);
//! let [left, _right] = engine.output(loudspeakers, 128);
//! assert!(left[127] > 0.0);
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
//!
//! What processes sound allocates nothing, locks nothing and cannot panic. It
//! waits for nothing but what computes beside it ([`Beside`](astack_core::Beside)),
//! and for that no longer than it is told.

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

mod control;
mod device;
mod engine;
mod later;
mod layout;
mod listen;
mod player;
mod settings;
mod shared;
mod stereo;

pub use control::{Change, ChangeError, Control};
pub use engine::Engine;
pub use layout::{
    DeviceId, Key, Layout, LayoutError, ListenerId, OutputId, Place, Plan, SendId, StripId, Tap,
};
pub use listen::Ears;
pub use player::{Feed, WavError};
