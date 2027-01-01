//! The half that changes the mixer and reads what it says.

use std::any::TypeId;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::Duration;

use astack_core::setting::{check, gain};
use astack_core::{Adjust, SettingError};
use astack_pan::constant_power;

use crate::layout::{DeviceId, LayoutError, ListenerId, OutputId, SendId, StripId, Tap, find};
use crate::settings::{DeviceValues, Move, Play, StripValues, Values};
use crate::shared::{DeviceShared, OutputShared, Shared, StripShared};

/// The highest gain of a fader, a trim, a send and an output, in dB.
const HIGHEST_DB: f64 = 40.0;

/// What can be told to a strip.
pub(crate) struct Kinds {
    pub is_player: bool,
    /// The type of the settings that each device takes.
    pub devices: Vec<Option<TypeId>>,
}

/// Changes the mixer and reads what it says, from any thread but the one with
/// the sound.
pub struct Control {
    rate: u32,
    /// How many devices each strip has.
    rows: Vec<usize>,
    kinds: Vec<Kinds>,
    now: Values,
    /// Counts what was written.
    stamp: u64,
    settings: triple_buffer::Input<Values>,
    shared: Arc<Shared>,
}

/// Why a change was not made.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum ChangeError {
    #[error(transparent)]
    Setting(#[from] SettingError),
    #[error(transparent)]
    Place(#[from] LayoutError),
    /// An id of another layout, or a strip that is no player.
    #[error("there is no {0}")]
    Unknown(String),
}

/// Changes that count from the same sample on, or, when one of them cannot be,
/// not at all. Without [`give`](Self::give) none is made.
#[must_use = "nothing changes until it is given"]
pub struct Change<'a> {
    control: &'a mut Control,
    next: Values,
    error: Option<ChangeError>,
}

impl Control {
    pub(crate) fn new(
        rate: u32,
        rows: Vec<usize>,
        kinds: Vec<Kinds>,
        now: Values,
        settings: triple_buffer::Input<Values>,
        shared: Arc<Shared>,
    ) -> Self {
        Self {
            rate,
            rows,
            kinds,
            now,
            stamp: 0,
            settings,
            shared,
        }
    }

    pub fn change(&mut self) -> Change<'_> {
        Change {
            next: self.now.clone(),
            error: None,
            control: self,
        }
    }

    fn strip(&self, strip: StripId) -> Option<&StripShared> {
        self.shared.strips.get(strip.0)
    }

    fn device<D>(&self, device: DeviceId<D>) -> Option<&DeviceShared> {
        self.shared
            .strips
            .get(device.strip)?
            .devices
            .get(device.nth)
    }

    fn output(&self, output: OutputId) -> Option<&OutputShared> {
        self.shared.outputs.get(output.0)
    }

    /// The highest level at a place since it was last asked for, left and right,
    /// as an amplitude. Nothing for a place that is not there, as with all that
    /// is read here.
    #[must_use]
    pub fn level(&self, at: Tap) -> [f64; 2] {
        let at = find(&self.rows, at).ok();
        let peak = at.and_then(|(strip, index)| self.shared.strips.get(strip)?.peaks.get(index));
        peak.map_or([0.0; 2], |peak| peak.take())
    }

    /// The same of an output, behind its limiter.
    #[must_use]
    pub fn output_level(&self, output: OutputId) -> [f64; 2] {
        (self.output(output)).map_or([0.0; 2], |output| output.peak.take())
    }

    /// The lowest gain that a device gave since it was last asked for.
    #[must_use]
    pub fn lowest<D>(&self, device: DeviceId<D>) -> f64 {
        (self.device(device)).map_or(1.0, |device| device.lowest.take())
    }

    /// The same of an output's limiter.
    #[must_use]
    pub fn output_lowest(&self, output: OutputId) -> f64 {
        (self.output(output)).map_or(1.0, |output| output.lowest.take())
    }

    /// Frames that a device adds.
    #[must_use]
    pub fn latency<D>(&self, device: DeviceId<D>) -> u64 {
        read(self.device(device).map(|device| &device.latency))
    }

    /// Blocks that came out of a device broken: with a sample that is no number,
    /// or far too high. Such a block is silenced and the device starts anew.
    #[must_use]
    pub fn broken<D>(&self, device: DeviceId<D>) -> u64 {
        read(self.device(device).map(|device| &device.broken))
    }

    /// The same as the sound comes into a strip.
    #[must_use]
    pub fn broken_input(&self, strip: StripId) -> u64 {
        read(self.strip(strip).map(|strip| &strip.broken))
    }

    /// How many frames after its stamp the sound of an output is heard. Of several
    /// ways there it is the longest one.
    #[must_use]
    pub fn late(&self, output: OutputId) -> u64 {
        read(self.output(output).map(|output| &output.late))
    }

    /// Frames of [`Plan::Together`](crate::Plan::Together) that are left on the
    /// longest way to an output. Less than nothing: the sound is later than that.
    #[must_use]
    pub fn room(&self, output: OutputId) -> i64 {
        (self.output(output)).map_or(0, |output| output.room.load(Relaxed))
    }

    /// Blocks that were computed.
    #[must_use]
    pub fn blocks(&self) -> u64 {
        self.shared.blocks.load(Relaxed)
    }

    /// Frames for which a listener had no room, as nobody took the ones before.
    #[must_use]
    pub fn unheard(&self, listener: ListenerId) -> u64 {
        read(self.shared.unheard.get(listener.0))
    }

    /// The number of the frame that a player plays next, as
    /// [`Feed::written`](crate::Feed::written) counts.
    #[must_use]
    pub fn played(&self, player: StripId) -> u64 {
        read(self.strip(player).map(|strip| &strip.played))
    }

    /// Frames that a player had to play and nobody had fed. At the end of a file
    /// they go on until it is stopped. After a hole it waits until it is far
    /// enough ahead again (10 ms more than what comes at a time), or has no more room,
    /// or nothing came for 100 ms. Those frames are counted too.
    #[must_use]
    pub fn dry(&self, player: StripId) -> u64 {
        read(self.strip(player).map(|strip| &strip.dry))
    }
}

