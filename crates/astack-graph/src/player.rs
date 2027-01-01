//! A strip that plays what another thread feeds it, as a file.

use std::path::Path;
use std::time::Duration;

use astack_core::ramp::{Ramp, samples};
use hound::{SampleFormat, WavReader};
use rtrb::{Consumer, Producer, RingBuffer};

use crate::settings::Play;

/// How long it takes to come in and to go out.
const FADE_MS: f64 = 5.0;
/// When nothing new came for so long, it is the end of a file, and not a feed in
/// pieces.
const PIECES_MS: f64 = 100.0;
/// How long to wait for room.
const LOOK: Duration = Duration::from_millis(5);

/// The far end of a player: whoever reads the file writes its sound here, ahead
/// of when it is played ([`Change::play`](crate::Change::play)).
pub struct Feed {
    ring: Producer<[f32; 2]>,
    written: u64,
    rate: u32,
}

/// Why a file is not played.
#[derive(Debug, thiserror::Error)]
pub enum WavError {
    #[error(transparent)]
    File(#[from] hound::Error),
    #[error("it has {channels} channels at {rate} Hz, not one or two at {here}")]
    Other { channels: u16, rate: u32, here: u32 },
}

impl Feed {
    /// How many frames were written since the beginning. What is written next has
    /// this number for [`Change::play`](crate::Change::play).
    #[must_use]
    pub fn written(&self) -> u64 {
        self.written
    }

    /// How many more frames there is room for now.
    #[must_use]
    pub fn room(&self) -> usize {
        self.ring.slots()
    }

    /// Writes one frame. False when there is no room.
    pub fn write(&mut self, frame: [f32; 2]) -> bool {
        let is_written = self.ring.push(frame).is_ok();
        self.written += u64::from(is_written);
        is_written
    }

    /// Writes a WAV file as it is played, from the time `from` on, on a thread of
    /// its own: it waits for room, and comes back at the file's end or when
    /// `go_on` says no, which it is asked some hundred times a second while it
    /// waits. One channel is heard on both sides.
    ///
    /// # Errors
    ///
    /// Fails when the file cannot be read, and when its rate is not the mixer's.
    pub fn write_wav(
        &mut self,
        file: &Path,
        from: Duration,
        mut go_on: impl FnMut() -> bool,
    ) -> Result<(), WavError> {
        let mut reader = WavReader::open(file)?;
        let spec = reader.spec();
        if spec.sample_rate != self.rate || !(1..=2).contains(&spec.channels) {
            return Err(WavError::Other {
                channels: spec.channels,
                rate: spec.sample_rate,
                here: self.rate,
            });
        }
        let first = (from.as_secs_f64() * f64::from(self.rate)) as u32;
        let last = reader.duration();
        reader
            .seek(first.min(last))
            .map_err(hound::Error::IoError)?;
        let full = 2.0_f32.powi(i32::from(spec.bits_per_sample) - 1);
        let mut samples: Box<dyn Iterator<Item = hound::Result<f32>>> = match spec.sample_format {
            SampleFormat::Float => Box::new(reader.samples::<f32>()),
            SampleFormat::Int => {
                let samples = reader.samples::<i32>();
                Box::new(samples.map(move |sample| sample.map(|sample| sample as f32 / full)))
            }
        };
        while let Some(left) = samples.next() {
            let left = left?;
            let right = if spec.channels == 2 {
                samples.next().unwrap_or(Ok(left))?
            } else {
                left
            };
            while !self.write([left, right]) {
                if !go_on() {
                    return Ok(());
                }
                std::thread::sleep(LOOK);
            }
        }
        Ok(())
    }
}

/// The near end.
pub(crate) struct Player {
    ring: Consumer<[f32; 2]>,
    /// The number of the next frame in the ring.
    next: u64,
    jumps: u64,
    gain: Ramp,
    /// How many frames it takes to come in or to go out.
    fade: usize,
    /// How many there is room for.
    room: usize,
    /// [`PIECES_MS`] in frames.
    pieces: usize,
    /// Frames in the ring that are not played yet, as far as it is known.
    left: usize,
    /// It runs dry: it goes out, and waits until there is enough to come in and go
    /// out again.
    waits: bool,
    /// It was heard before it waited, so there is a hole.
    is_hole: bool,
    /// The largest piece that came since it waits.
    piece: usize,
    /// For so many frames nothing new came.
    still: usize,
}

impl Player {
    pub fn new(rate: u32, frames: usize) -> (Self, Feed) {
        let (far, ring) = RingBuffer::new(frames);
        // With little room it is never far ahead.
        let fade = samples(FADE_MS, f64::from(rate)) as usize;
        let fade = fade.min(frames / 4).max(1);
        let near = Self {
            ring,
            next: 0,
            jumps: 0,
            gain: Ramp::new(0.0, u32::try_from(fade).unwrap_or(u32::MAX)),
            fade,
            room: frames.max(1),
            pieces: samples(PIECES_MS, f64::from(rate)) as usize,
            left: 0,
            waits: false,
            is_hole: false,
            piece: 0,
            still: 0,
        };
        let feed = Feed {
            ring: far,
            written: 0,
            rate,
        };
        (near, feed)
    }

