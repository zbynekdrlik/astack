//! Holds the loudness of a programme as an engineer at the fader does, who
//! knows what is happening: a sermon, a song, a pause.
//!
//! It does not guess. The application knows from the scene of the event, from
//! the player of the songs and from the mutes whether somebody speaks or the
//! band plays, and tells it each second, with the loudness *before* the gain.
//! It says which gain it would give, and touches no sound; the application logs
//! that beside what the engineer does, shows it, or uses it. The engineer's
//! hand is the application's matter too.
//!
//! Speech and music have a range each, not a number. Within it nothing moves.
//! The range of speech is that of EBU R 128 when it is told the loudness of the
//! words (`LoudnessWindow::words` of `astack-loudness`). The short-term loudness
//! has the pauses in it, and who is led by that ends louder by half a LU to
//! three, each speaker by another amount.
//!
//! - **Speech** is judged by its last 30 seconds, gaps between the words left
//!   out, and led back at 0.2 dB a second up and 0.3 down. When it begins after
//!   music or 5 seconds of nothing, it may be another speaker: for 15 seconds it
//!   goes at 1 dB a second to where this one belongs. With
//!   [`mood`](RiderSettings::mood) the last five minutes count beside the 30
//!   seconds, so that a speaker who is soft for a while stays soft. What comes
//!   out more than 4 LU over the range goes down at 1 dB a second, and who is
//!   6 LU louder than the last minutes in six of 8 seconds, and over the
//!   range, is another speaker, also without a pause. When the one before is
//!   back within 5 minutes, that one is known by the loudness, and the
//!   louder one does not count any more.
//! - **Music** is judged by the full passages of its last two and a half
//!   minutes, so a quiet verse or a climax does not count as the loudness of the
//!   song. It is led at 0.05 dB a second, and nothing is added while it is quiet
//!   or loud enough. Quiet is what is softer than those full passages: music
//!   that goes on softly for more than two minutes is taken for soft music and
//!   led up. What comes out more than 3 LU over the range for some seconds is no
//!   climax and goes down at 1 dB a second. A limiter belongs behind it.
//! - **When music begins**, after the same, it goes at 1 dB a second back to
//!   the gain the last music had, as far as what plays now allows. The very
//!   first music is led slowly up, as a song may begin softly.
//! - **In a pause** and while nothing is told the gain stays, even when the
//!   settings change.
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

mod lasting;

use astack_core::SettingError;
use astack_core::setting::check;
use serde::{Deserialize, Serialize};

use crate::lasting::Lasting;

/// Up to this loudness there is a pause, in LUFS.
const PAUSE: f64 = -50.0;
/// Nothing is louder than this, in LUFS, but a broken sample.
const LOUDEST: f64 = 0.0;
/// After a change the loudness of three seconds holds the sound before it for
/// so many.
const SETTLES: u32 = 2;
/// So many more of speech right after a sound: a rest of it is as loud in the
/// words of somebody soft as it was, and they are gaps beside it.
const REST: u32 = 1;
/// After so many seconds of nothing the same kind begins anew.
const AWAY: u32 = 5;
/// The pace towards a new sound, in dB a second.
const FAST: f64 = 1.0;
/// So many seconds a speaker is new, and judged from this one on.
const FRESH: u32 = 15;
const FIRST_WORDS: u32 = 4;
/// After so many seconds the way back to the gain of the last music ends, as far
/// as it came.
const WAY: u32 = 30;
/// Up and down else, in dB a second.
const SPEECH: (f64, f64) = (0.2, 0.3);
const MUSIC: (f64, f64) = (0.05, 0.05);
/// Music so many LU under its full passages is meant to be quiet.
const QUIET: f64 = 4.0;
/// How loud music is now is that of so many seconds.
const NOW: u32 = 8;
/// Music so many LU over its range is no climax, and speech no mood.
const CLIMAX: f64 = 3.0;
/// Speech of so many seconds, so many LU over its range, is too loud at once.
const PHRASE: u32 = 3;
const TOO_LOUD: f64 = 4.0;
/// Somebody is another one who is so many LU louder than the last minutes, in
/// most of the seconds of `NOW`.
const LOUDER: f64 = 6.0;
/// Nothing counts for more than so many LU over the last minutes, unless a fifth
/// of the last seconds do: a thump or a shout does not tell how loud somebody
/// speaks.
const SHOUT: f64 = 6.0;
/// The one before is back who is so near to how loud that one was, for so many
/// seconds but one, up to so many after.
const LIKE: f64 = 3.0;
const SENTENCE: u32 = 12;
const BACK: u32 = 300;

/// What is happening.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// Somebody speaks, also over soft keys.
    Speech,
    /// The band plays, singers or not.
    Music,
}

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
    /// How much of the mood stays in speech, from 0 to 1: at 0 whatever lasts
    /// longer than half a minute is led back into the range, at 1 a speaker who
    /// is softer for some minutes stays so, and one who is louder up to 3 LU
    /// over the range.
    #[serde(default)]
    pub mood: f64,
}

