//! The plug-ins' process as a child of this one: the way of the sound to it and
//! back, by plughost.

use std::ffi::OsString;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use plughost::{
    BlockContext, ChainCanceller, ChainSlot, Events, FallbackReason, HostIdentity, RealtimeConfig,
    RealtimeEndpoint, RealtimeOutput, ScanControl, SpawnOptions, Timeouts,
};

use crate::chain::{Chain, Fault, HostError, Places, Plugin, Sound};
use crate::gather::Single;
use crate::held::{Given, Held, Lost, Settings};
use crate::keeper::{Keeper, Keeping};
use crate::live::{AHEAD, Setting, added};
use crate::room::Room;
use crate::way::{Answer, Came, Shared, Since};

/// How the sound goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Pace {
    /// Never waiting for the plug-ins: each quantum brings back the one
    /// [`AHEAD`] before it.
    Live,
    /// Each quantum brings back itself, and may wait for that
    /// ([`Here::wait_while`]). Whoever hands the sound on has the time of
    /// [`AHEAD`] quanta for it, so the delay told is the same.
    InStep,
}

impl Pace {
    fn ahead(self) -> usize {
        match self {
            Self::Live => AHEAD,
            Self::InStep => 0,
        }
    }

    fn config(self, quantum: usize) -> RealtimeConfig {
        let config = RealtimeConfig::new(quantum);
        match self {
            Self::Live => config.with_latency(AHEAD),
            Self::InStep => config.with_patience(AHEAD),
        }
    }
}

/// The half of a chain in a process of this one's that the sound runs through.
pub(crate) struct Here {
    endpoint: RealtimeEndpoint,
    shared: Arc<Shared>,
    pace: Pace,
    /// Counts the starts of the plug-ins, 0 before the first quantum.
    generation: u64,
    since: Since,
    events: Events,
    produced: Events,
}

/// Starts a process with `plugins` in it, stereo. `application` is the
/// executable that calls [`run_if_helper`](crate::run_if_helper). While it
/// starts, a plug-in may take as long as `patience` for an answer. Those at `off`
/// begin switched off, and all of them with what is `held`.
pub(crate) fn open(
    application: &Path,
    plugins: &[Plugin],
    setting: &Setting,
    pace: Pace,
    (off, held): (&[usize], Held),
    patience: Duration,
    canceller: &ChainCanceller,
) -> Result<(Here, Keeper), HostError> {
    let &Setting {
        rate,
        quantum,
        ref room,
        ref variables,
        ..
    } = setting;
    let sound = Sound {
        rate,
        block: quantum,
        live: true,
    };
    let Started { ready, endpoint } = start(
        application,
        plugins,
        sound,
        Places {
            off,
            ..Places::default()
        },
        (room, variables),
        &pace.config(quantum),
        patience,
        canceller,
        &ScanControl::default(),
    )?;
    // What plughost does not know of.
    let unknown = added(quantum) - pace.ahead() * quantum;
    let latency = ready.latency + unknown;
    let longest = added(quantum) + rate as usize;
    if latency > longest {
        return Err(HostError::TooLong { frames: latency });
    }
    let shared = Arc::new(Shared::new(latency));
    let here = Here {
        endpoint,
        shared: Arc::clone(&shared),
        pace,
        generation: 0,
        since: Since::Opened,
        events: Events::new(),
        produced: Events::for_block(),
    };
    let keeper = Keeper::start(
        ready,
        shared,
        Keeping {
            added: unknown,
            longest,
            patience,
        },
        held,
    )?;
    Ok((here, keeper))
}

/// A process whose plug-ins wait for sound.
pub(crate) struct Started {
    pub(crate) ready: Ready,
    pub(crate) endpoint: RealtimeEndpoint,
}

/// What the one who looks after it needs of it.
pub(crate) struct Ready {
    pub(crate) chain: Chain,
    pub(crate) snapshot: Vec<ChainSlot>,
    /// As plughost knows it.
    pub(crate) latency: usize,
}

impl Ready {
    /// Gives the plug-ins what is held for them, before anybody looks after the
    /// process.
    pub(crate) fn hold(&mut self, held: &Held) -> Vec<Lost> {
        hold(&mut self.chain, held)
    }

    /// Switches a plug-in before anybody looks after the process.
    pub(crate) fn switch(&mut self, slot: usize, on: bool) {
        if let Some(slot) = self.snapshot.get_mut(slot) {
            slot.host_bypass = !on;
        }
        // One that fails now is found by whoever looks after it, and the next
        // one has the change.
        let _ = self.chain.inner.set_host_bypass(slot, !on);
    }
}