    /// The number of the next frame.
    pub fn next(&self) -> u64 {
        self.next
    }

    fn pass_over(&mut self, frames: u64) {
        let here = self.ring.slots();
        let frames = usize::try_from(frames).unwrap_or(usize::MAX).min(here);
        if let Ok(chunk) = self.ring.read_chunk(frames) {
            chunk.commit_all();
            self.next += frames as u64;
        }
    }

    /// Plays the next block by `play`. The frames that should have been there
    /// and were not come back.
    ///
    /// The last frames there are go out, whether it is the end or a hole: nobody
    /// knows that before the next ones should have come.
    pub fn process(&mut self, play: Play, [left, right]: [&mut [f64]; 2]) -> u64 {
        let came = self.ring.slots().saturating_sub(self.left);
        if came > 0 {
            (self.piece, self.still) = (self.piece.max(came), 0);
        }
        if self.jumps != play.jumps {
            if self.gain.value() == 0.0 {
                self.pass_over(play.from.saturating_sub(self.next));
            }
            // It cannot go back.
            if self.next > play.from {
                self.jumps = play.jumps;
            }
        }
        self.left = self.ring.slots();
        let mut missing = 0;
        for (left, right) in left.iter_mut().zip(right) {
            // It is there: from here on it is heard, and not before.
            if self.next == play.from && self.left > 0 && self.jumps != play.jumps {
                self.jumps = play.jumps;
                self.waits = false;
            }
            let is_told = play.on && self.jumps == play.jumps;
            let is_silent = self.gain.value() == 0.0;
            // Nothing more comes: it is what is left of a file.
            let is_rest = is_silent && self.left > 0 && self.still >= self.pieces;
            // So much that the next piece comes before it has to go out again, if
            // there is room. What just begins has shown no piece yet.
            let piece = if self.is_hole { self.piece } else { 0 };
            let enough = (2 * self.fade + piece).min(self.room - 1);
            if self.waits && (self.left > enough || is_rest) {
                self.waits = false;
            } else if !self.waits && self.left <= self.fade && !is_rest {
                (self.waits, self.is_hole, self.piece) = (true, !is_silent, 0);
            }
            self.still = self.still.saturating_add(1);
            let is_heard = is_told && !self.waits && self.left > self.fade;
            self.gain.set(if is_heard { 1.0 } else { 0.0 });
            let gain = self.gain.tick();
            (*left, *right) = (0.0, 0.0);
            // What is to be played next is not used up by the end of another.
            let is_kept = self.jumps != play.jumps && self.next == play.from;
            if is_kept || (is_silent && self.waits) || (gain == 0.0 && !is_told) {
                missing += u64::from(is_told);
                continue;
            }
            if let Ok([l, r]) = self.ring.pop() {
                (*left, *right) = (f64::from(l) * gain, f64::from(r) * gain);
                self.next += 1;
                self.left -= 1;
            }
        }
        missing
    }
}
