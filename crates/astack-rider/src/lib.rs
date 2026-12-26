//! Holds the loudness of a programme as an engineer at the fader does, by what
//! is heard: a preacher, a song, silence.
//!
//! Once a second it takes what [`astack_hearing`] heard and how loud the sound
//! was *before* the gain, and says which gain it would give. It touches no
//! sound; the application logs the gain beside what the engineer does, shows
//! it, or uses it. The engineer's hand and a mute are the application's matter
//! too.
//!
//! Speech and music have a range each, not a number. Within it nothing moves.
//!
//! - **Speech** is judged by its last 30 seconds, gaps between the words left
//!   out, and led back at 0.2 dB a second up and 0.3 down.
//! - **Music** is judged by the full passages of its last two and a half
//!   minutes, so a quiet verse or a climax does not count as the loudness of the
//!   song. It is led at 0.05 dB a second, and nothing is added while it is quiet.
//!   What is far too loud is therefore still too loud a minute later; a limiter
//!   belongs behind it.
//! - **When the kind changes** it goes at 1 dB a second for 15 seconds: in music
//!   back to the gain the last music had, in speech to where this speaker
//!   belongs. The very first music is led slowly up, as a song may begin softly.
//! - **In silence, applause and what is neither** the gain stays, and also
//!   while it is not sure whether the kind changes.
//!
//! It is late, and is meant to be: a kind is believed when it has lasted 8
//! seconds, after silence 3, and the network behind it needs some 4 more. An
//! application that knows what comes, by a scene, does better at that moment.
//! Somebody who speaks into a song longer than that is speech. A prayer over
//! soft keys is speech as well.
//!
//! It allocates nothing and cannot panic, but it sorts some hundred numbers a
//! second and belongs beside the sound thread.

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

mod kind;
mod lasting;

use astack_core::SettingError;
use astack_core::setting::check;
use astack_hearing::Heard;
use serde::{Deserialize, Serialize};

use crate::kind::Judge;
pub use crate::kind::Kind;
use crate::lasting::Lasting;

/// What was heard is told so many seconds late, so the loudness waits for it.
const LATE: usize = 2;
/// Up to this loudness there is a pause, in LUFS.
const PAUSE: f64 = -50.0;
/// Nothing is louder than this, in LUFS, but a broken sample.
const LOUDEST: f64 = 0.0;
/// For so many seconds after a change of the kind it goes fast, in dB a second.
const FRESH: u32 = 15;
const FAST: f64 = 1.0;
/// A speaker is judged after so many seconds.
const FIRST_WORDS: u32 = 4;
/// Up and down after that, in dB a second.
const SPEECH: (f64, f64) = (0.2, 0.3);
const MUSIC: (f64, f64) = (0.05, 0.05);
/// Music so many LU under its full passages is meant to be quiet.
const QUIET: f64 = 4.0;

/// Where a loudness may be, in LUFS, ends included.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Range {
    pub from_lufs: f64,
    pub to_lufs: f64,
}

/// What a [`Rider`] is set to.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RiderSettings {
    /// Where speech belongs. From -40 to 0.
    pub speech: Range,
    /// Where the full passages of music belong. From -40 to 0.
    pub music: Range,
    /// The most it changes the level, up or down, in dB, from 0 to 20.
    pub most_db: f64,
}

impl RiderSettings {
    fn check(&self) -> Result<(), SettingError> {
        let Self {
            speech,
            music,
            most_db,
        } = self;
        check(&[
            ("speech from (LUFS)", speech.from_lufs, -40.0, 0.0),
            ("speech to (LUFS)", speech.to_lufs, speech.from_lufs, 0.0),
            ("music from (LUFS)", music.from_lufs, -40.0, 0.0),
            ("music to (LUFS)", music.to_lufs, music.from_lufs, 0.0),
            ("a range (dB) of", *most_db, 0.0, 20.0),
        ])
    }
}

