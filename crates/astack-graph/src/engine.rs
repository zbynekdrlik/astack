//! The sound thread's half.

use std::sync::Arc;
use std::sync::atomic::Ordering::Relaxed;
use std::time::Instant;

use astack_core::ramp::{MUTE_MS, PAN_MS, Ramp, samples};
use astack_core::sanitize::sanitize;
use astack_core::setting;
use astack_delay::Delay;
use astack_dynamics::TruePeakLimiter;

use crate::device::Work;
use crate::layout::{
    At, Begin, Key, Layout, OutputId, OutputLayout, Plan, SendLayout, Step, StripId, StripLayout,
    Tap, find, waves,
};
use crate::listen::Listener;
use crate::player::Player;
use crate::settings::{Glide, Move, Play, StripValues, Values};
use crate::shared::{Shared, StripShared};
use crate::stereo::{Past, Stereo, highest};

/// A hole in the time that is longer than this many seconds starts all devices
/// anew: what they still hold does not belong to what comes.
const LONG_HOLE: u64 = 1;

/// The sound thread's half of a mixer.
pub struct Engine {
    block: usize,
    rate: u32,
    plan: Plan,
    steps: Vec<Step>,
    strips: Vec<Strip>,
    sends: Vec<Send>,
    outputs: Vec<Output>,
    listeners: Vec<Listener>,
    /// For what is on its way from one strip to another.
    between: Stereo,
    sum: Stereo,
    settings: triple_buffer::Output<Values>,
    shared: Arc<Shared>,
    /// The time after the last block.
    next: Option<u64>,
}

struct Strip {
    /// What the application fills.
    source: Stereo,
    begin: Source,
    /// The sound at each place, and how many frames after its stamp it is there.
    places: Vec<(Stereo, usize)>,
    devices: Vec<Device>,
    trim: Glide,
    fader: Glide,
    sides: [Ramp; 2],
    mute: Ramp,
    late: usize,
}

enum Source {
    Input,
    Player(Player, Play),
    /// By its sends.
    Bus(Vec<usize>),
}

struct Device {
    work: Work,
    key: Steered,
    stamp: u64,
}

enum Steered {
    Not,
    Now(At, Option<Delay>),
    Before(At, Past),
}

struct Send {
    from: At,
    line: Option<Delay>,
    gain: Glide,
}

struct Output {
    from: At,
    line: Option<Delay>,
    gain: Glide,
    limiter: Option<TruePeakLimiter>,
    sound: Stereo,
}

impl Engine {
    pub(crate) fn new(
        layout: Layout,
        steps: Vec<Step>,
        settings: triple_buffer::Output<Values>,
        shared: Arc<Shared>,
    ) -> Self {
        let rows = layout.rows();
        let Layout {
            rate, block, plan, ..
        } = layout;
        let make = Make {
            rate,
            block,
            plan,
            rows: &rows,
        };
        let strips = layout.strips.into_iter().enumerate();
        let strips = strips.map(|(nth, strip)| make.strip(nth, strip, &layout.sends));
        Self {
            block,
            rate,
            plan,
            steps,
            strips: strips.collect(),
            sends: layout.sends.iter().map(|send| make.send(send)).collect(),
            outputs: layout.outputs.iter().map(|to| make.output(to)).collect(),
            listeners: layout.listeners,
            between: Stereo::new(block),
            sum: Stereo::new(block),
            settings,
            shared,
            next: None,
        }
    }

    /// How often in a block it waits for what computes beside. What needs the
    /// sound of another such device is in a later wave than that one.
    #[must_use]
    pub fn waves(&self) -> usize {
        waves(&self.steps)
    }

    /// Where the next `frames` frames of an input go, left and right; the same on
    /// both for a source of one channel. What is not filled before a block is
    /// silent in it. For a strip that is no input it is not heard, and for one of
    /// another layout there is no room.
    pub fn input(&mut self, strip: StripId, frames: usize) -> [&mut [f64]; 2] {
        match self.strips.get_mut(strip.0) {
            Some(strip) => strip.source.first_mut(frames),
            None => [&mut [], &mut []],
        }
    }

    /// The first `frames` frames that an output has after a block.
    #[must_use]
    pub fn output(&self, output: OutputId, frames: usize) -> [&[f64]; 2] {
        match self.outputs.get(output.0) {
            Some(output) => output.sound.first(frames),
            None => [&[], &[]],
        }
    }