impl RiderSettings {
    fn check(&self) -> Result<(), SettingError> {
        let Self {
            speech,
            music,
            most_db,
            mood,
        } = self;
        check(&[
            ("speech from (LUFS)", speech.from_lufs, -40.0, 0.0),
            ("speech to (LUFS)", speech.to_lufs, speech.from_lufs, 0.0),
            ("music from (LUFS)", music.from_lufs, -40.0, 0.0),
            ("music to (LUFS)", music.to_lufs, music.from_lufs, 0.0),
            ("a range (dB) of", *most_db, 0.0, 20.0),
            ("the mood", *mood, 0.0, 1.0),
        ])
    }
}

/// The speaker before, who gave way to a louder one without a pause.
#[derive(Clone, Copy)]
struct Before {
    minutes: Lasting<300>,
    /// How loud the louder one began.
    louder: f64,
}

/// Follows one programme.
pub struct Rider {
    settings: RiderSettings,
    speech: Lasting<30>,
    /// How loud these 30 seconds were, for the last five minutes.
    minutes: Lasting<300>,
    before: Option<Before>,
    music: Lasting<150>,
    /// What was told last, and how many seconds are still to be left out.
    told: Option<Kind>,
    settles: u32,
    /// How loud the newest second was.
    newest: f64,
    /// The kind that is followed, how many seconds of it counted, and for how
    /// many nothing was told since.
    last: Option<Kind>,
    lasts: u32,
    away: u32,
    /// The gain now, in dB.
    gain: f64,
    /// The gain music had last, and whether it is still on the way back to it.
    music_had: Option<f64>,
    returns: bool,
}

impl Rider {
    /// # Errors
    ///
    /// Names a setting out of its range.
    pub fn new(settings: &RiderSettings) -> Result<Self, SettingError> {
        settings.check()?;
        Ok(Self {
            settings: *settings,
            speech: Lasting::new(),
            minutes: Lasting::new(),
            before: None,
            music: Lasting::new(),
            told: None,
            settles: 0,
            newest: f64::NEG_INFINITY,
            last: None,
            lasts: 0,
            away: 0,
            gain: 0.0,
            music_had: None,
            returns: false,
        })
    }

