//! What a keeper tells about its chain.

use std::fmt;
use std::time::Duration;

use serde::{Deserialize, Serialize};

/// What happened to a live chain.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Event {
    /// The process runs and gets the sound.
    Started { process: u32, latency: usize },
    /// The plug-ins were not done in time with so many quanta since the last
    /// report. The dry sound was heard instead.
    Missed { quanta: u64 },
    /// The chain goes on without its plug-ins. Its process is started again after
    /// `again_in`; one that is only too slow gets the sound again.
    Failed {
        how: Failure,
        /// The plug-in it happened in, when that is known.
        plugin: Option<String>,
        reason: String,
        again_in: Duration,
    },
    /// The process was started again, with the settings saved last. The
    /// plug-ins are heard as soon as their own delays are full.
    Back { process: u32 },
    /// A plug-in announced another delay: the way through the chain takes
    /// `frames` from now on. The plug-ins started from the beginning for it.
    LatencyChanged { frames: usize },
    /// A value of [`Keeper::set`](crate::Keeper::set) that the plug-in does not
    /// take. It is not tried again.
    NotSet {
        slot: usize,
        plugin: Option<String>,
        /// Its title, or "number" and its number, as it was set.
        setting: String,
        reason: String,
    },
}

impl Event {
    /// What a chain's status has of it.
    pub(crate) fn note(&self, status: &mut Status) {
        match *self {
            Self::Started { process, latency } => {
                (status.process, status.latency) = (Some(process), latency);
            }
            Self::Back { process } => status.process = Some(process),
            // Its process stays.
            Self::Failed {
                how: Failure::TooSlow,
                ..
            } => status.resting = true,
            Self::Failed { .. } => (status.process, status.resting) = (None, false),
            Self::LatencyChanged { frames } => status.latency = frames,
            Self::Missed { .. } | Self::NotSet { .. } => {}
        }
    }
}

/// Why a chain has to do without its plug-ins.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Failure {
    /// The process ended by itself.
    Crashed,
    /// The process does not come back from its work.
    Hung,
    /// A plug-in refused the sound, or gave back what cannot be heard.
    Unusable,
    /// The process did not start, at first or again.
    NotStarted,
    /// The plug-ins do not keep up with the sound, again and again. The process
    /// stays, so there is no `Back` when it gets the sound again.
    TooSlow,
}

impl fmt::Display for Event {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Started { process, latency } => {
                write!(f, "started, process {process}, {latency} frames of delay")
            }
            Self::Missed { quanta } => write!(f, "missed {quanta} quanta"),
            Self::Failed {
                how,
                plugin,
                reason,
                again_in,
            } => {
                f.write_str(match how {
                    Failure::Crashed => "crashed",
                    Failure::Hung => "hangs",
                    Failure::Unusable => "gives no sound that can be used",
                    Failure::NotStarted => "did not start",
                    Failure::TooSlow => "does not keep up",
                })?;
                if let Some(plugin) = plugin {
                    write!(f, " in {plugin}")?;
                }
                write!(f, " ({reason}), starts again ")?;
                match again_in.as_secs() {
                    0 => f.write_str("at once"),
                    seconds => write!(f, "in {seconds} s"),
                }
            }
            Self::Back { process } => write!(f, "back, process {process}"),
            Self::LatencyChanged { frames } => write!(f, "{frames} frames of delay from now on"),
            Self::NotSet {
                plugin,
                setting,
                reason,
                ..
            } => {
                let plugin = plugin.as_deref().unwrap_or("a plug-in");
                write!(f, "{setting} of {plugin} was not set: {reason}")
            }
        }
    }
}

/// A live chain in numbers. The counts begin when it was opened and go on when
/// its process is started again.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Status {
    /// The process the plug-ins run in; `None` while there is none.
    pub process: Option<u32>,
    /// The plug-ins are left out for a while, because they did not keep up
    /// ([`Failure::TooSlow`]).
    pub resting: bool,
    /// The way through the chain, in frames.
    pub latency: usize,
    /// Quanta of sound that came in.
    pub quanta: u64,
    /// Quanta the plug-ins finished.
    pub done: u64,
    /// Quanta they had not finished when they were to be heard.
    pub missed: u64,
    /// Quanta they finished, but later than that.
    pub late: u64,
    /// Quanta heard without the plug-ins, for whatever reason, although they
    /// were not switched off.
    pub dry: u64,
    /// How much of one processor's time the plug-ins took in the last second:
    /// 1 is all of it.
    pub load: f64,
    /// The longest they worked on one quantum.
    pub longest: Duration,
    /// The processor time of the whole process, windows included, and of those
    /// before it.
    pub cpu: Duration,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_event_says_what_happened_in_one_line() {
        let failed = |plugin: Option<&str>, seconds| Event::Failed {
            how: Failure::NotStarted,
            plugin: plugin.map(Into::into),
            reason: "no licence".into(),
            again_in: Duration::from_secs(seconds),
        };
        for (event, line) in [
            (
                failed(Some("Cut"), 0),
                "did not start in Cut (no licence), starts again at once",
            ),
            (
                failed(None, 10),
                "did not start (no licence), starts again in 10 s",
            ),
            (
                Event::Started {
                    process: 7,
                    latency: 240,
                },
                "started, process 7, 240 frames of delay",
            ),
            (Event::Missed { quanta: 3 }, "missed 3 quanta"),
            (Event::Back { process: 8 }, "back, process 8"),
            (
                Event::LatencyChanged { frames: 40 },
                "40 frames of delay from now on",
            ),
            (
                Event::NotSet {
                    slot: 0,
                    plugin: Some("Cut".into()),
                    setting: "Muted".into(),
                    reason: "no".into(),
                },
                "Muted of Cut was not set: no",
            ),
        ] {
            assert_eq!(event.to_string(), line);
        }
    }
}
