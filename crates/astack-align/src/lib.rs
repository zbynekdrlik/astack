//! How much later one input hears the same sound than another, found while
//! both run.
//!
//! The two are cut into windows of five seconds. In each they are slid along
//! each other to find where they are most alike, between 80 Hz and 8 kHz. Before
//! that every moment and every band of them is made equally loud, so that
//! neither the level nor an equaliser on the way matters much, and no click or
//! tone speaks for all. A window has an opinion only when its best place stands
//! out from all others. An offset is told when three of the last five opinions
//! agree, so one wrong window changes nothing and a real change is seen after
//! three. The first answer comes after 15 seconds of common sound and twice the
//! largest offset looked for.
//!
//! It works where one input is heard in the other: a voice that comes over the
//! air into the hall's microphone, or a source in a finished mix. What it tells
//! is when the sound *arrives*, the way through the air included. Unrelated
//! sounds have no offset, and none is told.
//!
//! What it cannot know:
//!
//! - When the same sound comes by two ways, over the air and by crosstalk, or
//!   straight and by a strong echo, the clearer one is told. That need not be
//!   the louder or the earlier one.
//! - A broadband noise that is the same in both inputs and only some 25 dB softer
//!   than the voice hides the voice, and an offset of 0 may be told.
//! - A loop that repeats itself exactly, with an offset beyond the range looked
//!   for, is found where it repeats.
//! - Two people who speak in turn before two microphones have an offset each, and
//!   that of whoever spoke for the last three windows is told.
//!
//! So an offset that would be a surprise is to be shown, not acted upon.
//!
//! It does not belong in the sound thread: it allocates, and with each window it
//! computes for some tenths of a second, at 96 kHz and with ten seconds to look
//! through for some seconds.

#![forbid(unsafe_code)]

mod correlator;

use std::collections::VecDeque;

use astack_core::SettingError;
use astack_core::setting::check;

use crate::correlator::{Correlator, Opinion};

/// The length of a window, seconds.
const WINDOW: u32 = 5;
/// So many of the last opinions are looked at, and so many must agree.
const LAST: usize = 5;
const AGREE: usize = 3;
/// Opinions this close agree, seconds. An equaliser that moves shifts the peak
/// a little.
const CLOSE: f64 = 0.000_25;

/// What is known about two inputs.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Offset {
    /// So many frames the second input is behind the first; negative when it
    /// is ahead.
    pub frames: i64,
    /// The opinions that agree on it, of the last five.
    pub agree: usize,
    /// How far these lie apart, in frames, a quarter of a millisecond at most.
    /// When it is seldom 0 and `frames` goes on moving, the two do not run by
    /// one clock.
    pub spread: u64,
    /// The sound is upside down in the second input.
    pub inverted: bool,
    /// So long no window agreed on it, in seconds.
    pub seconds_ago: u32,
}

/// Listens to two inputs that run by one clock. Two clocks that differ by 10
/// parts in a million are followed, with 60 mostly nothing is told.
pub struct Finder {
    correlator: Correlator,
    /// The largest offset looked for, frames.
    far: usize,
    /// A window's length, frames.
    length: usize,
    /// Opinions so many frames apart agree.
    close: u64,
    first: Vec<f64>,
    second: Vec<f64>,
    /// The last opinions, each with the number of its window.
    opinions: VecDeque<(u32, Opinion)>,
    /// Windows heard so far.
    windows: u32,
}

impl Finder {
    /// For inputs at `rate`, with offsets of up to `farthest_ms` both ways.
    ///
    /// # Errors
    ///
    /// Fails when `farthest_ms` is not between 10 and 10000, or `rate` not
    /// between 8000 and 384000.
    pub fn new(rate: u32, farthest_ms: f64) -> Result<Self, SettingError> {
        check(&[
            ("the largest offset (ms) of", farthest_ms, 10.0, 10_000.0),
            ("a rate (Hz) of", f64::from(rate), 8_000.0, 384_000.0),
        ])?;
        let far = (farthest_ms / 1_000.0 * f64::from(rate)) as usize;
        let length = (WINDOW * rate) as usize;
        Ok(Self {
            correlator: Correlator::new(length, far, rate),
            far,
            length,
            close: (CLOSE * f64::from(rate)).ceil() as u64,
            first: Vec::with_capacity(length + 2 * far),
            second: Vec::with_capacity(length + 2 * far),
            opinions: VecDeque::with_capacity(LAST),
            windows: 0,
        })
    }

    /// Takes the next frames, each as (first input, second input). True when a
    /// window came to its end, so [`Finder::offset`] may say something else.
    pub fn feed(&mut self, frames: impl IntoIterator<Item = (f32, f32)>) -> bool {
        // A broken sample is silence.
        let whole = |x: f32| if x.is_finite() { f64::from(x) } else { 0.0 };
        let mut judged = false;
        for (first, second) in frames {
            self.first.push(whole(first));
            self.second.push(whole(second));
            if self.first.len() == self.length + 2 * self.far {
                self.judge();
                judged = true;
            }
        }
        judged
    }

    /// Something is missing between the last frame and the next, or an input
    /// was changed: what was heard before is forgotten.
    pub fn restart(&mut self) {
        self.first.clear();
        self.second.clear();
        self.opinions.clear();
        self.windows = 0;
    }

    /// What the last opinions agree on; nothing when they do not, or when there
    /// are too few.
    #[must_use]
    pub fn offset(&self) -> Option<Offset> {
        let agreeing = |(_, with): &(u32, Opinion)| {
            let mut group: Vec<(u32, Opinion)> = (self.opinions.iter().copied())
                .filter(|(_, other)| other.inverted == with.inverted)
                .filter(|(_, other)| other.frames.abs_diff(with.frames) <= self.close)
                .collect();
            group.sort_by_key(|(_, opinion)| opinion.frames);
            group
        };
        let group = (self.opinions.iter().map(agreeing))
            .max_by_key(Vec::len)
            .filter(|group| group.len() >= AGREE)?;
        let (_, middle) = group.get(group.len() / 2)?;
        let (_, least) = group.first()?;
        let (_, most) = group.last()?;
        let newest = group.iter().map(|(window, _)| *window).max()?;
        Some(Offset {
            frames: middle.frames,
            agree: group.len(),
            spread: most.frames.abs_diff(least.frames),
            inverted: middle.inverted,
            seconds_ago: (self.windows - newest).saturating_mul(WINDOW),
        })
    }

    /// Asks the window that is full, and makes room for the next.
    fn judge(&mut self) {
        let first = self.first[self.far..self.far + self.length].to_vec();
        self.windows = self.windows.saturating_add(1);
        if let Some(opinion) = self.correlator.opinion(first, self.second.clone()) {
            if self.opinions.len() == LAST {
                self.opinions.pop_front();
            }
            self.opinions.push_back((self.windows, opinion));
        }
        self.first.drain(..self.length);
        self.second.drain(..self.length);
    }
}
