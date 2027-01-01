//! Added by astack: quanta from a program other than the application, which the realtime worker
//! takes instead of those of the application's endpoint while a source is installed.

use std::io;
use std::sync::{Mutex, MutexGuard, PoisonError};

use plughost_core::ipc::AudioSamples;
use plughost_core::{BlockContext, Events, InputError, Sample};

use super::{Pipeline, audio};

/// Where quanta come from, and where their sound goes.
pub trait Source: Send {
    /// The worker starts, or the plugins were reset: what they held is gone.
    fn began(&mut self);
    /// Returns when there may be a quantum, and soon enough for a command of the application to
    /// be obeyed when there is none.
    fn wait(&mut self);
    /// Puts the next quantum into `input`, one channel after the other, and says how many frames
    /// it has; `None` when there is none. The channels have room for the longest quantum, and are
    /// left as long as this one.
    fn next(&mut self, input: &mut [Vec<f32>]) -> Option<usize>;
    /// What came of that quantum.
    fn done(&mut self, done: Done<'_>);
}

/// What came of a quantum.
#[derive(Clone, Copy, Debug)]
pub enum Done<'a> {
    /// The chain's output.
    Sound {
        /// Its channels, each with at least the quantum's frames.
        output: &'a [Vec<f32>],
        /// The chain's latency in frames.
        latency: u32,
        /// A plugin reported another one, which a reset applies.
        latency_changed: bool,
    },
    /// The chain refused it, in this slot if that is known.
    Refused(Option<usize>),
}

struct Installed {
    source: Box<dyn Source>,
    output: Vec<Vec<f32>>,
    events: Events,
}

static INSTALLED: Mutex<Option<Installed>> = Mutex::new(None);

/// Has the realtime worker of this process take its quanta from `source`. Called before
/// [`run`](crate::run).
pub fn install(source: Box<dyn Source>) {
    *lock() = Some(Installed {
        source,
        output: Vec::new(),
        events: Events::for_block(),
    });
}

fn lock() -> MutexGuard<'static, Option<Installed>> {
    INSTALLED.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The installed source, which the worker holds as long as it runs.
pub(super) struct Sourced(MutexGuard<'static, Option<Installed>>);

impl Sourced {
    /// With room for the chain's output, before the first quantum.
    pub(super) fn enter(pipeline: &Pipeline) -> Option<Sourced> {
        let mut installed = lock();
        let config = pipeline.audio_config.as_ref()?;
        let source = installed.as_mut()?;
        source.output = vec![vec![0.0; config.max_block_size]; config.output_channels()];
        source.source.began();
        Some(Sourced(installed))
    }

    pub(super) fn began(&mut self) {
        if let Some(installed) = self.0.as_mut() {
            installed.source.began();
        }
    }

    pub(super) fn wait(&mut self) {
        if let Some(installed) = self.0.as_mut() {
            installed.source.wait();
        }
    }

    /// Processes the next quantum. False when there is none.
    pub(super) fn quantum(&mut self, pipeline: &mut Pipeline) -> bool {
        let Some(installed) = self.0.as_mut() else {
            return false;
        };
        let Some(mut transport) = pipeline.realtime.take() else {
            return false;
        };
        let input = transport.input();
        let frames = match input {
            AudioSamples::F32(channels) => installed.source.next(channels),
            AudioSamples::F64(_) => None,
        };
        if let Some(frames) = frames {
            let context = BlockContext::new(frames);
            let automation = plughost_core::render::BlockAutomation::new(&[], &[]);
            let Installed {
                source,
                output,
                events,
            } = installed;
            let mut sink = Sink { source, output };
            // Neither end of this can fail.
            let _ = audio::process(pipeline, input, &context, automation, events, &mut sink);
        }
        pipeline.realtime = Some(transport);
        frames.is_some()
    }
}

struct Sink<'a> {
    source: &'a mut Box<dyn Source>,
    output: &'a mut Vec<Vec<f32>>,
}

impl audio::Sink for Sink<'_> {
    fn fail(&mut self, slot: Option<usize>, _failed: audio::Failed) -> io::Result<()> {
        self.source.done(Done::Refused(slot));
        Ok(())
    }

    fn reject(&mut self, slot: Option<usize>, _error: InputError) -> io::Result<()> {
        self.source.done(Done::Refused(slot));
        Ok(())
    }

    fn complete<S: Sample>(
        &mut self,
        output: &[&[S]],
        _events: &Events,
        _slot_events: &[Events],
        timing: audio::ChainTiming,
        _refused: &[u64],
    ) -> io::Result<()> {
        for (to, from) in self.output.iter_mut().zip(output) {
            for (to, from) in to.iter_mut().zip(*from) {
                *to = from.to_f64() as f32;
            }
        }
        self.source.done(Done::Sound {
            output: self.output,
            latency: timing.latency,
            latency_changed: timing.latency_changed,
        });
        Ok(())
    }
}
