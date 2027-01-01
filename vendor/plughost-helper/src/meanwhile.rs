//! Host bypass without the main thread, which may be at an editor or in a dialog of a plugin: the
//! thread that reads the requests hands the switch to the processing thread itself, and the main
//! thread only notes it after.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use plughost_core::ipc::Request;

use crate::process::Processing;

pub(crate) struct Meanwhile {
    processing: Arc<Processing>,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    /// The slots a running realtime worker can bypass; empty while none runs.
    can: Vec<bool>,
    /// Switches that are made and that the main thread has not noted.
    made: usize,
}

impl Meanwhile {
    pub(crate) fn new(processing: Arc<Processing>) -> Self {
        Self {
            processing,
            state: Mutex::default(),
        }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The reader has `request`, on its way to the main thread.
    pub(crate) fn read(&self, request: &Request<'_>) {
        let Request::SetHostBypass { slot, enabled } = *request else {
            return;
        };
        let mut state = self.state();
        // What is refused is the main thread's to say.
        let can = state.can.get(slot).is_some_and(|can| *can || !enabled);
        if can {
            state.made += 1;
            drop(state);
            self.processing.switch(slot, enabled);
        }
    }

    /// The realtime worker runs, and can bypass these slots.
    pub(crate) fn runs(&self, can: Vec<bool>) {
        self.state().can = can;
    }

    /// Whether the reader has made the switch that the main thread is at.
    pub(crate) fn is_made(&self) -> bool {
        let mut state = self.state();
        let is_made = state.made > 0;
        state.made -= usize::from(is_made);
        is_made
    }
}
