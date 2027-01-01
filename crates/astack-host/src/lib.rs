//! Loads audio plug-ins with their saved settings and runs sound through them.
//!
//! Each chain lives in a process of its own, so a plug-in that crashes takes
//! only its chain with it. A [`Chain`] is asked and renders files. A
//! [`LiveChain`] is what the mixer's sound runs through, with a [`Keeper`] that
//! looks after its process; a [`SteadyChain`] is the same for a render. Where a
//! chain may add no delay, a [`DirectChain`] gives each block back within its own
//! time.
//!
//! The hosting itself is plughost's; none of its types leave this crate, so
//! that it can be replaced (smixer#1).
//!
//! An application that uses this crate calls [`run_if_helper`] first: the
//! process of a chain is the application's own executable, started again. On
//! another system than the plug-ins are made for they are at home in a program
//! for theirs ([`Home::Rack`]).

#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod chain;
mod cover;
mod direct;
mod events;
mod gain;
mod gather;
mod held;
mod here;
mod keeper;
mod live;
mod rack;
mod retries;
mod room;
mod state;
mod steady;
mod way;

pub use chain::{Chain, HostError, Knob, Parameter, Plugin, Rendered, Sound};
pub use direct::{Direct, DirectChain, Door};
pub use events::{Event, Failure, Status};
pub use held::Which;
pub use keeper::Keeper;
pub use live::{Home, LiveChain, QUANTUM, Setting};
pub use room::{Priority, Room, RoomError};
pub use state::SavedState;
pub use steady::SteadyChain;

/// Runs this process as the home of a plug-in chain, or as a rack, when it was
/// started as one. `None` means that it is the application itself, which then
/// goes on.
#[must_use]
pub fn run_if_helper() -> Option<std::process::ExitCode> {
    // The home of a chain in a rack finds in its environment what the rack does.
    if !plughost_helper::started_as_helper() {
        return rack::run_if_rack();
    }
    // Before a plug-in is loaded. One in the wrong place is better than none.
    let complain = |problem| eprintln!("the plug-ins run where they were started: {problem}");
    let mut room = Room::default();
    if let Ok(told) = std::env::var(room::VARIABLE) {
        match Room::from_variable(&told) {
            Ok(told) => room = told,
            Err(problem) => complain(problem),
        }
    }
    if let Err(problem) = room.enter() {
        complain(problem);
    }
    match direct::use_door() {
        Ok(true) => {}
        // What is heard later has time for those before whom it was told to stay.
        Ok(false) if room.has_priority() => plughost_helper::keep_class(),
        Ok(false) => {}
        Err(problem) => {
            eprintln!("the plug-ins have no sound: {problem}");
            return Some(std::process::ExitCode::FAILURE);
        }
    }
    Some(plughost_helper::run())
}