/// Follows one programme.
pub struct Rider {
    settings: RiderSettings,
    judge: Judge,
    /// The loudnesses that wait for what was heard, the oldest first.
    waiting: [f64; LATE],
    speech: Lasting<30>,
    music: Lasting<150>,
    /// The kind of the last sound that counted, and how many seconds it lasts.
    last: Option<Kind>,
    since: u32,
    /// The gain now, and the one each kind had last, in dB.
    gain: f64,
    speech_had: Option<f64>,
    music_had: Option<f64>,
}

impl Rider {
    /// # Errors
    ///
    /// Names a setting out of its range.
    pub fn new(settings: &RiderSettings) -> Result<Self, SettingError> {
        settings.check()?;
        Ok(Self {
            settings: *settings,
            judge: Judge::new(),
            waiting: [f64::NEG_INFINITY; LATE],
            speech: Lasting::new(),
            music: Lasting::new(),
            last: None,
            since: 0,
            gain: 0.0,
            speech_had: None,
            music_had: None,
        })
    }

    /// Sets it anew; the gain goes to its new place at its usual pace.
    ///
    /// # Errors
    ///
    /// Names a setting out of its range; then nothing changes.
    pub fn set(&mut self, settings: &RiderSettings) -> Result<(), SettingError> {
        settings.check()?;
        self.settings = *settings;
        Ok(())
    }

    /// What it takes the sound for; nothing in silence, applause and before the
    /// first sound.
    #[must_use]
    pub fn kind(&self) -> Option<Kind> {
        self.judge.kind()
    }

    /// The gain, in dB.
    #[must_use]
    pub fn gain_db(&self) -> f64 {
        self.gain
    }

    /// Takes a second: what the listener says now, and the loudness of the last
    /// three seconds (short-term) before the gain, in LUFS. Gives the gain in dB.
    /// To be called each time [`astack_hearing::Listener::feed`] is true.
    pub fn second(&mut self, heard: Heard, loudness: f64) -> f64 {
        self.judge.second(heard);
        let [now, next] = self.waiting;
        self.waiting = [next, loudness];
        if let Some(kind) = self.judge.sure()
            && now > PAUSE
        {
            self.follow(kind, now.min(LOUDEST));
        }
        self.gain
    }

    fn follow(&mut self, kind: Kind, loudness: f64) {
        if self.last != Some(kind) {
            self.last = Some(kind);
            self.since = 0;
            // It may be another speaker.
            self.speech.clear();
        }
        self.since = self.since.saturating_add(1);
        let fresh = self.since <= FRESH;
        let (to, (up, down)) = match kind {
            Kind::Speech => {
                self.speech.push(loudness);
                let to = if self.since < FIRST_WORDS {
                    self.speech_had.unwrap_or(self.gain)
                } else {
                    self.towards(self.settings.speech, self.speech.without_gaps())
                };
                (to, if fresh { (FAST, FAST) } else { SPEECH })
            }
            Kind::Music => {
                self.music.push(loudness);
                match self.music_had {
                    Some(had) if fresh => (had, (FAST, FAST)),
                    _ => {
                        let full = self.music.full();
                        let to = self.towards(self.settings.music, full);
                        let quiet = self.music.newest::<8>() < full - QUIET;
                        let to = if quiet { to.min(self.gain) } else { to };
                        (to, (MUSIC.0, if fresh { FAST } else { MUSIC.1 }))
                    }
                }
            }
        };
        let most = self.settings.most_db;
        self.gain += (to.clamp(-most, most) - self.gain).clamp(-down, up);
        match kind {
            // On the way back to the last gain it is not yet that of this sound.
            Kind::Speech if self.since < FIRST_WORDS => {}
            Kind::Speech => self.speech_had = Some(self.gain),
            Kind::Music if fresh => {}
            Kind::Music => self.music_had = Some(self.gain),
        }
    }

    /// The gain nearest to the one now that brings `loudness` into `range`.
    fn towards(&self, range: Range, loudness: f64) -> f64 {
        self.gain
            .clamp(range.from_lufs - loudness, range.to_lufs - loudness)
    }
}

#[cfg(test)]
mod tests;