/// Gives the plug-ins of a process that has just been started what is held for
/// them. They have it with the first sound they get.
pub(crate) fn hold(chain: &mut Chain, held: &Held) -> Vec<Lost> {
    let names = chain.names().to_vec().into_iter().enumerate();
    let settings = names.map(|(slot, name)| {
        let knobs = chain.knobs(slot)?.into_iter();
        Ok((name, knobs.map(|knob| (knob.id, knob.title)).collect()))
    });
    let Ok(settings) = settings.collect::<Result<Vec<Settings>, HostError>>() else {
        // One that fails now is found by whoever looks after it, and the next
        // process gets everything.
        held.begin_again();
        return Vec::new();
    };
    let mut lost = held.begin(settings);
    lost.extend(give(chain, held));
    lost
}

pub(crate) fn give(chain: &mut Chain, held: &Held) -> Vec<Lost> {
    held.give(|slot, id, _, at| {
        // Behind, it would not even be asked.
        let (Some(id), Ok(false)) = (id, chain.inner.is_behind()) else {
            return Given::Later;
        };
        match chain.inner.set_parameter(slot, id, at) {
            // One that is busy was asked and comes to it.
            Ok(()) | Err(plughost::Error::Busy) => Given::Yes,
            Err(error @ (plughost::Error::Operation { .. } | plughost::Error::Input { .. })) => {
                Given::Never(crate::chain::whole(&error))
            }
            Err(_) => Given::Later,
        }
    })
}

/// Starts one in `place`, its room with its variables.
#[allow(clippy::too_many_arguments)]
pub(crate) fn start(
    application: &Path,
    plugins: &[Plugin],
    sound: Sound,
    places: Places<'_>,
    (room, variables): (&Room, &[(OsString, OsString)]),
    config: &RealtimeConfig,
    patience: Duration,
    canceller: &ChainCanceller,
    scan: &ScanControl,
) -> Result<Started, Fault> {
    // A chain that waits for an answer is not looked after, so how long that may
    // be is not left to plughost.
    let mut timeouts = Timeouts::default();
    timeouts.load = Duration::from_secs(60);
    timeouts.control = patience;
    let mut options = SpawnOptions::new(HostIdentity::default(), timeouts);
    options.canceller = Some(canceller.clone());
    let mut chain = Chain::start(
        application,
        plugins,
        sound,
        places,
        options,
        scan,
        (room, variables),
    )?;
    let snapshot = chain.inner.snapshot()?.slots;
    // The dry sound is ours, not plughost's `Fallback::Dry`: plughost plays
    // the plug-ins as soon as they run again, when their own delays are
    // still empty, and that is silence (smixer#4).
    let endpoint = chain.inner.realtime_endpoint(config)?;
    let latency = chain.inner.start_realtime()? as usize;
    let ready = Ready {
        chain,
        snapshot,
        latency,
    };
    Ok(Started { ready, endpoint })
}

impl Here {
    /// In step, a quantum waits for its sound as long as `wait` says so. It is
    /// asked again and again, and may sleep.
    pub(crate) fn wait_while(&mut self, wait: impl FnMut() -> bool + Send + 'static) {
        self.endpoint.wait_while(wait);
    }

    /// The way through the whole chain, in frames.
    pub(crate) fn latency(&self) -> usize {
        self.shared.latency.load(Ordering::Acquire)
    }

    /// Hands a quantum over, and puts what comes back into `played`.
    pub(crate) fn next(&mut self, coming: &Single, played: &mut Single) -> Answer {
        let [left, right] = played;
        let outcome = self.endpoint.process_audio_f32(
            &BlockContext::new(coming[0].len()),
            &[&coming[0], &coming[1]],
            &mut [left, right],
            &[],
            &self.events,
            &mut self.produced,
        );
        let came = match outcome {
            Ok(RealtimeOutput::Processed) => Came::Sound,
            Ok(RealtimeOutput::Fallback(FallbackReason::Priming)) => Came::NotYet,
            Ok(RealtimeOutput::Fallback(FallbackReason::Missed)) => Came::Late,
            _ => Came::Nothing,
        };
        let before = std::mem::replace(&mut self.generation, self.endpoint.generation());
        // Live, the first quanta after a start bring nothing back.
        let began = self.pace == Pace::InStep && ![0, self.generation].contains(&before);
        let came = if began { Came::NotYet } else { came };
        self.since.count(came);
        // Asked after the endpoint, which follows a new start by itself: the
        // keeper raised `unsettled` before that start, so sound of it is never
        // taken for sound of the old one.
        let settled = !self.shared.unsettled.load(Ordering::Acquire);
        Answer {
            came,
            since: self.since,
            settled,
            latency: self.latency(),
        }
    }

    /// The next quantum was lost, and what the plug-ins still have inside is of
    /// before it.
    pub(crate) fn miss(&mut self) -> Answer {
        self.since.count(Came::Nothing);
        Answer {
            came: Came::Nothing,
            since: self.since,
            settled: false,
            latency: self.latency(),
        }
    }
}