fn read(count: Option<&AtomicU64>) -> u64 {
    count.map_or(0, |count| count.load(Relaxed))
}

impl Change<'_> {
    /// Remembers the first thing that cannot be.
    fn found<T>(&mut self, value: Result<T, impl Into<ChangeError>>) -> Option<T> {
        match value {
            Ok(value) => Some(value),
            Err(error) => {
                self.error.get_or_insert(error.into());
                None
            }
        }
    }

    fn stamp(&mut self) -> u64 {
        self.control.stamp += 1;
        self.control.stamp
    }

    fn step(&mut self, what: &'static str, db: f64, time: Duration) -> Option<Move> {
        self.found(check(&[(what, db, f64::NEG_INFINITY, HIGHEST_DB)]))?;
        let frames = time.as_secs_f64() * f64::from(self.control.rate);
        Some(Move {
            gain: gain(db),
            // At most some hours.
            frames: frames.round() as u32,
            stamp: self.stamp(),
        })
    }

    fn strip(&mut self, strip: StripId, change: impl FnOnce(&mut StripValues)) {
        match self.next.strips.get_mut(strip.0) {
            Some(values) => change(values),
            None => {
                self.found::<()>(Err(LayoutError::NoStrip(strip)));
            }
        }
    }

    fn player(&mut self, strip: StripId, change: impl FnOnce(&mut StripValues)) {
        match self.control.kinds.get(strip.0) {
            Some(kinds) if !kinds.is_player => self.unknown(&format_args!("player {strip:?}")),
            _ => self.strip(strip, change),
        }
    }

    /// What is heard of the strip's sound in front of its devices, in dB, for
    /// another sensitivity. From -∞ up to 40, as with every gain here.
    pub fn trim(mut self, strip: StripId, db: f64) -> Self {
        if let Some(step) = self.step("trim", db, Duration::ZERO) {
            self.strip(strip, |values| values.trim = step);
        }
        self
    }

    /// Moves a fader, in dB. It gets there within 10 ms in a straight line, so that
    /// many such writes in a row are heard as one movement.
    pub fn fader(self, strip: StripId, db: f64) -> Self {
        self.fade(strip, db, Duration::ZERO)
    }

    /// Moves a fader evenly in dB, within `time`. Whatever is written to this fader
    /// before that, the same value too, ends the fade where it is.
    pub fn fade(mut self, strip: StripId, db: f64, time: Duration) -> Self {
        if let Some(step) = self.step("fader", db, time) {
            self.strip(strip, |values| values.fader = step);
        }
        self
    }

    /// From -1, left, to 1, right, with constant power; the middle changes nothing.
    pub fn pan(mut self, strip: StripId, pan: f64) -> Self {
        if self.found(check(&[("pan", pan, -1.0, 1.0)])).is_some() {
            let (left, right) = constant_power::gains(pan);
            self.strip(strip, |values| values.sides = [left, right]);
        }
        self
    }

    pub fn mute(mut self, strip: StripId, is_muted: bool) -> Self {
        self.strip(strip, |values| values.muted = is_muted);
        self
    }

    /// How many frames later than their stamps say the sound of an input or a
    /// player comes. [`Plan::Together`](crate::Plan::Together) makes up for it. For
    /// a bus it says nothing.
    pub fn late(mut self, strip: StripId, frames: usize) -> Self {
        self.strip(strip, |values| values.late = frames);
        self
    }

    /// Sets a device, and whether it is on.
    pub fn set<D: Adjust>(mut self, device: DeviceId<D>, settings: &D::Settings, on: bool) -> Self {
        if self.found(D::check(settings)).is_none() {
            return self;
        }
        let strip = self.control.kinds.get(device.strip);
        let kind = strip.and_then(|strip| strip.devices.get(device.nth).copied()?);
        if kind != Some(TypeId::of::<D::Settings>()) {
            self.unknown(&device);
            return self;
        }
        let values = DeviceValues {
            settings: Arc::new(settings.clone()),
            on,
            stamp: self.stamp(),
        };
        let strip = self.next.strips.get_mut(device.strip);
        if let Some(slot) = strip.and_then(|strip| strip.devices.get_mut(device.nth)) {
            *slot = Some(values);
        }
        self
    }

    fn unknown(&mut self, id: &impl std::fmt::Debug) {
        self.found::<()>(Err(ChangeError::Unknown(format!("{id:?}"))));
    }

    /// How much of the sound of a place goes into the bus, in dB.
    pub fn send(mut self, send: SendId, db: f64) -> Self {
        if let Some(step) = self.step("send", db, Duration::ZERO) {
            match self.next.sends.get_mut(send.0) {
                Some(values) => *values = step,
                None => self.unknown(&send),
            }
        }
        self
    }

    /// The gain of an output, in front of its limiter, in dB.
    pub fn output(mut self, output: OutputId, db: f64) -> Self {
        if let Some(step) = self.step("output", db, Duration::ZERO) {
            match self.next.outputs.get_mut(output.0) {
                Some(values) => *values = step,
                None => self.unknown(&output),
            }
        }
        self
    }

    /// Gives a listener the sound of a place, or none.
    pub fn listen(mut self, listener: ListenerId, at: Option<Tap>) -> Self {
        let found = at.map(|at| find(&self.control.rows, at)).transpose();
        if self.found(found).is_some() {
            match self.next.listeners.get_mut(listener.0) {
                Some(values) => *values = at,
                None => self.unknown(&listener),
            }
        }
        self
    }

    /// A player goes on with the frame that [`Feed::written`](crate::Feed::written)
    /// gives this number. What was fed before that is passed over, and what plays
    /// goes out meanwhile, over 5 ms if so much of it is left; when the frame was not
    /// fed yet, the player waits for it.
    /// It cannot go back: for a number that is over already it goes on where it is.
    pub fn play(mut self, player: StripId, from: u64) -> Self {
        let jumps = self.stamp();
        self.player(player, |values| {
            values.play = Play {
                on: true,
                from,
                jumps,
            };
        });
        self
    }

    /// A player goes out within 5 ms. What it was fed stays.
    pub fn stop(mut self, player: StripId) -> Self {
        self.player(player, |values| values.play.on = false);
        self
    }

    /// Makes all these changes from the beginning of the next block on. Before the
    /// first block everything but the mutes is there at once.
    ///
    /// # Errors
    ///
    /// Fails for the first one that cannot be; then none is made.
    pub fn give(self) -> Result<(), ChangeError> {
        if let Some(error) = self.error {
            return Err(error);
        }
        self.control.now = self.next;
        self.control.settings.write(self.control.now.clone());
        Ok(())
    }
}