    /// Goes on from a gain that is given already, as after a restart of the
    /// application. One beyond `most_db` is led back within it.
    ///
    /// # Errors
    ///
    /// Names a setting out of its range, or a gain over 20 dB up or down.
    pub fn at(settings: &RiderSettings, gain_db: f64) -> Result<Self, SettingError> {
        check(&[("the gain (dB)", gain_db, -20.0, 20.0)])?;
        let mut it = Self::new(settings)?;
        it.gain = gain_db;
        Ok(it)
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

    /// The gain, in dB.
    #[must_use]
    pub fn gain_db(&self) -> f64 {
        self.gain
    }

    /// To be called once a second. Takes what is happening, nothing for what
    /// should not move the gain (applause, a video, all muted), and the
    /// loudness of the last three seconds before the gain, in LUFS: of speech
    /// that of its words, of music the short-term one. Gives the gain in dB.
    ///
    /// After a change the first two seconds are left out, as that loudness still
    /// holds the sound before it; a flicker as short as that changes nothing. Of
    /// speech right after a sound that was louder than this speaker, or before
    /// somebody new, it is three, as a rest of that would count as the speaker.
    ///
    /// Somebody who is softer than the one before is told apart only by what is
    /// between them, so a silence should be told as nothing.
    pub fn second(&mut self, kind: Option<Kind>, loudness: f64) -> f64 {
        if self.told != kind {
            self.told = kind;
            let has_rest = kind == Some(Kind::Speech) && self.was_louder();
            self.settles = SETTLES + if has_rest { REST } else { 0 };
        }
        self.newest = loudness;
        let settled = self.settles == 0;
        self.settles = self.settles.saturating_sub(1);
        if kind.is_none() {
            self.away = self.away.saturating_add(1);
        }
        if let Some(kind) = kind
            && settled
        {
            self.follow(kind, loudness);
        }
        self.gain
    }

    /// Whether the newest second was louder than the speaker who may go on now,
    /// or heard at all when that is somebody new.
    fn was_louder(&self) -> bool {
        let goes_on = self.last == Some(Kind::Speech) && self.away < AWAY;
        let speaker = if goes_on {
            self.speech.speech(u32::MAX, LOUDEST)
        } else {
            PAUSE
        };
        self.newest > speaker.max(PAUSE)
    }

    fn follow(&mut self, kind: Kind, loudness: f64) {
        if self.last != Some(kind) || self.away >= AWAY {
            self.last = Some(kind);
            self.lasts = 0;
            self.speech.clear();
            self.minutes.clear();
            self.before = None;
            self.returns = self.music_had.is_some();
        }
        self.away = 0;
        if loudness > PAUSE {
            let now = loudness.min(LOUDEST);
            self.lasts = self.lasts.saturating_add(1);
            let (to, up, down) = match kind {
                Kind::Speech => self.speech(now),
                Kind::Music => {
                    let (to, up, down) = self.music(now);
                    (self.within(to), up, down)
                }
            };
            self.gain = to.clamp(self.gain - down, self.gain + up);
            if kind == Kind::Music {
                self.returns &= self.music_had != Some(self.gain) && self.lasts < WAY;
                if !self.returns {
                    self.music_had = Some(self.gain);
                }
            }
        }
    }

    /// How loud a louder one is who took over without a pause.
    fn louder(&self) -> Option<f64> {
        // Six of eight seconds are as loud as this.
        let now = self.speech.reached(1, 4, NOW);
        let is_louder = self.lasts > FRESH
            && now > self.minutes.middle(u32::MAX) + LOUDER
            && now + self.gain > self.settings.speech.to_lufs;
        is_louder.then_some(now)
    }

    /// The minutes of the softer one before, when that one speaks again.
    fn back(&self) -> Option<Lasting<300>> {
        let Before { minutes, louder } = self.before?;
        let was = minutes.middle(u32::MAX);
        let is_like = (self.speech.speech(SENTENCE, LOUDEST) - was).abs() < LIKE;
        let is_softer = self.speech.reached(5, 6, SENTENCE) < was.midpoint(louder);
        let is_back = is_like && is_softer && (SENTENCE..BACK).contains(&self.lasts);
        is_back.then_some(minutes)
    }

    /// Looks whether another one speaks now than before.
    fn turn(&mut self) {
        if let Some(louder) = self.louder() {
            let minutes = std::mem::replace(&mut self.minutes, Lasting::new());
            self.before = Some(Before { minutes, louder });
            self.speech.keep(1);
            self.lasts = 1;
        } else if let Some(minutes) = self.back() {
            // Not at the pace for somebody new: soft keys in a pause of the louder
            // one may sound like that as well.
            self.minutes = minutes;
            self.before = None;
            self.speech.keep(SENTENCE);
            self.lasts = FRESH + 1;
        }
    }

    /// Where the gain goes in speech, and how fast up and down.
    fn speech(&mut self, loudness: f64) -> (f64, f64, f64) {
        self.speech.push(loudness);
        self.turn();
        let shout = if self.lasts > FRESH {
            let shout = self.minutes.middle(u32::MAX) + SHOUT;
            shout.max(self.speech.full(u32::MAX))
        } else {
            LOUDEST
        };
        let lately = self.speech.speech(u32::MAX, shout);
        self.minutes.push(lately);
        let to = if self.lasts < FIRST_WORDS {
            self.gain
        } else {
            self.speech_goes(lately)
        };
        // Down at once as far as it is too loud, and never slower for that.
        let most = self.settings.speech.to_lufs + TOO_LOUD - self.speech.middle(PHRASE);
        (to.min(most.max(-self.settings.most_db)), FAST, FAST)
    }

    /// The gain in a second from now, when nothing is too loud at once.
    fn speech_goes(&self, lately: f64) -> f64 {
        let mood = self.settings.mood;
        let judged = (1.0 - mood) * lately + mood * self.minutes.middle(u32::MAX);
        // However loud the mood, the last half minute does not stay further over
        // the range.
        let to = self.towards(self.settings.speech, judged.max(lately - CLIMAX));
        let to = self.within(to);
        let (up, down) = if self.lasts <= FRESH {
            (FAST, FAST)
        } else {
            SPEECH
        };
        to.clamp(self.gain - down, self.gain + up)
    }

    /// Where the gain goes in music, and how fast up and down.
    fn music(&mut self, loudness: f64) -> (f64, f64, f64) {
        self.music.push(loudness);
        let range = self.settings.music;
        let now = self.music.newest(self.lasts.min(NOW));
        if let Some(had) = self.music_had.filter(|_| self.returns) {
            // As loud as it was since it began, so that a verse is not lifted.
            let loudest = self.music.full(self.lasts).max(now);
            return (had.min(range.to_lufs - loudest), FAST, FAST);
        }
        let most = range.to_lufs + CLIMAX - now;
        if self.gain > most {
            return (most, FAST, FAST);
        }
        let full = self.music.full(u32::MAX);
        let to = self.towards(range, full);
        let enough = now + self.gain > range.from_lufs;
        let to = if enough || now < full - QUIET {
            to.min(self.gain)
        } else {
            to
        };
        (to, MUSIC.0, MUSIC.1)
    }

    /// A gain no further up or down than it may be.
    fn within(&self, gain: f64) -> f64 {
        gain.clamp(-self.settings.most_db, self.settings.most_db)
    }

    /// The gain nearest to the one now that brings `loudness` into `range`.
    fn towards(&self, range: Range, loudness: f64) -> f64 {
        self.gain
            .clamp(range.from_lufs - loudness, range.to_lufs - loudness)
    }
}

#[cfg(test)]
mod tests;