    /// Computes a block of `frames`, at most as many as it was made for, whose
    /// first one has the time `start` in frames. Only [`Plan::Together`] needs
    /// true times: with [`Plan::Early`] it is enough that they go on.
    ///
    /// `until` says for each wave how long it is waited for; the last one counts
    /// for all that follow. Without any it is not waited at all.
    pub fn process(&mut self, start: u64, frames: usize, until: &[Instant]) {
        let frames = frames.min(self.block);
        let is_first = self.next.is_none();
        self.follow(start, frames);
        if self.settings.update() {
            self.take_settings(is_first);
        }
        for listener in &mut self.listeners {
            listener.begin(frames);
        }
        for nth in 0..self.steps.len() {
            let Some(step) = self.steps.get(nth).copied() else {
                continue;
            };
            match step {
                Step::Begin(strip) => self.begin(strip, start, frames),
                Step::Device(strip, nth) | Step::Hand(strip, nth) => {
                    self.steer((strip, nth), start, frames);
                    self.run((strip, nth), start, frames);
                }
                Step::Take(strip, nth, wave) => {
                    let until = until.get(wave).or(until.last()).copied();
                    self.take((strip, nth), until, frames);
                }
                Step::End(strip) => self.end(strip, frames),
            }
        }
        self.give(start, frames);
        self.shared.blocks.fetch_add(1, Relaxed);
    }

    /// Starts all devices anew when the time goes back, or on after a long hole.
    fn follow(&mut self, start: u64, frames: usize) {
        let next = self.next.replace(start.saturating_add(frames as u64));
        let hole = LONG_HOLE * u64::from(self.rate);
        let goes_on = |next: u64| (next..=next.saturating_add(hole)).contains(&start);
        if next.is_none_or(goes_on) {
            return;
        }
        for device in self.strips.iter_mut().flat_map(|strip| &mut strip.devices) {
            device.work.restart();
            if let Steered::Before(_, past) = &mut device.key {
                past.silence();
            }
        }
        for limiter in self.outputs.iter_mut().flat_map(|to| &mut to.limiter) {
            limiter.restart();
        }
    }

    /// Takes what was written. Without sound before it, it is there at once: what
    /// is set low must not be heard on its way down.
    fn take_settings(&mut self, is_first: bool) {
        let follow = if is_first { Glide::jump } else { Glide::follow };
        let values = self.settings.output_buffer_mut();
        for (strip, values) in self.strips.iter_mut().zip(&values.strips) {
            strip.follow(values, is_first);
        }
        for (send, by) in self.sends.iter_mut().zip(&values.sends) {
            follow(&mut send.gain, *by);
        }
        for (output, by) in self.outputs.iter_mut().zip(&values.outputs) {
            follow(&mut output.gain, *by);
        }
        for (listener, at) in self.listeners.iter_mut().zip(&values.listeners) {
            listener.asked = *at;
        }
    }

    /// The sound comes into a strip.
    fn begin(&mut self, nth: usize, start: u64, frames: usize) {
        let Self {
            strips,
            sends,
            between,
            sum,
            ..
        } = self;
        let mut late = None;
        if let Some(Source::Bus(ways)) = strips.get(nth).map(|strip| &strip.begin) {
            sum.silence(frames);
            let lates = ways.iter().filter_map(|way| sends.get(*way));
            let latest = lates.map(|send| late_at(strips, send.from)).max();
            late = Some(latest.unwrap_or(0));
            for way in ways {
                let Some(send) = sends.get_mut(*way) else {
                    continue;
                };
                fetch(strips, send.from, between, frames);
                let wait = late.unwrap_or(0) - late_at(strips, send.from);
                hold(&mut send.line, start, wait, between, frames);
                add(between, sum, &mut send.gain, frames);
            }
        }
        let (Some(strip), Some(shared)) = (strips.get_mut(nth), self.shared.strips.get(nth)) else {
            return;
        };
        let Strip { source, places, .. } = strip;
        let Some((sound, place_late)) = places.first_mut() else {
            return;
        };
        *place_late = late.unwrap_or(strip.late);
        match &mut strip.begin {
            Source::Input => {
                sound.take(source, frames);
                source.silence(frames);
            }
            Source::Player(player, play) => {
                let dry = player.process(*play, sound.first_mut(frames));
                shared.dry.fetch_add(dry, Relaxed);
                shared.played.store(player.next(), Relaxed);
            }
            Source::Bus(_) => sound.take(sum, frames),
        }
        if sanitize(sound.first_mut(frames)) {
            shared.broken.fetch_add(1, Relaxed);
        }
        amplify(sound, &mut strip.trim, frames);
        measure(shared, 0, sound, frames);
    }

