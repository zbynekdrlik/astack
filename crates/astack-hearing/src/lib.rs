//! Tells speech, singing and music apart while they are heard.
//!
//! Each second it says how much there was of each, from 0 to 1. They do not
//! exclude each other: a song with a band is singing and music, a prayer over
//! soft keys is speech and music, a band alone is only music, and applause or a
//! quiet room is none of them. How loud it was it does not say;
//! `astack-loudness` does.
//!
//! The numbers are how sure the network was, as the mean of the second. Speech
//! has gaps between its words, so a second of clear speech is often under 0.5:
//! take the mean of some five seconds. The input may be soft or hot, from some
//! -60 dB of full scale up: it is brought to one level for the network, within
//! half a second when it becomes louder and some ten when it becomes softer.
//! Under -70 dB is a pause. After the start it takes a second or two until the
//! level is known.
//!
//! What it says is of the second that ended 1.6 seconds ago, because it needs to
//! hear what comes after. So it is for what may take its time, as which loudness
//! a programme should go for, and not for catching an entry.
//!
//! The network is that of FireRedVAD, Apache-2.0, see `model/README.md`; its
//! numbers were not changed. It was made for the sound of a recording, not of a
//! church: a singer who speaks into the song, a choir of the congregation or a
//! rap may come out as either. One second alone decides nothing; ask for some
//! that agree.
//!
//! It allocates only when it is made, but it computes for some tenths of a
//! millisecond at once every ten milliseconds, so it belongs beside the sound
//! thread rather than in it.

#![forbid(unsafe_code)]

mod level;
mod mel;
mod network;
mod resample;

use astack_core::SettingError;
use astack_core::setting::check;

use crate::level::Level;
use crate::mel::Mel;
use crate::network::Network;
use crate::resample::Resampler;

/// The network gives an answer so many times a second.
const A_SECOND: u32 = 100;
/// Nothing is louder than this, 18 dB over full scale, but a broken sample.
const LOUDEST: f32 = 8.0;

/// How sure the network was in one second, on the average, from 0 to 1.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Heard {
    /// Somebody speaks, also over music.
    pub speech: f32,
    /// Somebody sings, with a band or without.
    pub singing: f32,
    /// Instruments play.
    pub music: f32,
}

/// Listens to one sound.
pub struct Listener {
    resampler: Resampler,
    level: Level,
    mel: Mel,
    network: Network,
    /// What this second had so far, and how many answers that is.
    sum: [f32; 3],
    answers: u32,
    heard: Option<Heard>,
}

impl Listener {
    /// For sound at `rate`.
    ///
    /// # Errors
    ///
    /// Fails when `rate` is not between 16000 and 384000.
    pub fn new(rate: u32) -> Result<Self, SettingError> {
        check(&[("a rate (Hz) of", f64::from(rate), 16_000.0, 384_000.0)])?;
        Ok(Self {
            resampler: Resampler::new(rate),
            level: Level::new(),
            mel: Mel::new(),
            network: Network::new(),
            sum: [0.0; 3],
            answers: 0,
            heard: None,
        })
    }

    /// Takes the next samples, a stereo sound as the mean of its channels. True
    /// when another second was judged, so [`Listener::heard`] says something
    /// new. Of more than a second at once only the last is kept.
    pub fn feed(&mut self, samples: impl IntoIterator<Item = f32>) -> bool {
        let mut judged = false;
        for sample in samples {
            // A broken sample is silence or as loud as a hot one.
            let whole = if sample.is_finite() { sample } else { 0.0 };
            let answer = (self.resampler.push(whole.clamp(-LOUDEST, LOUDEST)))
                .and_then(|sample| self.mel.push(self.level.push(sample)))
                .and_then(|bands| self.network.push(bands));
            if let Some(answer) = answer {
                judged |= self.count(answer);
            }
        }
        judged
    }

    /// The last second that was judged; nothing before the first.
    #[must_use]
    pub fn heard(&self) -> Option<Heard> {
        self.heard
    }

    /// Something is missing between the last sample and the next: what was
    /// heard before is forgotten.
    pub fn restart(&mut self) {
        self.resampler.clear();
        self.level.clear();
        self.mel.clear();
        self.network.clear();
        self.sum = [0.0; 3];
        self.answers = 0;
        self.heard = None;
    }

    /// Adds an answer to its second. True when that is the last of it.
    fn count(&mut self, answer: [f32; 3]) -> bool {
        for (sum, answer) in self.sum.iter_mut().zip(answer) {
            *sum += answer;
        }
        self.answers += 1;
        if self.answers < A_SECOND {
            return false;
        }
        let [speech, singing, music] = self.sum.map(|sum| sum / A_SECOND as f32);
        self.heard = Some(Heard {
            speech,
            singing,
            music,
        });
        self.sum = [0.0; 3];
        self.answers = 0;
        true
    }
}
