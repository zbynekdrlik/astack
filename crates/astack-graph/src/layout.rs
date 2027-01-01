//! What there is in a mixer, and the order in which it is computed.

use std::fmt;
use std::marker::PhantomData;
use std::sync::Arc;

use astack_core::{Adjust, Beside, Insert};

use crate::control::{Control, Kinds};
use crate::device::Work;
use crate::engine::Engine;
use crate::later::Later;
use crate::listen::{Ears, Listener};
use crate::player::{Feed, Player};
use crate::settings::{Move, StripValues, Values};
use crate::shared::{DeviceShared, Peak, Shared, StripShared};

/// A strip of a layout.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct StripId(pub(crate) usize);

/// A way from a place into a bus.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct SendId(pub(crate) usize);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct OutputId(pub(crate) usize);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ListenerId(pub(crate) usize);

/// A device in the row of a strip; `D` is its kind when the mixer sets it.
pub struct DeviceId<D = ()> {
    pub(crate) strip: usize,
    pub(crate) nth: usize,
    kind: PhantomData<fn(D)>,
}

impl<D> Clone for DeviceId<D> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<D> Copy for DeviceId<D> {}

impl<D> fmt::Debug for DeviceId<D> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "DeviceId({}, {})", self.strip, self.nth)
    }
}

/// Where in a strip sound is taken.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Place {
    /// As it comes in, behind the trim.
    In,
    /// Behind so many devices.
    Behind(usize),
    /// Behind all devices.
    BeforeFader,
    /// Behind fader and pan, muted or not.
    AfterFader,
    AfterMute,
}

impl Place {
    /// Which place of a strip with so many devices it is; `None` when it has not
    /// so many. In is 0, and the last two are behind all devices.
    pub(crate) fn index(self, devices: usize) -> Option<usize> {
        match self {
            Self::In => Some(0),
            Self::Behind(nth) => (nth <= devices).then_some(nth),
            Self::BeforeFader => Some(devices),
            Self::AfterFader => Some(devices + 1),
            Self::AfterMute => Some(devices + 2),
        }
    }
}

/// A place of a certain strip.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Tap {
    pub strip: StripId,
    pub place: Place,
}

impl StripId {
    #[must_use]
    pub const fn at(self, place: Place) -> Tap {
        Tap { strip: self, place }
    }
}

/// The sound that steers a device beside the one that goes through it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Key {
    #[default]
    None,
    /// Of the same block, and in [`Plan::Together`] of the same moment as far as
    /// it is there by then.
    Now(Tap),
    /// Of the block before, for a place that lies behind the device itself, as
    /// the loudspeakers do behind a microphone.
    BlockBefore(Tap),
}

/// When sound is heard.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Plan {
    /// As early as it can be: nobody waits for anybody.
    Early,
    /// So many frames after its stamp at every output, whichever way it went.
    /// What meets in a bus is of the same moment.
    ///
    /// When a device changes its delay while it plays, the buses behind it wait as
    /// long as its way takes then, and for some ten ms the other strips in them are
    /// out of their place, too.
    Together(usize),
}

/// A layout that cannot be.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum LayoutError {
    #[error("the block and the rate must not be 0")]
    Empty,
    #[error("the sound goes in a circle through {0:?}")]
    Circle(Vec<StripId>),
    #[error("there is no {0:?}")]
    NoPlace(Tap),
    #[error("{0:?} is no bus, so nothing can be sent there")]
    NoBus(StripId),
    #[error("there is no {0:?}")]
    NoStrip(StripId),
    #[error("the ceiling of {0:?} is no number")]
    Ceiling(OutputId),
}

pub(crate) enum Begin {
    Input,
    Player(Player),
    Bus,
}

pub(crate) struct DeviceLayout {
    pub work: Work,
    pub key: Key,
}

pub(crate) struct StripLayout {
    pub begin: Begin,
    pub devices: Vec<DeviceLayout>,
}

pub(crate) struct SendLayout {
    pub from: Tap,
    pub to: StripId,
}

pub(crate) struct OutputLayout {
    pub from: Tap,
    /// In dB of true peak.
    pub ceiling: Option<f64>,
}