    /// Gets the sound that steers a device ready, in `between`.
    fn steer(&mut self, nth: (usize, usize), start: u64, frames: usize) {
        let own = late_at(&self.strips, nth);
        let key = match device(&mut self.strips, nth).map(|device| &device.key) {
            Some(Steered::Now(at, _)) => *at,
            _ => return,
        };
        fetch(&self.strips, key, &mut self.between, frames);
        let wait = own.saturating_sub(late_at(&self.strips, key));
        if let Some(Steered::Now(_, line)) = device(&mut self.strips, nth).map(|own| &mut own.key) {
            hold(line, start, wait, &mut self.between, frames);
        }
    }

    /// Runs a device, or hands it its sound.
    fn run(&mut self, (strip, nth): (usize, usize), start: u64, frames: usize) {
        let (Some(strip), Some(shared)) =
            (self.strips.get_mut(strip), self.shared.strips.get(strip))
        else {
            return;
        };
        let (Some(device), Some([before, behind])) =
            (strip.devices.get_mut(nth), two(&mut strip.places, nth))
        else {
            return;
        };
        let key = match &device.key {
            Steered::Not => [&[][..]; 2],
            Steered::Now(..) => self.between.first(frames),
            Steered::Before(_, past) => past.last(frames),
        };
        if let Work::Beside(beside) = &mut device.work {
            beside.hand(before.0.first(frames), key);
            return;
        }
        behind.0.take(&before.0, frames);
        behind.1 = before.1.saturating_add(device.work.latency());
        let sound = behind.0.first_mut(frames);
        // What comes out of it now is heard when the rest of its way is over.
        let heard = match self.plan {
            Plan::Together(total) => {
                Some(start.saturating_add(total.saturating_sub(behind.1) as u64))
            }
            Plan::Early => None,
        };
        match &mut device.work {
            Work::Insert(insert) => {
                heard.into_iter().for_each(|time| insert.heard_at(time));
                insert.process(sound, key);
            }
            Work::Set(own) => {
                heard.into_iter().for_each(|time| own.heard_at(time));
                own.process(sound, key);
            }
            Work::Beside(_) => {}
        }
        check(device, shared, nth, behind, frames);
    }

    /// Takes what a device beside has made.
    fn take(&mut self, (strip, nth): (usize, usize), until: Option<Instant>, frames: usize) {
        let (Some(strip), Some(shared)) =
            (self.strips.get_mut(strip), self.shared.strips.get(strip))
        else {
            return;
        };
        let (Some(device), Some([before, behind])) =
            (strip.devices.get_mut(nth), two(&mut strip.places, nth))
        else {
            return;
        };
        if let Work::Beside(beside) = &mut device.work {
            let until = until.unwrap_or_else(Instant::now);
            beside.take(behind.0.first_mut(frames), until);
        }
        behind.1 = before.1.saturating_add(device.work.latency());
        check(device, shared, nth, behind, frames);
    }

    /// Fader, pan and mute of a strip.
    fn end(&mut self, nth: usize, frames: usize) {
        let (Some(strip), Some(shared)) = (self.strips.get_mut(nth), self.shared.strips.get(nth))
        else {
            return;
        };
        let devices = strip.devices.len();
        let Some([before, fader]) = two(&mut strip.places, devices) else {
            return;
        };
        fader.0.take(&before.0, frames);
        fader.1 = before.1;
        amplify(&mut fader.0, &mut strip.fader, frames);
        for (side, gain) in fader.0.first_mut(frames).into_iter().zip(&mut strip.sides) {
            ramp(side, gain);
        }
        measure(shared, devices + 1, &fader.0, frames);
        let Some([fader, mute]) = two(&mut strip.places, devices + 1) else {
            return;
        };
        mute.0.take(&fader.0, frames);
        mute.1 = fader.1;
        let gain = strip.mute;
        for side in mute.0.first_mut(frames) {
            // Both sides go the same way.
            strip.mute = gain;
            ramp(side, &mut strip.mute);
        }
        measure(shared, devices + 2, &mute.0, frames);
    }

