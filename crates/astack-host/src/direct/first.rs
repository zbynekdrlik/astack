//! The keeper's thread until the plug-ins of a door have run for the first time.

use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Instant;

use plughost::ChainCanceller;

use super::{Direct, Keeps, Plugins, Pulse, Sound};
use crate::chain::{Fault, HostError, Plugin};
use crate::events::{Event, Failure, Status};
use crate::here::Ready;
use crate::keeper::{Command, Start, Tells, WATCH, Watch, lock};
use crate::retries::Retries;
use crate::way::Shared;

pub(super) struct First {
    pub(super) application: PathBuf,
    pub(super) plugins: Vec<Plugin>,
    pub(super) direct: Direct,
    pub(super) shared: Arc<Shared>,
    pub(super) start: Arc<Mutex<Start>>,
    /// The plug-ins' names, as soon as they are known.
    pub(super) names: Arc<OnceLock<Vec<String>>>,
    pub(super) tells: Tells,
}

impl First {
    /// Loads the plug-ins, again and again until they run, and then looks after
    /// them.
    pub(super) fn run(mut self, orders: &Receiver<Command>) {
        let mut retries = Retries::default();
        let mut pulse = Pulse::default();
        let mut next = Instant::now();
        loop {
            self.report(&mut pulse);
            if Instant::now() >= next {
                match self.load() {
                    Ok(ready) => return self.go_on(ready, retries).run(orders),
                    Err(_) if lock(&self.start).ending => return,
                    Err(Fault { error, slot }) => {
                        let now = Instant::now();
                        let again_in = retries.failed(now);
                        next = now + again_in;
                        // Full when nobody asks for the events.
                        let _ = self.tells.tell.try_send(Event::Failed {
                            how: Failure::NotStarted,
                            plugin: slot.and_then(|slot| self.name(slot)),
                            reason: error.to_string(),
                            again_in,
                        });
                    }
                }
            }
            // Nobody gives other orders before the plug-ins ran once.
            match orders.recv_timeout(WATCH) {
                Ok(_) | Err(RecvTimeoutError::Disconnected) => return,
                Err(RecvTimeoutError::Timeout) => {}
            }
        }
    }

    fn load(&mut self) -> Result<Ready, Fault> {
        let canceller = ChainCanceller::new();
        let (scan, switched) = {
            let mut start = lock(&self.start);
            if start.ending {
                return Err(HostError::Down.into());
            }
            start.running = Some(canceller.clone());
            (start.scan.clone(), start.switched())
        };
        for (slot, on) in switched {
            self.direct.off.retain(|off| *off != slot);
            if !on {
                self.direct.off.push(slot);
            }
        }
        let stops = (&canceller, &scan);
        let started = (self.direct).start(&self.application, &self.plugins, stops);
        lock(&self.start).running = None;
        started
    }

    /// The keeper of plug-ins that run.
    fn go_on(self, mut ready: Ready, mut retries: Retries) -> Watch {
        let Self {
            direct,
            shared,
            start,
            names,
            tells,
            ..
        } = self;
        retries.started(Instant::now());
        let _ = names.set(ready.chain.names().to_vec());
        for (slot, on) in lock(&start).runs() {
            ready.switch(slot, on);
        }
        (shared.latency).store(ready.latency, Ordering::Release);
        if let Some(memory) = &shared.far {
            (memory.keeps(Keeps::Latency)).store(ready.latency as u64, Ordering::Relaxed);
        }
        // Before it is looked at, as that may find that they are gone again.
        shared.unsettle(false);
        Watch::new(ready, shared, start, tells, direct.keeping(), retries)
    }

    /// What to call the plug-in at `slot` before it has said its name.
    fn name(&self, slot: usize) -> Option<String> {
        let file = || Some(self.plugins.get(slot)?.file.file_stem()?.to_string_lossy());
        (self.direct.names.get(slot).cloned()).or_else(|| Some(file()?.into_owned()))
    }

    fn report(&self, pulse: &mut Pulse) {
        self.shared.listen(pulse, Instant::now());
        let Some(memory) = &self.shared.far else {
            return;
        };
        *lock(&self.tells.status) = Status {
            quanta: memory.sound(Sound::Newest).load(Ordering::Relaxed),
            done: memory.plugins(Plugins::Done).load(Ordering::Relaxed),
            dry: self.shared.dry.load(Ordering::Relaxed),
            ..Status::default()
        };
    }
}