/// What there is in a mixer. It stays as it is once it is built; who wants
/// another one builds it anew.
pub struct Layout {
    pub(crate) rate: u32,
    pub(crate) block: usize,
    pub(crate) plan: Plan,
    pub(crate) strips: Vec<StripLayout>,
    pub(crate) sends: Vec<SendLayout>,
    pub(crate) outputs: Vec<OutputLayout>,
    pub(crate) listeners: Vec<Listener>,
    /// What was wrong while it was made.
    error: Option<LayoutError>,
}

impl Layout {
    /// For sound at `rate` in blocks of up to `block` frames.
    #[must_use]
    pub fn new(rate: u32, block: usize, plan: Plan) -> Self {
        Self {
            rate,
            block,
            plan,
            strips: Vec::new(),
            sends: Vec::new(),
            outputs: Vec::new(),
            listeners: Vec::new(),
            error: None,
        }
    }

    fn strip(&mut self, begin: Begin) -> StripId {
        self.strips.push(StripLayout {
            begin,
            devices: Vec::new(),
        });
        StripId(self.strips.len() - 1)
    }

    /// A strip that the application fills with sound ([`Engine::input`]). Like
    /// every strip it is muted at first, at 0 dB and in the middle.
    pub fn input(&mut self) -> StripId {
        self.strip(Begin::Input)
    }

    /// A strip that plays what is fed to it, with room for `frames` ahead.
    pub fn player(&mut self, frames: usize) -> (StripId, Feed) {
        let (player, feed) = Player::new(self.rate, frames);
        (self.strip(Begin::Player(player)), feed)
    }

    /// A strip that has the sum of what is sent to it.
    pub fn bus(&mut self) -> StripId {
        self.strip(Begin::Bus)
    }

    fn work<D>(&mut self, strip: StripId, work: Work, key: Key) -> DeviceId<D> {
        let mut nth = 0;
        match self.strips.get_mut(strip.0) {
            Some(strip) => {
                nth = strip.devices.len();
                strip.devices.push(DeviceLayout { work, key });
            }
            None => {
                self.error.get_or_insert(LayoutError::NoStrip(strip));
            }
        }
        DeviceId {
            strip: strip.0,
            nth,
            kind: PhantomData,
        }
    }