    /// When all is computed: to the outputs, the listeners, and what is kept for
    /// the next block.
    fn give(&mut self, start: u64, frames: usize) {
        for (output, shared) in self.outputs.iter_mut().zip(&self.shared.outputs) {
            fetch(&self.strips, output.from, &mut output.sound, frames);
            let own = output.limiter.as_ref().map_or(0, TruePeakLimiter::latency);
            let late = late_at(&self.strips, output.from).saturating_add(own);
            let total = match self.plan {
                Plan::Early => late,
                Plan::Together(total) => total,
            };
            let wait = total.saturating_sub(late);
            hold(&mut output.line, start, wait, &mut output.sound, frames);
            amplify(&mut output.sound, &mut output.gain, frames);
            if let Some(limiter) = &mut output.limiter {
                shared
                    .lowest
                    .add(limiter.process(output.sound.first_mut(frames)));
            }
            shared.peak.add(highest(output.sound.first(frames)));
            shared.late.store(late.saturating_add(wait) as u64, Relaxed);
            shared.room.store(
                (total as i64).saturating_sub(i64::try_from(late).unwrap_or(i64::MAX)),
                Relaxed,
            );
        }
        for (listener, unheard) in self.listeners.iter_mut().zip(&self.shared.unheard) {
            if let Some(at) = listener.at {
                let row = self
                    .strips
                    .get(at.strip.0)
                    .map_or(0, |strip| strip.devices.len());
                let index = at.place.index(row).unwrap_or(0);
                fetch(
                    &self.strips,
                    (at.strip.0, index),
                    &mut listener.sound,
                    frames,
                );
            }
            unheard.fetch_add(listener.end(frames), Relaxed);
        }
        for strip in 0..self.strips.len() {
            for nth in 0..self
                .strips
                .get(strip)
                .map_or(0, |strip| strip.devices.len())
            {
                let at = match device(&mut self.strips, (strip, nth)).map(|device| &device.key) {
                    Some(Steered::Before(at, _)) => *at,
                    _ => continue,
                };
                fetch(&self.strips, at, &mut self.between, frames);
                let device = device(&mut self.strips, (strip, nth));
                if let Some(Steered::Before(_, past)) = device.map(|device| &mut device.key) {
                    past.push(self.between.first(frames));
                }
            }
        }
    }
}

impl Strip {
    fn follow(&mut self, values: &StripValues, is_first: bool) {
        let follow = if is_first { Glide::jump } else { Glide::follow };
        follow(&mut self.trim, values.trim);
        follow(&mut self.fader, values.fader);
        for (side, gain) in self.sides.iter_mut().zip(values.sides) {
            if is_first {
                side.jump(gain);
            }
            side.set(gain);
        }
        self.mute.set(if values.muted { 0.0 } else { 1.0 });
        self.late = values.late;
        if let Source::Player(_, play) = &mut self.begin {
            *play = values.play;
        }
        for (device, values) in self.devices.iter_mut().zip(&values.devices) {
            if let (Some(values), Work::Set(work)) = (values, &mut device.work)
                && values.stamp != device.stamp
            {
                device.stamp = values.stamp;
                work.adjust_to(&*values.settings, values.on);
            }
        }
    }
}

fn device(strips: &mut [Strip], (strip, nth): (usize, usize)) -> Option<&mut Device> {
    strips.get_mut(strip)?.devices.get_mut(nth)
}

/// A place and the next one.
fn two<T>(places: &mut [T], nth: usize) -> Option<&mut [T; 2]> {
    places.get_mut(nth..)?.first_chunk_mut()
}

/// How late the sound of a place is.
fn late_at(strips: &[Strip], (strip, index): At) -> usize {
    let place = strips.get(strip).and_then(|strip| strip.places.get(index));
    place.map_or(0, |(_, late)| *late)
}

/// Copies the sound of a place.
fn fetch(strips: &[Strip], (strip, index): At, to: &mut Stereo, frames: usize) {
    let place = strips.get(strip).and_then(|strip| strip.places.get(index));
    if let Some((sound, _)) = place {
        to.take(sound, frames);
    }
}

fn hold(line: &mut Option<Delay>, start: u64, wait: usize, sound: &mut Stereo, frames: usize) {
    if let Some(line) = line {
        line.set_wait(wait);
        line.process(start, sound.first_mut(frames));
    }
}

