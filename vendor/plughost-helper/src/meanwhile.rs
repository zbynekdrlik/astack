//! Host bypass while the main thread is busy with an editor: the thread that reads the requests
//! hands the switch to the processing thread itself, and the main thread only notes it after.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use plughost_core::ipc::Request;

use crate::process::{Command, Processing};

pub(crate) struct Meanwhile {
    processing: Arc<Processing>,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    /// Requests about editors that the main thread has not finished.
    editors: usize,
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

    pub(crate) fn is_editor(request: &Request<'_>) -> bool {
        matches!(
            request,
            Request::OpenEditor { .. } | Request::CloseEditor { .. }
        )
    }

    /// The reader has `request`, on its way to the main thread.
    pub(crate) fn read(&self, request: &Request<'_>) {
        let mut state = self.state();
        if Self::is_editor(request) {
            state.editors += 1;
        }
        let Request::SetHostBypass { slot, enabled } = *request else {
            return;
        };
        // What is refused is the main thread's to say.
        let can = state.can.get(slot).is_some_and(|can| *can || !enabled);
        if state.editors > 0 && can {
            state.made += 1;
            drop(state);
            drop(self.processing.request(Command::HostBypass {
                slot,
                enabled,
                ramp: true,
            }));
        }
    }

    /// The main thread has done what `request` asked for.
    pub(crate) fn done(&self, is_editor: bool) {
        if is_editor {
            self.state().editors -= 1;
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