    /// Puts a device that is set by [`Change::set`](crate::Change::set) behind
    /// the others of the strip.
    pub fn device<D: Adjust + 'static>(
        &mut self,
        strip: StripId,
        device: D,
        key: Key,
    ) -> DeviceId<D> {
        self.work(strip, Work::Set(Box::new(device)), key)
    }

    /// The same with one that the application controls itself.
    pub fn insert(&mut self, strip: StripId, insert: impl Insert + 'static, key: Key) -> DeviceId {
        self.work(strip, Work::Insert(Box::new(insert)), key)
    }

    /// The same with one that computes beside the sound thread, as a hosted chain
    /// of plug-ins. All whose sound is there are handed it together and compute
    /// at once: see [`Engine::waves`].
    pub fn beside(&mut self, strip: StripId, device: impl Beside + 'static, key: Key) -> DeviceId {
        self.work(strip, Work::Beside(Box::new(device)), key)
    }

    /// The same with one that is never waited for: it is handed a block and asked for
    /// it in the next one. So it takes nothing of the time that the waves of a block
    /// have, and its strip is later by as many frames as a block may have.
    pub fn beside_later(
        &mut self,
        strip: StripId,
        device: impl Beside + 'static,
        key: Key,
    ) -> DeviceId {
        let later = Later::new(device, self.block);
        self.work(strip, Work::Insert(Box::new(later)), key)
    }

    /// Sends the sound of a place to a bus, at 0 dB at first.
    pub fn send(&mut self, from: Tap, to: StripId) -> SendId {
        self.sends.push(SendLayout { from, to });
        SendId(self.sends.len() - 1)
    }

    /// An output with the sound of a place, at 0 dB at first. With a `ceiling`, in
    /// dB, a limiter keeps its true peaks there, which makes it later.
    pub fn output(&mut self, from: Tap, ceiling: Option<f64>) -> OutputId {
        let id = OutputId(self.outputs.len());
        if ceiling.is_some_and(|ceiling| !ceiling.is_finite()) {
            self.error.get_or_insert(LayoutError::Ceiling(id));
        }
        self.outputs.push(OutputLayout { from, ceiling });
        id
    }

    /// A listener whose sound waits for another thread, `frames` at most, or a block
    /// when that is more.
    pub fn listener(&mut self, frames: usize) -> (ListenerId, Ears) {
        let (listener, ears) = Listener::new(self.rate, self.block, frames);
        self.listeners.push(listener);
        (ListenerId(self.listeners.len() - 1), ears)
    }

    /// How many devices each strip has.
    pub(crate) fn rows(&self) -> Vec<usize> {
        self.strips
            .iter()
            .map(|strip| strip.devices.len())
            .collect()
    }

    /// Works the order out, and gives the sound thread's half and the other one.
    ///
    /// # Errors
    ///
    /// Fails when the sound goes in a circle, and for strips and places that are
    /// not there.
    pub fn build(mut self) -> Result<(Engine, Control), LayoutError> {
        if self.block == 0 || self.rate == 0 {
            return Err(LayoutError::Empty);
        }
        if let Some(error) = self.error.take() {
            return Err(error);
        }
        let order = order(&self)?;
        let rows = self.rows();
        let peaks = |count| std::iter::repeat_with(Peak::default).take(count).collect();
        let strips = rows.iter().map(|&devices| StripShared {
            peaks: peaks(devices + 3),
            devices: std::iter::repeat_with(DeviceShared::default)
                .take(devices)
                .collect(),
            ..StripShared::default()
        });
        let shared = Arc::new(Shared {
            strips: strips.collect(),
            outputs: self.outputs.iter().map(|_| Default::default()).collect(),
            unheard: self.listeners.iter().map(|_| Default::default()).collect(),
            ..Shared::default()
        });
        let values = Values {
            strips: rows.iter().map(|&row| StripValues::new(row)).collect(),
            sends: vec![Move::resting(1.0); self.sends.len()],
            outputs: vec![Move::resting(1.0); self.outputs.len()],
            listeners: vec![None; self.listeners.len()],
        };
        let (near, far) = triple_buffer::triple_buffer(&values);
        let kinds = self.strips.iter().map(|strip| Kinds {
            is_player: matches!(strip.begin, Begin::Player(_)),
            devices: (strip.devices.iter())
                .map(|device| match &device.work {
                    Work::Set(device) => Some(device.kind()),
                    _ => None,
                })
                .collect(),
        });
        let kinds = kinds.collect();
        let control = Control::new(self.rate, rows, kinds, values, near, Arc::clone(&shared));
        Ok((Engine::new(self, order, far, shared), control))
    }
}

/// One thing to do, for a strip and its device.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Step {
    /// The sound comes in.
    Begin(usize),
    Device(usize, usize),
    /// Fader, pan and mute.
    End(usize),
    Hand(usize, usize),
    /// Takes what was handed over, in which wave.
    Take(usize, usize, usize),
}

/// A place, as strip and index.
pub(crate) type At = (usize, usize);

pub(crate) fn find(rows: &[usize], tap: Tap) -> Result<At, LayoutError> {
    let strip = tap.strip.0;
    let row = rows.get(strip).ok_or(LayoutError::NoStrip(tap.strip))?;
    let index = tap.place.index(*row).ok_or(LayoutError::NoPlace(tap))?;
    Ok((strip, index))
}

