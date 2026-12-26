//! How much later one input hears the same sound than another, found while
//! both run.
//!
//! The two are cut into windows of five seconds. In each they are slid along
//! each other to find where they are most alike. Their spectra are flattened
//! before that, so that neither the level nor an equaliser on the way matters
//! much. A window has an opinion only when its best place stands out from all
//! others. An offset is told when three of the last five opinions agree, so one
//! wrong window changes nothing and a real change is seen after three.
//!
//! It works where one input is heard in the other: a voice that comes over the
//! air into the hall's microphone, or a source in a finished mix. Where they
//! have nothing in common it says so by telling nothing. What it tells is when
//! the sound *arrives*, so the way through the air is part of it. When the same
//! sound also reaches the second input electrically, by crosstalk, the louder
//! of the two ways is told.
//!
//! It does not belong in the sound thread: with each window it computes for
//! some tenths of a second, and it allocates.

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
    /// How far these lie apart, in frames. When that goes on growing, the two
    /// do not run by one clock.
    pub spread: u64,
    /// The sound is upside down in the second input.
    pub inverted: bool,
    /// So long nothing new was heard about it, in seconds.
    pub seconds_ago: u32,
}

/// Listens to two inputs that run by one clock.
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
    opinions: VecDeque<Opinion>,
    /// Windows since the last opinion.
    without: u32,
}

impl Finder {
    /// For inputs at `rate`, with offsets of up to `farthest_ms` both ways.
    ///
    /// # Errors
    ///
    /// Fails when `farthest_ms` is not between 1 and 10000.
    pub fn new(rate: u32, farthest_ms: f64) -> Result<Self, SettingError> {
        check(&[("the largest offset (ms) of", farthest_ms, 1.0, 10_000.0)])?;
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
            without: 0,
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
        self.without = 0;
    }

    /// What the last opinions agree on; nothing when they do not, or when there
    /// are too few.
    #[must_use]
    pub fn offset(&self) -> Option<Offset> {
        let agreeing = |with: &Opinion| {
            let mut group: Vec<Opinion> = (self.opinions.iter().copied())
                .filter(|other| other.frames.abs_diff(with.frames) <= self.close)
                .collect();
            group.sort_by_key(|opinion| opinion.frames);
            group
        };
        let group = (self.opinions.iter().map(agreeing))
            .max_by_key(Vec::len)
            .filter(|group| group.len() >= AGREE)?;
        let middle = group.get(group.len() / 2)?;
        Some(Offset {
            frames: middle.frames,
            agree: group.len(),
            spread: group.last()?.frames.abs_diff(group.first()?.frames),
            inverted: group.iter().filter(|opinion| opinion.inverted).count() * 2 > group.len(),
            seconds_ago: self.without * WINDOW,
        })
    }

    /// Asks the window that is full, and makes room for the next.
    fn judge(&mut self) {
        let first = self.first[self.far..self.far + self.length].to_vec();
        if let Some(opinion) = self.correlator.opinion(first, self.second.clone()) {
            if self.opinions.len() == LAST {
                self.opinions.pop_front();
            }
            self.opinions.push_back(opinion);
            self.without = 0;
        } else {
            self.without = self.without.saturating_add(1);
        }
        self.first.drain(..self.length);
        self.second.drain(..self.length);
    }
}