/// What came out of a device.
fn check(
    device: &mut Device,
    shared: &StripShared,
    nth: usize,
    behind: &mut (Stereo, usize),
    frames: usize,
) {
    let is_broken = sanitize(behind.0.first_mut(frames));
    if is_broken {
        // It may hold the broken sample for ever.
        device.work.restart();
    }
    if let Some(shared) = shared.devices.get(nth) {
        shared.broken.fetch_add(is_broken.into(), Relaxed);
        shared.latency.store(device.work.latency() as u64, Relaxed);
        if let Work::Set(work) = &mut device.work {
            shared.lowest.add(work.lowest());
        }
    }
    measure(shared, nth + 1, &behind.0, frames);
}

fn measure(shared: &StripShared, place: usize, sound: &Stereo, frames: usize) {
    if let Some(peak) = shared.peaks.get(place) {
        peak.add(highest(sound.first(frames)));
    }
}

fn amplify(sound: &mut Stereo, gain: &mut Glide, frames: usize) {
    let [left, right] = sound.first_mut(frames);
    match gain.resting() {
        Some(1.0) => {}
        Some(gain) => left.iter_mut().chain(right).for_each(|x| *x *= gain),
        None => {
            for (left, right) in left.iter_mut().zip(right) {
                let gain = gain.tick();
                *left *= gain;
                *right *= gain;
            }
        }
    }
}

fn ramp(side: &mut [f64], gain: &mut Ramp) {
    if gain.is_moving() {
        side.iter_mut().for_each(|x| *x *= gain.tick());
    } else if gain.value() != 1.0 {
        side.iter_mut().for_each(|x| *x *= gain.value());
    }
}

/// Adds `sound` to `sum`.
fn add(sound: &mut Stereo, sum: &mut Stereo, gain: &mut Glide, frames: usize) {
    if gain.resting() == Some(0.0) {
        return;
    }
    amplify(sound, gain, frames);
    for (to, from) in sum.first_mut(frames).into_iter().zip(sound.first(frames)) {
        to.iter_mut().zip(from).for_each(|(to, from)| *to += from);
    }
}

/// Makes the parts from their layout.
struct Make<'a> {
    rate: u32,
    block: usize,
    plan: Plan,
    rows: &'a [usize],
}

impl Make<'_> {
    /// Of a place that was checked before.
    fn at(&self, tap: Tap) -> At {
        find(self.rows, tap).unwrap_or((usize::MAX, 0))
    }

    fn line(&self) -> Option<Delay> {
        match self.plan {
            Plan::Early => None,
            Plan::Together(total) => Some(Delay::new(self.rate, total, self.block)),
        }
    }

    fn strip(&self, nth: usize, strip: StripLayout, sends: &[SendLayout]) -> Strip {
        let begin = match strip.begin {
            Begin::Input => Source::Input,
            Begin::Player(player) => Source::Player(player, Play::default()),
            Begin::Bus => {
                let sends = sends.iter().enumerate();
                let own = sends.filter(|(_, send)| send.to.0 == nth);
                Source::Bus(own.map(|(nth, _)| nth).collect())
            }
        };
        let places = std::iter::repeat_with(|| (Stereo::new(self.block), 0));
        let pan = Ramp::new(1.0, samples(PAN_MS, f64::from(self.rate)));
        let devices = strip.devices.into_iter().map(|device| Device {
            work: device.work,
            key: match device.key {
                Key::None => Steered::Not,
                Key::Now(tap) => Steered::Now(self.at(tap), self.line()),
                Key::BlockBefore(tap) => Steered::Before(self.at(tap), Past::new(self.block)),
            },
            stamp: 0,
        });
        let devices: Vec<Device> = devices.collect();
        Strip {
            source: Stereo::new(self.block),
            begin,
            places: places.take(devices.len() + 3).collect(),
            devices,
            trim: Glide::new(self.rate, Move::resting(1.0)),
            fader: Glide::new(self.rate, Move::resting(1.0)),
            sides: [pan; 2],
            mute: Ramp::new(0.0, samples(MUTE_MS, f64::from(self.rate))),
            late: 0,
        }
    }

    fn send(&self, send: &SendLayout) -> Send {
        Send {
            from: self.at(send.from),
            line: self.line(),
            gain: Glide::new(self.rate, Move::resting(1.0)),
        }
    }

    fn output(&self, output: &OutputLayout) -> Output {
        let ceiling = output.ceiling.map(setting::gain);
        Output {
            from: self.at(output.from),
            line: self.line(),
            gain: Glide::new(self.rate, Move::resting(1.0)),
            limiter: ceiling.map(|ceiling| TruePeakLimiter::new(self.rate, ceiling)),
            sound: Stereo::new(self.block),
        }
    }
}