/// The steps, in an order in which everything is there when it is needed. Waiting
/// is put off for as long as anything else can be done, so that what computes
/// beside does so at once as far as it can.
fn order(layout: &Layout) -> Result<Vec<Step>, LayoutError> {
    let rows = layout.rows();
    // What each step of each strip needs: first its beginning, then its devices.
    let mut needs: Vec<Vec<Vec<At>>> = rows.iter().map(|row| vec![Vec::new(); row + 1]).collect();
    for send in &layout.sends {
        let to = layout.strips.get(send.to.0);
        let to = to.ok_or(LayoutError::NoStrip(send.to))?;
        if !matches!(to.begin, Begin::Bus) {
            return Err(LayoutError::NoBus(send.to));
        }
        let from = find(&rows, send.from)?;
        if let Some(needs) = needs.get_mut(send.to.0).and_then(|steps| steps.first_mut()) {
            needs.push(from);
        }
    }
    for (strip, needs) in layout.strips.iter().zip(&mut needs) {
        for (device, needs) in strip.devices.iter().zip(needs.iter_mut().skip(1)) {
            match device.key {
                Key::None => {}
                Key::Now(tap) => needs.push(find(&rows, tap)?),
                Key::BlockBefore(tap) => {
                    find(&rows, tap)?;
                }
            }
        }
    }
    for output in &layout.outputs {
        find(&rows, output.from)?;
    }
    let is_beside = |strip: usize, nth: usize| {
        let device = layout.strips.get(strip).and_then(|s| s.devices.get(nth));
        device.is_some_and(|device| matches!(device.work, Work::Beside(_)))
    };

    // How many steps of each strip are done. The last one makes two places.
    let mut done = vec![0; rows.len()];
    let missing = |done: &[usize], strip: usize| {
        let step = done.get(strip).copied().unwrap_or(0);
        let needs = needs.get(strip).and_then(|steps| steps.get(step));
        let is_there = |&&(strip, index): &&At| {
            let (done, row) = (done.get(strip), rows.get(strip));
            done.zip(row)
                .is_some_and(|(done, row)| index.min(row + 1) < *done)
        };
        needs?.iter().find(|at| !is_there(at)).copied()
    };
    let mut steps = Vec::new();
    for wave in 0.. {
        loop {
            let before = steps.len();
            for (strip, &row) in rows.iter().enumerate() {
                while let Some(step) = done.get(strip).copied().filter(|step| *step < row + 2) {
                    let is_waiting = (1..=row).contains(&step) && is_beside(strip, step - 1);
                    if is_waiting || missing(&done, strip).is_some() {
                        break;
                    }
                    steps.push(match step {
                        0 => Step::Begin(strip),
                        nth if nth <= row => Step::Device(strip, nth - 1),
                        _ => Step::End(strip),
                    });
                    if let Some(done) = done.get_mut(strip) {
                        *done += 1;
                    }
                }
            }
            if steps.len() == before {
                break;
            }
        }
        let open = (done.iter().zip(&rows).enumerate())
            .filter(|(_, (done, row))| **done < **row + 2)
            .map(|(strip, (done, _))| (strip, *done));
        let open: Vec<(usize, usize)> = open.collect();
        let Some(&(first, _)) = open.first() else {
            break;
        };
        let ready: Vec<(usize, usize)> = (open.into_iter())
            .filter(|(strip, _)| missing(&done, *strip).is_none())
            .collect();
        if ready.is_empty() {
            return Err(circle(first, |strip| missing(&done, strip)));
        }
        steps.extend(
            ready
                .iter()
                .map(|(strip, step)| Step::Hand(*strip, step - 1)),
        );
        for (strip, step) in ready {
            steps.push(Step::Take(strip, step - 1, wave));
            if let Some(done) = done.get_mut(strip) {
                *done += 1;
            }
        }
    }
    Ok(steps)
}

/// The strips of the circle that `first` waits for, in the order the sound goes,
/// from the one on that was made first.
fn circle(first: usize, missing: impl Fn(usize) -> Option<At>) -> LayoutError {
    let mut seen = vec![first];
    let mut strip = first;
    while let Some((next, _)) = missing(strip) {
        if let Some(from) = seen.iter().position(|seen| *seen == next) {
            seen.drain(..from);
            break;
        }
        seen.push(next);
        strip = next;
    }
    seen.reverse();
    let lowest = (0..seen.len()).min_by_key(|nth| seen.get(*nth).copied());
    seen.rotate_left(lowest.unwrap_or(0));
    LayoutError::Circle(seen.into_iter().map(StripId).collect())
}

/// How many waves there are.
pub(crate) fn waves(steps: &[Step]) -> usize {
    let waves = steps.iter().map(|step| match step {
        Step::Take(_, _, wave) => wave + 1,
        _ => 0,
    });
    waves.max().unwrap_or(0)
}

impl fmt::Debug for Layout {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Layout")
            .field("rate", &self.rate)
            .field("block", &self.block)
            .field("plan", &self.plan)
            .field("rows", &self.rows())
            .finish_non_exhaustive()
    }
}
