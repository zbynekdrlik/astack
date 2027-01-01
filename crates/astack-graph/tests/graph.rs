//! Whole mixers, with sound that was worked out by hand.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use assert_no_alloc::{assert_no_alloc, violation_count};
use astack_core::{Beside, Insert};
use astack_dynamics::{Gate, GateSettings};
use astack_eq::settings::{Equaliser, EqualiserSettings};
use astack_graph::{
    ChangeError, Control, DeviceId, Engine, Feed, Key, Layout, LayoutError, OutputId, Place, Plan,
    StripId, WavError,
};

#[global_allocator]
static ALLOCATOR: assert_no_alloc::AllocDisabler = assert_no_alloc::AllocDisabler;

const RATE: u32 = 96_000;
const BLOCK: usize = 128;

const GATE: GateSettings = GateSettings {
    threshold_db: -40.0,
    return_db: 3.0,
    attack_ms: 1.0,
    hold_ms: 10.0,
    release_ms: 50.0,
    floor_db: -20.0,
    look_ahead_ms: 1.0,
    flip: false,
    keyed: false,
};

/// -6.02 dB, a half.
const HALF: f64 = -6.020_599_913_279_624;

/// Gives the sound times `gain` plus the key, `wait` frames later.
struct Late {
    wait: usize,
    gain: f64,
    line: [Vec<f64>; 2],
    /// The times that it was told.
    told: Arc<Mutex<Vec<u64>>>,
}

fn late(wait: usize, gain: f64) -> Late {
    let side = || {
        let mut side = Vec::with_capacity(wait + BLOCK);
        side.resize(wait, 0.0);
        side
    };
    Late {
        wait,
        gain,
        line: [side(), side()],
        told: Arc::new(Mutex::new(Vec::with_capacity(9999))),
    }
}

impl Late {
    fn run(&mut self, sound: [&mut [f64]; 2], key: [&[f64]; 2]) {
        for ((line, sound), key) in self.line.iter_mut().zip(sound).zip(key) {
            for (at, x) in sound.iter().enumerate() {
                line.push(x * self.gain + key.get(at).unwrap_or(&0.0));
            }
            let frames = sound.len();
            sound.copy_from_slice(&line[..frames]);
            line.rotate_left(frames);
            line.truncate(self.wait);
        }
    }
}

impl Insert for Late {
    fn latency(&self) -> usize {
        self.wait
    }
    fn process(&mut self, sound: [&mut [f64]; 2], key: [&[f64]; 2]) {
        self.run(sound, key);
    }
    fn heard_at(&mut self, time: u64) {
        self.told.lock().expect("nobody else").push(time);
    }
    fn restart(&mut self) {
        self.line.iter_mut().for_each(|side| side.fill(0.0));
    }
}

/// Who was asked, and until when when it was to give its sound.
type Log = Vec<(&'static str, Option<Instant>)>;

/// The same beside the sound thread, which writes down what is asked of it.
struct Aside {
    name: &'static str,
    own: Late,
    made: [Vec<f64>; 2],
    log: Arc<Mutex<Log>>,
}

impl Beside for Aside {
    fn latency(&self) -> usize {
        self.own.wait
    }
    fn hand(&mut self, sound: [&[f64]; 2], key: [&[f64]; 2]) {
        for (made, sound) in self.made.iter_mut().zip(sound) {
            made.clear();
            made.extend_from_slice(sound);
        }
        let [left, right] = &mut self.made;
        self.own.run([left, right], key);
        self.log
            .lock()
            .expect("nobody else")
            .push((self.name, None));
    }
    fn take(&mut self, heard: [&mut [f64]; 2], until: Instant) {
        for (made, heard) in self.made.iter().zip(heard) {
            heard.copy_from_slice(made);
        }
        let said = (self.name, Some(until));
        self.log.lock().expect("nobody else").push(said);
    }
    fn restart(&mut self) {
        self.own.restart();
    }
}

struct Rig {
    engine: Engine,
    control: Control,
    time: u64,
}

fn rig(layout: Layout) -> Rig {
    let (engine, control) = layout.build().expect("it can be");
    Rig {
        engine,
        control,
        time: 1_000_000,
    }
}

impl Rig {
    /// Opens all these strips.
    fn open(&mut self, strips: &[StripId]) {
        let change = self.control.change();
        let change = (strips.iter()).fold(change, |change, strip| change.mute(*strip, false));
        change.give().expect("they are there");
    }

    /// A block with this left sound for each input, and half of it on the right.
    fn block(&mut self, inputs: &[(StripId, &dyn Fn(u64) -> f64)], frames: usize) {
        for (strip, sound) in inputs {
            let [left, right] = self.engine.input(*strip, frames);
            for (at, (left, right)) in left.iter_mut().zip(right).enumerate() {
                *left = sound(self.time + at as u64);
                *right = *left / 2.0;
            }
        }
        assert_no_alloc(|| self.engine.process(self.time, frames, &[]));
        assert_eq!(violation_count(), 0, "the sound thread allocated");
        self.time += frames as u64;
    }

    /// Runs so many blocks and gives the left sound of `output`.
    fn run(
        &mut self,
        inputs: &[(StripId, &dyn Fn(u64) -> f64)],
        output: OutputId,
        blocks: usize,
    ) -> Vec<f64> {
        let mut heard = Vec::new();
        for _ in 0..blocks {
            self.block(inputs, BLOCK);
            heard.extend_from_slice(self.engine.output(output, BLOCK)[0]);
        }
        heard
    }
}

fn level(value: f64) -> impl Fn(u64) -> f64 {
    move |_| value
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-6
}

#[test]
fn each_place_has_the_sound_as_it_is_there() {
    let mut layout = Layout::new(RATE, BLOCK, Plan::Early);
    let hand = layout.input();
    layout.insert(hand, late(0, 3.0), Key::None);
    layout.insert(hand, late(0, 0.5), Key::None);
    let places = [
        (Place::In, 0.5),
        (Place::Behind(0), 0.5),
        (Place::Behind(1), 1.5),
        (Place::Behind(2), 0.75),
        (Place::BeforeFader, 0.75),
        // Wholly left: 3 dB more there.
        (Place::AfterFader, 0.375 * 2_f64.sqrt()),
        (Place::AfterMute, 0.375 * 2_f64.sqrt()),
    ];
    let outputs = places.map(|(place, _)| layout.output(hand.at(place), None));
    let mut rig = rig(layout);
    let change = rig.control.change().trim(hand, HALF).fader(hand, HALF);
    change
        .pan(hand, -1.0)
        .mute(hand, false)
        .give()
        .expect("fine");
    for _ in 0..20 {
        rig.block(&[(hand, &level(1.0))], BLOCK);
    }
    for (output, (place, due)) in outputs.into_iter().zip(places) {
        let [left, right] = rig.engine.output(output, BLOCK);
        assert!(close(left[BLOCK - 1], due), "{place:?}: {}", left[0]);
        let is_behind = matches!(place, Place::AfterFader | Place::AfterMute);
        let due = if is_behind { 0.0 } else { due / 2.0 };
        assert!(close(right[0], due), "{place:?}: {}", right[0]);
        let _ = rig.control.level(hand.at(place));
    }
    rig.block(&[(hand, &level(1.0))], BLOCK);
    // These two are other names of places that are here already.
    let is_own =
        |(_, (place, _)): &(OutputId, (Place, f64))| !matches!(place, Place::Behind(0 | 2));
    for (output, (place, due)) in outputs.into_iter().zip(places).filter(is_own) {
        assert!(
            close(rig.control.level(hand.at(place))[0], due),
            "{place:?}"
        );
        assert_eq!(rig.control.level(hand.at(place)), [0.0; 2], "it was read");
        assert!(rig.control.output_level(output)[0] >= due - 1e-6);
    }
    rig.control.change().mute(hand, true).give().expect("fine");
    for _ in 0..20 {
        rig.block(&[(hand, &level(1.0))], BLOCK);
    }
    let silent = outputs.map(|output| rig.engine.output(output, BLOCK)[0][0] == 0.0);
    assert_eq!(silent, [false, false, false, false, false, false, true]);
    // Who fills nothing is silent.
    rig.block(&[], BLOCK);
    assert_eq!(rig.engine.output(outputs[0], BLOCK)[0][0], 0.0);
}

/// The level of every place is measured, in a strip without devices as well.
#[test]
fn a_bare_strip_has_all_its_places() {
    let mut layout = Layout::new(RATE, BLOCK, Plan::Early);
    let hand = layout.input();
    let output = layout.output(hand.at(Place::In), None);
    let mut rig = rig(layout);
    rig.open(&[hand]);
    rig.run(&[(hand, &level(1.0))], output, 20);
    for place in [Place::In, Place::AfterFader, Place::AfterMute] {
        let _ = rig.control.level(hand.at(place));
    }
    rig.run(&[(hand, &level(1.0))], output, 1);
    for place in [Place::In, Place::AfterFader, Place::AfterMute] {
        assert_eq!(rig.control.level(hand.at(place)), [1.0, 0.5], "{place:?}");
    }
    // Both sides of the trim go the same way.
    rig.control.change().trim(hand, HALF).give().expect("fine");
    rig.run(&[(hand, &level(1.0))], output, 1);
    let [left, right] = rig.engine.output(output, BLOCK);
    assert!(left[0] > left[BLOCK - 1] && left[BLOCK - 1] > 0.5);
    for (left, right) in left.iter().zip(right) {
        assert_eq!(*left, 2.0 * right);
    }
}

/// A bus that was made before the strip it hears comes after it all the same,
/// also when that one waits for something beside the sound thread.
#[test]
fn a_bus_waits_for_the_end_of_a_strip() {
    let mut layout = Layout::new(RATE, BLOCK, Plan::Early);
    let (sum, hand) = (layout.bus(), layout.input());
    let aside = Aside {
        name: "a",
        own: late(0, 1.0),
        made: [Vec::with_capacity(BLOCK), Vec::with_capacity(BLOCK)],
        log: Arc::new(Mutex::new(Vec::with_capacity(99))),
    };
    layout.beside(hand, aside, Key::None);
    layout.send(hand.at(Place::AfterMute), sum);
    let output = layout.output(sum.at(Place::In), None);
    let mut rig = rig(layout);
    rig.open(&[hand, sum]);
    // Both come in first.
    rig.run(&[], output, 20);
    let begin = rig.time;
    let count = move |time: u64| (time - begin) as f64 / 1024.0;
    let heard = rig.run(&[(hand, &count)], output, 4);
    let due: Vec<f64> = (0..4 * BLOCK).map(|at| at as f64 / 1024.0).collect();
    assert_eq!(heard, due);
}

type TwoWays = (Rig, [StripId; 4], [OutputId; 3], Arc<Mutex<Vec<u64>>>);

/// Two microphones, one by a slow device; the sum and a second bus behind it.
fn two_ways(plan: Plan) -> TwoWays {
    let mut layout = Layout::new(RATE, BLOCK, plan);
    let (fast, slow) = (layout.input(), layout.input());
    let (room, sum) = (layout.bus(), layout.bus());
    let device = late(300, 1.0);
    let told = Arc::clone(&device.told);
    layout.insert(slow, device, Key::None);
    layout.insert(sum, late(70, 1.0), Key::None);
    layout.send(fast.at(Place::AfterMute), sum);
    layout.send(slow.at(Place::AfterMute), sum);
    layout.send(sum.at(Place::AfterMute), room);
    layout.send(fast.at(Place::AfterMute), room);
    let outputs = [
        layout.output(room.at(Place::AfterMute), None),
        layout.output(sum.at(Place::AfterMute), None),
        layout.output(fast.at(Place::In), None),
    ];
    let mut rig = rig(layout);
    rig.open(&[fast, slow, room, sum]);
    (rig, [fast, slow, sum, room], outputs, told)
}

/// The frames, counted from `from`, at which there is sound in them, and how
/// strong it is.
fn clicks(heard: &[f64]) -> Vec<(usize, f64)> {
    let heard = heard.iter().enumerate();
    heard
        .filter(|(_, x)| x.abs() > 1e-9)
        .map(|(at, x)| (at, *x))
        .collect()
}

fn is_about(found: &[(usize, f64)], due: &[(usize, f64)]) {
    let is_same = |(a, b): (&(usize, f64), &(usize, f64))| a.0 == b.0 && close(a.1, b.1);
    let fits = found.len() == due.len() && found.iter().zip(due).all(is_same);
    assert!(fits, "{found:?}, not {due:?}");
}

#[test]
fn early_waits_for_nobody() {
    let (mut rig, [fast, slow, ..], outputs, told) = two_ways(Plan::Early);
    for _ in 0..100 {
        rig.block(&[], BLOCK);
    }
    let at = rig.time + 5;
    let click = move |time| f64::from(u8::from(time == at));
    let inputs: [(StripId, &dyn Fn(u64) -> f64); 2] = [(fast, &click), (slow, &click)];
    let room = rig.run(&inputs, outputs[0], 10);
    is_about(&clicks(&room), &[(5, 1.0), (75, 1.0), (375, 1.0)]);
    assert_eq!(
        outputs.map(|output| rig.control.late(output)),
        [370, 370, 0]
    );
    assert_eq!(outputs.map(|output| rig.control.room(output)), [0; 3]);
    assert!(
        told.lock().expect("nobody else").is_empty(),
        "there is no moment"
    );
}

#[test]
fn together_brings_every_way_to_one_moment() {
    let (mut rig, [fast, slow, ..], outputs, told) = two_ways(Plan::Together(1000));
    for _ in 0..100 {
        rig.block(&[], BLOCK);
    }
    // The slow one comes 20 frames late besides.
    rig.control.change().late(slow, 20).give().expect("fine");
    for _ in 0..100 {
        rig.block(&[], BLOCK);
    }
    for output in outputs {
        let at = rig.time + 5;
        let click = move |time| f64::from(u8::from(time == at));
        let click_late = move |time| f64::from(u8::from(time == at + 20));
        let inputs: [(StripId, &dyn Fn(u64) -> f64); 2] = [(fast, &click), (slow, &click_late)];
        let heard = rig.run(&inputs, output, 20);
        let strength = if output == outputs[0] {
            3.0
        } else if output == outputs[1] {
            2.0
        } else {
            1.0
        };
        is_about(&clicks(&heard), &[(1005, strength)]);
    }
    assert_eq!(outputs.map(|output| rig.control.late(output)), [1000; 3]);
    assert_eq!(
        outputs.map(|output| rig.control.room(output)),
        [610, 610, 1000]
    );
    // Behind the slow device, 320 frames after its stamp, 680 are left.
    let told = told.lock().expect("nobody else").last().copied();
    assert_eq!(told, Some(rig.time - BLOCK as u64 + 680));
}

#[test]
fn a_way_that_is_longer_than_the_plan_is_told() {
    let (mut rig, _, outputs, _) = two_ways(Plan::Together(100));
    rig.block(&[], BLOCK);
    assert_eq!(rig.control.room(outputs[0]), -270);
    assert_eq!(rig.control.late(outputs[0]), 370);
    assert_eq!(rig.control.late(outputs[2]), 100);
}

#[test]
fn what_cannot_be_is_not_built() {
    let fails = |layout: Layout| layout.build().err();
    let new = || Layout::new(RATE, BLOCK, Plan::Early);

    // A sum that goes through the room into itself, and one beside that is fine.
    let mut layout = new();
    let (hand, sum, room) = (layout.input(), layout.bus(), layout.bus());
    layout.send(hand.at(Place::AfterMute), sum);
    layout.send(sum.at(Place::AfterMute), room);
    layout.send(room.at(Place::In), sum);
    assert_eq!(fails(layout), Some(LayoutError::Circle(vec![sum, room])));

    // A microphone steered by the loudspeakers that it is heard from.
    let mut layout = new();
    let (hand, sum) = (layout.input(), layout.bus());
    layout.send(hand.at(Place::AfterMute), sum);
    layout.insert(hand, late(0, 1.0), Key::Now(sum.at(Place::AfterMute)));
    assert_eq!(fails(layout), Some(LayoutError::Circle(vec![hand, sum])));

    // A device steered by what is behind itself.
    let mut layout = new();
    let hand = layout.input();
    layout.insert(hand, late(0, 1.0), Key::Now(hand.at(Place::AfterFader)));
    assert_eq!(fails(layout), Some(LayoutError::Circle(vec![hand])));

    let mut layout = new();
    let hand = layout.input();
    layout.send(hand.at(Place::In), hand);
    assert_eq!(fails(layout), Some(LayoutError::NoBus(hand)));

    let mut layout = new();
    let hand = layout.input();
    layout.insert(hand, late(0, 1.0), Key::None);
    let nowhere = hand.at(Place::Behind(2));
    layout.output(nowhere, None);
    assert_eq!(fails(layout), Some(LayoutError::NoPlace(nowhere)));

    let mut other = new();
    other.input();
    let foreign = other.input();
    let mut layout = new();
    layout.input();
    layout.output(foreign.at(Place::In), None);
    assert_eq!(fails(layout), Some(LayoutError::NoStrip(foreign)));

    // A device for a strip of another one.
    let mut layout = new();
    layout.input();
    layout.insert(foreign, late(0, 1.0), Key::None);
    assert_eq!(fails(layout), Some(LayoutError::NoStrip(foreign)));

    let mut layout = new();
    let hand = layout.input();
    let output = layout.output(hand.at(Place::In), Some(f64::NAN));
    assert_eq!(fails(layout), Some(LayoutError::Ceiling(output)));

    assert_eq!(
        fails(Layout::new(0, BLOCK, Plan::Early)),
        Some(LayoutError::Empty)
    );
    assert_eq!(
        fails(Layout::new(RATE, 0, Plan::Early)),
        Some(LayoutError::Empty)
    );
}

/// A device may be steered by what its strip had before it.
#[test]
fn a_key_is_of_this_block_or_of_the_one_before() {
    let mut layout = Layout::new(RATE, BLOCK, Plan::Early);
    let (hand, music, sum) = (layout.input(), layout.input(), layout.bus());
    layout.insert(
        hand,
        late(0, 0.0),
        Key::BlockBefore(sum.at(Place::AfterMute)),
    );
    layout.insert(music, late(0, 0.0), Key::Now(music.at(Place::In)));
    layout.send(music.at(Place::AfterMute), sum);
    layout.send(hand.at(Place::In), sum);
    let before = layout.output(hand.at(Place::BeforeFader), None);
    let now = layout.output(music.at(Place::BeforeFader), None);
    let mut rig = rig(layout);
    rig.open(&[hand, music, sum]);
    for _ in 0..20 {
        rig.block(&[], BLOCK);
    }
    // Each block is as many frames late as it is long itself.
    let count = |time: u64| (time - 1_000_000) as f64;
    for frames in [128, 64, 128, 1, 7, 128] {
        rig.block(&[(music, &count)], frames);
        let first = count(rig.time) - frames as f64;
        assert_eq!(rig.engine.output(now, frames)[0][0], first);
        let heard = rig.engine.output(before, frames)[0][0];
        let due = first - frames as f64;
        assert!(heard == due || due < 20.0 * 128.0, "{heard}, not {due}");
    }
}

/// With [`Plan::Together`] a key waits for the device that it steers.
#[test]
fn a_key_is_of_the_same_moment() {
    let mut layout = Layout::new(RATE, BLOCK, Plan::Together(500));
    let (voice, music) = (layout.input(), layout.input());
    layout.insert(music, late(100, 1.0), Key::None);
    layout.insert(music, late(0, 1.0), Key::Now(voice.at(Place::In)));
    let output = layout.output(music.at(Place::BeforeFader), None);
    let mut rig = rig(layout);
    for _ in 0..100 {
        rig.block(&[], BLOCK);
    }
    let at = rig.time + 9;
    let click = move |time| f64::from(u8::from(time == at));
    let heard = rig.run(&[(voice, &click), (music, &click)], output, 9);
    is_about(&clicks(&heard), &[(509, 2.0)]);
}

/// Four microphones are one wave, the room and the subwoofer another one.
#[test]
fn what_computes_beside_is_handed_over_together() {
    let log = Arc::new(Mutex::new(Vec::with_capacity(999)));
    let aside = |name, gain| Aside {
        name,
        own: late(0, gain),
        made: [Vec::with_capacity(BLOCK), Vec::with_capacity(BLOCK)],
        log: Arc::clone(&log),
    };
    let mut layout = Layout::new(RATE, BLOCK, Plan::Early);
    // The sum is made first here, and yet waits for the hands.
    let (sum, room, low) = (layout.bus(), layout.bus(), layout.bus());
    let hands = ["a", "b"].map(|name| {
        let hand = layout.input();
        layout.beside(hand, aside(name, 2.0), Key::None);
        layout.send(hand.at(Place::AfterMute), sum);
        hand
    });
    for (bus, name) in [(room, "room"), (low, "low")] {
        layout.send(sum.at(Place::AfterMute), bus);
        layout.beside(bus, aside(name, 10.0), Key::None);
    }
    let output = layout.output(room.at(Place::AfterMute), None);
    let mut rig = rig(layout);
    rig.open(&[sum, room, low, hands[0], hands[1]]);
    assert_eq!(rig.engine.waves(), 2);
    let sound = level(1.0);
    let heard = rig.run(&[(hands[0], &sound), (hands[1], &sound)], output, 20);
    assert!(close(heard[19 * BLOCK], 40.0), "{}", heard[19 * BLOCK]);

    let now = Instant::now();
    let untils = [1, 2].map(|s| now + Duration::from_secs(s));
    for (untils, due) in [(&untils[..], untils), (&untils[..1], [untils[0]; 2])] {
        log.lock().expect("nobody else").clear();
        rig.engine.process(rig.time, BLOCK, untils);
        rig.time += BLOCK as u64;
        let first = [
            ("a", None),
            ("b", None),
            ("a", Some(due[0])),
            ("b", Some(due[0])),
        ];
        let second = [("room", None), ("low", None)];
        let third = [("room", Some(due[1])), ("low", Some(due[1]))];
        let due = [&first[..], &second, &third].concat();
        assert_eq!(*log.lock().expect("nobody else"), due);
    }
}

/// 40 writes a second on one fader go as one line: no step is larger than that
/// of a move within 10 ms.
#[test]
fn many_writes_to_a_fader_make_no_step() {
    let mut layout = Layout::new(RATE, BLOCK, Plan::Early);
    let hand = layout.input();
    let output = layout.output(hand.at(Place::AfterMute), None);
    let mut rig = rig(layout);
    rig.open(&[hand]);
    rig.run(&[(hand, &level(1.0))], output, 20);
    let mut heard = vec![1.0];
    let mut before: f64 = 1.0;
    let mut steepest: f64 = 0.0;
    for write in 0..40 {
        let db = -10.0 + 10.0 * f64::from(write).sin();
        rig.control.change().fader(hand, db).give().expect("fine");
        let gain = 10_f64.powf(db / 20.0);
        steepest = steepest.max((gain - before).abs() / 960.0);
        before = gain;
        heard.extend(rig.run(&[(hand, &level(1.0))], output, 19));
        let last = heard.last().expect("there is sound");
        assert!(close(*last, gain), "{last}, not {gain}");
    }
    let step = heard.windows(2).map(|pair| (pair[1] - pair[0]).abs());
    let step = step.fold(0.0, f64::max);
    assert!(step <= steepest + 1e-12, "{step}, not {steepest}");
}

#[test]
fn a_fade_is_one_command_and_ends_where_something_else_is_written() {
    let mut layout = Layout::new(RATE, BLOCK, Plan::Early);
    let hand = layout.input();
    let output = layout.output(hand.at(Place::AfterMute), None);
    let mut rig = rig(layout);
    rig.open(&[hand]);
    let sound: [(StripId, &dyn Fn(u64) -> f64); 1] = [(hand, &level(1.0))];
    rig.run(&sound, output, 20);
    let second = Duration::from_secs(1);
    rig.control
        .change()
        .fade(hand, -40.0, second)
        .give()
        .expect("fine");
    let heard = rig.run(&sound, output, 375);
    assert!(close(heard[RATE as usize / 2 - 1], 0.1));
    // Another write, to another strip's value, does not touch it.
    rig.control.change().pan(hand, 0.0).give().expect("fine");
    let heard = rig.run(&sound, output, 375);
    assert!(close(heard[RATE as usize / 2 - 1], 0.01));
    rig.control
        .change()
        .fade(hand, 0.0, second)
        .give()
        .expect("fine");
    rig.run(&sound, output, 375);
    rig.control.change().fader(hand, 0.0).give().expect("fine");
    let heard = rig.run(&sound, output, 8);
    assert!(close(heard[959], 1.0), "{}", heard[959]);
}

/// All of a change is heard from one sample on, or nothing of it.
#[test]
fn a_change_is_made_whole_or_not_at_all() {
    let mut layout = Layout::new(RATE, BLOCK, Plan::Early);
    let (one, two, sum) = (layout.input(), layout.input(), layout.bus());
    let sends = [one, two].map(|strip| layout.send(strip.at(Place::AfterMute), sum));
    let output = layout.output(sum.at(Place::AfterMute), None);
    let (listener, _ears) = layout.listener(9);
    let mut rig = rig(layout);
    rig.open(&[one, two, sum]);
    let sound: [(StripId, &dyn Fn(u64) -> f64); 2] = [(one, &level(1.0)), (two, &level(-1.0))];
    rig.run(&sound, output, 20);
    // Two that take each other away stay so while both move.
    let change = rig.control.change().fader(one, HALF).send(sends[1], HALF);
    change.give().expect("fine");
    let heard = rig.run(&sound, output, 20);
    assert!(heard.iter().all(|x| x.abs() < 1e-12));

    let refused = [
        rig.control
            .change()
            .trim(one, 9.0)
            .fader(two, f64::NAN)
            .give(),
        rig.control.change().trim(one, 9.0).trim(two, 40.1).give(),
        rig.control.change().trim(one, 9.0).pan(two, 1.1).give(),
        rig.control
            .change()
            .trim(one, 9.0)
            .output(output, 41.0)
            .give(),
    ];
    for refused in refused {
        assert!(
            matches!(refused, Err(ChangeError::Setting(_))),
            "{refused:?}"
        );
    }
    let nowhere = one.at(Place::Behind(1));
    let refused = rig.control.change().trim(one, 9.0);
    let refused = refused.listen(listener, Some(nowhere)).give();
    assert_eq!(refused, Err(LayoutError::NoPlace(nowhere).into()));
    // Forgotten ones do nothing either.
    let _ = rig.control.change().trim(one, 9.0);
    rig.control.change().give().expect("nothing is fine");
    let heard = rig.run(&sound, output, 20);
    assert!(heard.iter().all(|x| x.abs() < 1e-12));
    rig.control
        .change()
        .output(output, -3.0)
        .trim(two, f64::NEG_INFINITY)
        .give()
        .expect("fine");
    let heard = rig.run(&sound, output, 20);
    assert!(close(heard[19 * BLOCK], 0.5 * 10_f64.powf(-3.0 / 20.0)));
}

#[test]
fn ids_of_another_layout_are_refused() {
    let mut other = Layout::new(RATE, BLOCK, Plan::Early);
    other.input();
    let strip = other.bus();
    let gate = || Gate::new(&GATE, RATE).expect("it can be");
    let device = other.device(strip, gate(), Key::None);
    let send = other.send(strip.at(Place::In), strip);
    let output = other.output(strip.at(Place::In), None);
    let (listener, _ears) = other.listener(9);

    let mut layout = Layout::new(RATE, BLOCK, Plan::Early);
    layout.input();
    let mut rig = rig(layout);
    let refused = rig.control.change().mute(strip, false).give();
    assert_eq!(refused, Err(LayoutError::NoStrip(strip).into()));
    let refused = [
        rig.control.change().set(device, &GATE, true).give(),
        rig.control.change().send(send, 0.0).give(),
        rig.control.change().output(output, 0.0).give(),
        rig.control.change().listen(listener, None).give(),
    ];
    let names = [
        "DeviceId(1, 0)",
        "SendId(0)",
        "OutputId(0)",
        "ListenerId(0)",
    ];
    for (refused, name) in refused.into_iter().zip(names) {
        assert_eq!(refused, Err(ChangeError::Unknown(name.into())));
    }
    assert_eq!(rig.engine.input(strip, 9), [&mut [0.0; 0], &mut [0.0; 0]]);
    assert_eq!(rig.engine.output(output, 9), [&[0.0; 0], &[0.0; 0]]);
    assert_eq!(rig.control.level(strip.at(Place::In)), [0.0; 2]);
    assert_eq!(rig.control.lowest(device), 1.0);
}

/// What cannot be is refused for a device as for a fader.
#[test]
fn a_device_and_a_way_refuse_what_they_cannot_have() {
    let mut layout = Layout::new(RATE, BLOCK, Plan::Early);
    let (hand, sum) = (layout.input(), layout.bus());
    let gate = Gate::new(&GATE, RATE).expect("it can be");
    // An id can be kept in two places.
    let gate = layout.device(hand, gate, Key::None);
    let gates: Vec<_> = std::iter::repeat_n(gate, 2).collect();
    let (gate, same) = (gates[0], gates[1]);
    let send = layout.send(hand.at(Place::In), sum);
    let mut rig = rig(layout);
    let never = GateSettings {
        attack_ms: -1.0,
        ..GATE
    };
    let refused = [
        rig.control.change().set(gate, &never, true).give(),
        rig.control.change().send(send, f64::NAN).give(),
    ];
    for refused in refused {
        assert!(matches!(refused, Err(ChangeError::Setting(_))));
    }
    rig.control
        .change()
        .set(same, &GATE, true)
        .give()
        .expect("fine");
    // It is started anew by a jump as every other one.
    rig.block(&[], BLOCK);
    rig.time = 0;
    rig.block(&[], BLOCK);
}

/// A chain beside the sound thread starts anew after a jump, too.
#[test]
fn a_jump_of_the_time_starts_what_is_beside_anew() {
    let mut layout = Layout::new(RATE, BLOCK, Plan::Early);
    let hand = layout.input();
    let aside = Aside {
        name: "a",
        own: late(100, 1.0),
        made: [Vec::with_capacity(BLOCK), Vec::with_capacity(BLOCK)],
        log: Arc::new(Mutex::new(Vec::with_capacity(99))),
    };
    layout.beside(hand, aside, Key::None);
    let output = layout.output(hand.at(Place::BeforeFader), None);
    let mut rig = rig(layout);
    rig.run(&[(hand, &level(1.0))], output, 3);
    rig.time -= 1;
    assert_eq!(rig.run(&[], output, 1), [0.0; BLOCK]);
}

/// A gate of ours, steered by another strip, by way of its settings.
#[test]
fn a_device_is_set_together_with_all_else() {
    let mut layout = Layout::new(RATE, BLOCK, Plan::Early);
    let hand = layout.input();
    let gate = Gate::new(&GATE, RATE).expect("it can be");
    let gate = layout.device(hand, gate, Key::None);
    let output = layout.output(hand.at(Place::AfterMute), None);
    let mut rig = rig(layout);
    rig.open(&[hand]);
    let quiet = level(1e-6);
    rig.control
        .change()
        .set(gate, &GATE, true)
        .give()
        .expect("fine");
    rig.run(&[(hand, &quiet)], output, 800);
    assert!(rig.control.lowest(gate) < 0.9);
    assert_eq!(
        rig.control.latency(gate),
        Gate::new(&GATE, RATE).expect("fine").latency() as u64
    );
    rig.control
        .change()
        .set(gate, &GATE, false)
        .give()
        .expect("fine");
    rig.run(&[(hand, &quiet)], output, 800);
    let _ = rig.control.lowest(gate);
    let heard = rig.run(&[(hand, &quiet)], output, 10);
    assert_eq!(heard[1000], 1e-6);
    assert_eq!(rig.control.lowest(gate), 1.0);
}

/// Three listen at once, each where it wants to, and change places without a step.
#[test]
fn listeners_hear_any_place() {
    let mut layout = Layout::new(RATE, BLOCK, Plan::Early);
    let (one, two) = (layout.input(), layout.input());
    layout.insert(one, late(0, 0.5), Key::None);
    let output = layout.output(one.at(Place::In), None);
    let mut all = [0; 3].map(|_| layout.listener(20 * BLOCK));
    let mut rig = rig(layout);
    let sound: [(StripId, &dyn Fn(u64) -> f64); 2] = [(one, &level(1.0)), (two, &level(0.25))];
    let mut room = vec![0.0; 40 * BLOCK + 1];
    rig.run(&sound, output, 2);
    assert_eq!(all[0].1.take(&mut room), 0, "nobody listens yet");

    let places = [
        one.at(Place::In),
        one.at(Place::BeforeFader),
        two.at(Place::In),
    ];
    let change = all
        .iter()
        .zip(places)
        .fold(rig.control.change(), |change, ((id, _), at)| {
            change.listen(*id, Some(at))
        });
    change.give().expect("fine");
    rig.run(&sound, output, 10);
    for ((_, ears), due) in all.iter_mut().zip([1.0, 0.5, 0.25]) {
        assert_eq!(ears.take(&mut room), 20 * BLOCK);
        let heard = &room[18 * BLOCK..20 * BLOCK];
        assert_eq!(heard[..2], [due, due / 2.0], "left and right");
        assert!(room[0] < 0.01, "it comes in");
    }

    let (id, ears) = &mut all[0];
    rig.control
        .change()
        .listen(*id, Some(places[2]))
        .give()
        .expect("fine");
    rig.run(&sound, output, 15);
    assert_eq!(ears.take(&mut room), 30 * BLOCK);
    let left: Vec<f32> = room[..30 * BLOCK].iter().step_by(2).copied().collect();
    assert_eq!((left[14 * BLOCK], left[0] > 0.9), (0.25, true));
    let step = left.windows(2).map(|pair| (pair[1] - pair[0]).abs());
    assert!(step.fold(0.0, f32::max) < 0.003);
    assert_eq!(rig.control.unheard(*id), 0);

    // Nobody takes it: the newest is lost, and the sound goes on.
    rig.run(&sound, output, 25);
    assert_eq!(rig.control.unheard(*id), 5 * BLOCK as u64);
    assert_eq!(ears.take(&mut room[..7]), 6, "whole frames");
    rig.control.change().listen(*id, None).give().expect("fine");
    ears.take(&mut room);
    rig.run(&sound, output, 10);
    let taken = ears.take(&mut room);
    assert!(taken < 20 * BLOCK);
    assert!(room[taken - 1].abs() < 0.01, "it goes out");
}

fn wav(samples: &[i16], channels: u16, rate: u32) -> tempfile::TempPath {
    let file = tempfile::NamedTempFile::new()
        .expect("a file")
        .into_temp_path();
    let spec = hound::WavSpec {
        channels,
        sample_rate: rate,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut writer = hound::WavWriter::create(&file, spec).expect("a file");
    for sample in samples {
        writer.write_sample(*sample).expect("there is room");
    }
    writer.finalize().expect("there is room");
    file
}

#[test]
fn a_file_is_played_on_command() {
    let mut layout = Layout::new(RATE, BLOCK, Plan::Early);
    let (player, mut feed) = layout.player(100_000);
    let output = layout.output(player.at(Place::In), None);
    let mut rig = rig(layout);
    let frames = RATE as usize / 10;
    let stereo: Vec<i16> = (0..frames).flat_map(|n| [n as i16, -(n as i16)]).collect();
    let file = wav(&stereo, 2, RATE);
    feed.write_wav(&file, Duration::ZERO, || true)
        .expect("it is fine");
    assert_eq!(feed.written(), frames as u64);
    assert_eq!(rig.run(&[], output, 9), vec![0.0; 9 * BLOCK], "it waits");

    rig.control.change().play(player, 0).give().expect("fine");
    let mut heard = rig.run(&[], output, 1);
    let sides = rig.engine.output(output, BLOCK);
    for (left, right) in sides[0].iter().zip(sides[1]) {
        assert_eq!(*left, -right, "both sides come in alike");
    }
    heard.extend(rig.run(&[], output, 9));
    let scale = f64::from(i16::MAX) + 1.0;
    assert!(heard[1].abs() < 1.0 / scale, "it comes in");
    assert_eq!(heard[600] * scale, 600.0);
    assert_eq!(rig.engine.output(output, 1)[1][0] * scale, -9.0 * 128.0);
    assert_eq!(rig.control.played(player), 1280);

    rig.control.change().stop(player).give().expect("fine");
    let heard = rig.run(&[], output, 10);
    assert_eq!(heard[BLOCK * 4..], vec![0.0; 6 * BLOCK]);
    let rest = rig.control.played(player);
    assert_eq!(rest, 1280 + 479, "it stands while it is silent");

    // The second half of the same file, fed meanwhile.
    let half = Duration::from_millis(50);
    let from = feed.written();
    feed.write_wav(&file, half, || true).expect("it is fine");
    rig.control
        .change()
        .play(player, from)
        .give()
        .expect("fine");
    let heard = rig.run(&[], output, 10);
    assert_eq!(heard[600] * scale, 4800.0 + 600.0);
    assert_eq!(rig.control.dry(player), 0);
    rig.run(&[], output, 30);
    assert_eq!(rig.control.dry(player), 40 * 128 - 4800);

    // Told to play what comes only later, it waits without going on.
    let from = feed.written() + 1;
    rig.control
        .change()
        .play(player, from)
        .give()
        .expect("fine");
    assert_eq!(rig.run(&[], output, 9)[BLOCK * 8], 0.0);
    assert!(feed.write([0.1; 2]) && feed.write([0.5; 2]));
    // For 100 ms more may come.
    rig.run(&[], output, 76);
    assert_eq!(rig.control.played(player), from + 1);
}

/// A file of numbers with a point; and a player that is sent back goes on.
#[test]
fn a_player_cannot_go_back() {
    let file = tempfile::NamedTempFile::new()
        .expect("a file")
        .into_temp_path();
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate: RATE,
        bits_per_sample: 32,
        sample_format: hound::SampleFormat::Float,
    };
    let mut writer = hound::WavWriter::create(&file, spec).expect("a file");
    for frame in 0..9000 {
        writer.write_sample(frame as f32).expect("there is room");
    }
    writer.finalize().expect("there is room");
    let mut layout = Layout::new(RATE, BLOCK, Plan::Early);
    let (player, mut feed) = layout.player(9000);
    let output = layout.output(player.at(Place::In), None);
    let mut rig = rig(layout);
    feed.write_wav(&file, Duration::ZERO, || false)
        .expect("it is fine");
    rig.control.change().play(player, 0).give().expect("fine");
    rig.run(&[], output, 10);
    rig.control.change().play(player, 0).give().expect("fine");
    let heard = rig.run(&[], output, 10);
    let due: Vec<f64> = (1280..2560).map(f64::from).collect();
    assert_eq!(heard, due);
}

#[test]
fn a_file_waits_for_room_and_has_the_right_rate() {
    let mut layout = Layout::new(RATE, BLOCK, Plan::Early);
    let (_, mut feed) = layout.player(3);
    let mono = wav(&[16384; 9], 1, RATE);
    let mut asked = 0;
    let go_on = || {
        asked += 1;
        asked < 3
    };
    feed.write_wav(&mono, Duration::ZERO, go_on)
        .expect("it was ended");
    assert_eq!((asked, feed.written(), feed.room()), (3, 3, 0));
    for (channels, rate) in [(1, 48_000), (3, RATE)] {
        let file = wav(&[0; 9], channels, rate);
        let error = feed.write_wav(&file, Duration::ZERO, || false);
        assert!(matches!(error, Err(WavError::Other { here: RATE, .. })));
    }
    let error = feed.write_wav("nowhere".as_ref(), Duration::ZERO, || false);
    assert!(matches!(error, Err(WavError::File(_))));
}

/// Gives no number when it is asked to, and goes on so until it starts anew.
struct Breaks(bool);

impl Insert for Breaks {
    fn latency(&self) -> usize {
        0
    }
    fn process(&mut self, [left, _]: [&mut [f64]; 2], _: [&[f64]; 2]) {
        self.0 |= left[0] == 0.5;
        if self.0 {
            left[3] = f64::NAN;
        }
    }
    fn restart(&mut self) {
        self.0 = false;
    }
}

#[test]
fn a_broken_block_is_silent_and_the_next_one_is_not() {
    let mut layout = Layout::new(RATE, BLOCK, Plan::Early);
    let hand = layout.input();
    let device: DeviceId = layout.insert(hand, Breaks(false), Key::None);
    let output = layout.output(hand.at(Place::BeforeFader), None);
    let mut rig = rig(layout);
    assert_eq!(rig.control.broken(device), 0);
    assert_eq!(rig.run(&[(hand, &level(0.5))], output, 1), [0.0; BLOCK]);
    assert_eq!(rig.run(&[(hand, &level(0.25))], output, 1), [0.25; BLOCK]);
    assert_eq!(rig.control.broken(device), 1);
    assert_eq!(rig.control.broken_input(hand), 0);
    assert_eq!(
        rig.run(&[(hand, &level(f64::NAN))], output, 1),
        [0.0; BLOCK]
    );
    assert_eq!(rig.control.broken_input(hand), 1);
    assert_eq!(rig.control.blocks(), 3);
}

/// After a jump of the time nothing of before is heard; a lost block is none.
#[test]
fn a_jump_of_the_time_starts_the_devices_anew() {
    for (jump, is_new) in [
        (0, false),
        (RATE as i64, false),
        (RATE as i64 + 1, true),
        (-1, true),
    ] {
        let mut layout = Layout::new(RATE, BLOCK, Plan::Early);
        let hand = layout.input();
        layout.insert(hand, late(100, 1.0), Key::None);
        let output = layout.output(hand.at(Place::BeforeFader), None);
        let limited = layout.output(hand.at(Place::In), Some(0.0));
        let mut rig = rig(layout);
        rig.run(&[(hand, &level(1.0))], output, 20);
        rig.time = rig.time.saturating_add_signed(jump);
        let heard = rig.run(&[], output, 1);
        assert_eq!(heard[0], f64::from(u8::from(!is_new)), "{jump}");
        let limited = rig.engine.output(limited, 1)[0][0];
        assert_eq!(limited == 0.0, is_new, "{jump}: {limited}");
    }
}

#[test]
fn an_output_with_a_ceiling_stays_under_it() {
    let mut layout = Layout::new(RATE, BLOCK, Plan::Early);
    let hand = layout.input();
    let output = layout.output(hand.at(Place::In), Some(HALF));
    let mut rig = rig(layout);
    let heard = rig.run(&[(hand, &|time| (time as f64 * 0.1).sin())], output, 50);
    let peak = heard.iter().fold(0.0, |peak: f64, x| peak.max(x.abs()));
    assert!((0.45..=0.501).contains(&peak), "{peak}");
    assert!((rig.control.output_lowest(output) - 0.5).abs() < 0.05);
    assert!(rig.control.late(output) > 0);
}

/// The hall: 24 strips with a device each, three buses, 14 channels at outputs.
/// Blocks of any length give the same sound.
#[test]
fn the_hall_sounds_the_same_in_blocks_of_any_length() {
    let build = || {
        let mut layout = Layout::new(RATE, BLOCK, Plan::Early);
        let inputs: Vec<StripId> = (0..21).map(|_| layout.input()).collect();
        let (sum, room, low) = (layout.bus(), layout.bus(), layout.bus());
        for (nth, strip) in inputs.iter().enumerate() {
            layout.insert(*strip, late(nth, 0.9), Key::None);
            layout.send(strip.at(Place::AfterMute), sum);
        }
        layout.send(sum.at(Place::AfterMute), room);
        layout.send(room.at(Place::In), low);
        let taps = [
            room.at(Place::AfterMute),
            low.at(Place::AfterMute),
            sum.at(Place::BeforeFader),
            inputs[0].at(Place::AfterFader),
            inputs[1].at(Place::AfterFader),
            inputs[2].at(Place::In),
            inputs[3].at(Place::BeforeFader),
        ];
        let outputs = taps.map(|tap| layout.output(tap, None));
        let mut rig = rig(layout);
        rig.open(&inputs);
        rig.open(&[sum, room, low]);
        (rig, inputs, outputs)
    };
    let sound = |time: u64| (time as f64 * 0.07).sin() * 0.1;
    let hear = |lengths: &[usize]| {
        let (mut rig, inputs, outputs) = build();
        let inputs: Vec<(StripId, &dyn Fn(u64) -> f64)> =
            inputs.iter().map(|strip| (*strip, &sound as _)).collect();
        let mut heard = vec![Vec::new(); outputs.len()];
        let mut spent = Duration::ZERO;
        for frames in lengths.iter().cycle() {
            if heard[0].len() >= 96_000 {
                break;
            }
            let begun = Instant::now();
            rig.block(&inputs, *frames);
            spent += begun.elapsed();
            for (heard, output) in heard.iter_mut().zip(&outputs) {
                heard.extend_from_slice(rig.engine.output(*output, *frames)[0]);
            }
        }
        heard.iter_mut().for_each(|heard| heard.truncate(96_000));
        (heard, spent)
    };
    let (whole, spent) = hear(&[BLOCK]);
    println!("a second of the hall at 96 kHz took {spent:?}");
    assert!(
        whole
            .iter()
            .all(|heard| heard.iter().any(|x| x.abs() > 0.05))
    );
    assert!(whole == hear(&[16]).0);
    assert!(whole == hear(&[1, 127, 64, 33]).0);
}

/// What is set low before there is sound is not heard on its way down.
#[test]
fn the_first_settings_are_there_at_once() {
    for nth in 0..5 {
        let mut layout = Layout::new(RATE, BLOCK, Plan::Early);
        let (hand, sum) = (layout.input(), layout.bus());
        let send = layout.send(hand.at(Place::AfterMute), sum);
        let output = layout.output(sum.at(Place::AfterMute), None);
        let mut rig = rig(layout);
        let low = f64::NEG_INFINITY;
        let change = rig.control.change().mute(hand, false).mute(sum, false);
        let change = match nth {
            0 => change.trim(hand, low),
            1 => change.fader(hand, low),
            2 => change.pan(hand, 1.0),
            3 => change.send(send, low),
            _ => change.output(output, low),
        };
        change.give().expect("fine");
        let heard = rig.run(&[(hand, &level(1.0))], output, 10);
        let peak = heard.iter().fold(0.0, |peak: f64, x| peak.max(x.abs()));
        assert!(peak < 1e-15, "{nth}: {peak}");
    }
}

/// The next file begins whole, however much is left of the one before.
#[test]
fn nothing_of_the_next_file_is_used_up_by_the_end_of_the_last_one() {
    for left in [0, 200, 479, 5000] {
        let mut layout = Layout::new(RATE, BLOCK, Plan::Early);
        let (player, mut feed) = layout.player(100_000);
        let output = layout.output(player.at(Place::In), None);
        let mut rig = rig(layout);
        for _ in 0..10 * BLOCK + left {
            assert!(feed.write([0.25; 2]));
        }
        rig.control.change().play(player, 0).give().expect("fine");
        rig.run(&[], output, 10);
        let from = feed.written();
        for frame in 0..2000 {
            assert!(feed.write([1.0 + frame as f32; 2]));
        }
        rig.control
            .change()
            .play(player, from)
            .give()
            .expect("fine");
        let heard = rig.run(&[], output, 15);
        assert!(heard.contains(&1000.0), "left {left}");
        if left >= 479 {
            assert!(heard[100] > 0.15 && heard[100] < 0.25, "it goes out");
        }
        let first = heard
            .iter()
            .position(|x| *x == 1000.0)
            .expect("it was there")
            - 999;
        // At the latest with the block after the old one has gone out.
        assert!(first <= 4 * BLOCK, "left {left}: {first}");
        let second = heard[first + 1];
        assert!(second > 0.0 && second <= 2.0, "left {left}: {second}");
        assert_eq!(
            rig.control.played(player),
            from + (15 * BLOCK - first) as u64
        );
        assert_eq!(rig.control.dry(player), 0, "left {left}");
    }
}

/// Told to play before anything is fed, it comes in when there is something.
#[test]
fn a_player_waits_for_its_first_frame() {
    let mut layout = Layout::new(RATE, BLOCK, Plan::Early);
    let (player, mut feed) = layout.player(1000);
    let output = layout.output(player.at(Place::In), None);
    let mut rig = rig(layout);
    rig.control.change().play(player, 0).give().expect("fine");
    rig.run(&[], output, 10);
    assert_eq!(
        (rig.control.dry(player), rig.control.played(player)),
        (0, 0)
    );
    assert_eq!(feed.room(), 1000);
    for _ in 0..999 {
        feed.write([1.0; 2]);
    }
    assert_eq!(feed.room(), 1);
    let heard = rig.run(&[], output, 5);
    assert!(heard[0] < 0.01 && heard[490] == 1.0, "it comes in");
}

#[test]
fn what_is_told_to_the_wrong_one_is_refused() {
    let mut layout = Layout::new(RATE, BLOCK, Plan::Early);
    let hand = layout.input();
    let gate = Gate::new(&GATE, RATE).expect("it can be");
    layout.device(hand, gate, Key::None);
    let mut rig = rig(layout);
    let refused = [
        rig.control.change().play(hand, 0).give(),
        rig.control.change().stop(hand).give(),
    ];
    for refused in refused {
        let error = ChangeError::Unknown("player StripId(0)".into());
        assert_eq!(refused, Err(error));
    }
    let mut other = Layout::new(RATE, BLOCK, Plan::Early);
    let strip = other.input();
    let flat = EqualiserSettings { bands: Vec::new() };
    let equaliser = Equaliser::new(&flat, RATE).expect("it can be");
    let equaliser = other.device(strip, equaliser, Key::None);
    let refused = rig.control.change().set(equaliser, &flat, true).give();
    assert_eq!(refused, Err(ChangeError::Unknown("DeviceId(0, 0)".into())));
}

/// However late somebody says a source is, the sound thread goes on.
#[test]
fn no_lateness_is_too_much() {
    for plan in [Plan::Early, Plan::Together(100)] {
        let (mut rig, [fast, slow, ..], outputs, _) = two_ways(plan);
        rig.control
            .change()
            .late(slow, usize::MAX)
            .give()
            .expect("fine");
        rig.run(&[(fast, &level(1.0))], outputs[0], 3);
        assert!(rig.control.room(outputs[0]) <= 0);
    }
}

#[test]
fn a_listener_has_room_for_a_block_at_least() {
    let mut layout = Layout::new(RATE, BLOCK, Plan::Early);
    let hand = layout.input();
    let output = layout.output(hand.at(Place::In), None);
    let (listener, mut ears) = layout.listener(1);
    let mut rig = rig(layout);
    let change = rig
        .control
        .change()
        .listen(listener, Some(hand.at(Place::In)));
    change.give().expect("fine");
    rig.run(&[(hand, &level(1.0))], output, 1);
    assert_eq!(ears.take(&mut [0.0; 999]), 2 * BLOCK);
}

/// After a long hole the key of the block before it is silence.
#[test]
fn a_jump_of_the_time_silences_the_key_too() {
    let mut layout = Layout::new(RATE, BLOCK, Plan::Early);
    let hand = layout.input();
    layout.insert(hand, late(0, 0.0), Key::BlockBefore(hand.at(Place::In)));
    let output = layout.output(hand.at(Place::BeforeFader), None);
    let mut rig = rig(layout);
    let heard = rig.run(&[(hand, &level(1.0))], output, 2);
    assert_eq!(heard[BLOCK], 1.0);
    rig.time += 10 * u64::from(RATE);
    assert_eq!(rig.run(&[], output, 1), [0.0; BLOCK]);
}

/// A chain that is taken in the next block costs no wave, and its way is a block
/// longer, whatever length the blocks have.
#[test]
fn a_chain_may_be_taken_a_block_later() {
    let log = Arc::new(Mutex::new(Vec::with_capacity(9999)));
    let mut layout = Layout::new(RATE, BLOCK, Plan::Early);
    let hand = layout.input();
    let aside = Aside {
        name: "a",
        own: late(50, 2.0),
        made: [Vec::with_capacity(BLOCK), Vec::with_capacity(BLOCK)],
        log: Arc::clone(&log),
    };
    let device = layout.beside_later(hand, aside, Key::None);
    let output = layout.output(hand.at(Place::BeforeFader), None);
    let mut rig = rig(layout);
    assert_eq!(rig.engine.waves(), 0);
    let begin = rig.time;
    let count = move |time: u64| (time - begin) as f64;
    let mut heard = Vec::new();
    for frames in [128, 1, 64, 127, 0, 128, 128, 33, 128] {
        rig.block(&[(hand, &count)], frames);
        heard.extend_from_slice(rig.engine.output(output, frames)[0]);
    }
    for (at, heard) in heard.iter().enumerate() {
        assert_eq!(*heard, 2.0 * (at as f64 - 178.0).max(0.0), "at {at}");
    }
    assert_eq!(rig.control.late(output), 178);
    assert_eq!(rig.control.latency(device), 178);
    // After a jump nothing of before is heard.
    rig.time += 10 * u64::from(RATE);
    let heard = rig.run(&[], output, 4);
    assert_eq!(heard, vec![0.0; 4 * BLOCK]);
}

/// A player of ones at full gain, with so many frames fed, and what is heard of it.
struct Ones {
    rig: Rig,
    player: StripId,
    output: OutputId,
    feed: Feed,
    heard: Vec<f64>,
}

impl Ones {
    fn new() -> Self {
        Self::with_room(100_000)
    }

    fn with_room(frames: usize) -> Self {
        let mut layout = Layout::new(RATE, BLOCK, Plan::Early);
        let (player, feed) = layout.player(frames);
        let output = layout.output(player.at(Place::In), None);
        let mut rig = rig(layout);
        rig.control.change().play(player, 0).give().expect("fine");
        Self {
            rig,
            player,
            output,
            feed,
            heard: vec![0.0],
        }
    }

    fn feed(&mut self, frames: usize) {
        for _ in 0..frames {
            assert!(self.feed.write([1.0; 2]));
        }
    }

    fn run(&mut self, blocks: usize) -> Vec<f64> {
        let heard = self.rig.run(&[], self.output, blocks);
        self.heard.extend_from_slice(&heard);
        heard
    }

    /// The largest step from one sample to the next.
    fn step(&self) -> f64 {
        let steps = self.heard.windows(2).map(|two| (two[1] - two[0]).abs());
        steps.fold(0.0, f64::max)
    }

    fn counts(&self) -> (u64, u64) {
        let control = &self.rig.control;
        (control.played(self.player), control.dry(self.player))
    }
}

/// The smallest step with which 480 frames go from nothing to all.
const FADE: f64 = 1.0 / 480.0 + 1e-12;

/// A page that plays into the hall loses its connection and comes back.
#[test]
fn a_feed_that_breaks_off_is_no_click_and_neither_is_its_return() {
    for fed in [1000, 1023, 1024, 5000, 5001] {
        let mut ones = Ones::new();
        ones.feed(fed);
        let blocks = fed / BLOCK + 10;
        ones.run(blocks);
        assert!(ones.heard.contains(&1.0), "{fed}");
        assert_eq!(ones.heard[fed], 0.0, "{fed}: out with its last frame");
        let dry = (blocks * BLOCK - fed) as u64;
        assert_eq!(ones.counts(), (fed as u64, dry));
        for _ in 0..3 {
            ones.feed(1920);
            ones.run(15);
        }
        assert_eq!(ones.heard.last(), Some(&1.0));
        // It waited for the second piece.
        assert_eq!(ones.counts(), (fed as u64 + 30 * 128, dry + 15 * 128));
        assert!(ones.step() <= FADE, "{fed}: {}", ones.step());
    }
}

/// A feed that is hardly ahead is heard too, and stays ahead then.
#[test]
fn a_feed_in_small_pieces_is_heard_without_a_click() {
    for piece in [1, 3, 8, 15, 38, 70].map(|blocks| blocks * BLOCK) {
        for ahead in [0, 72, 300, 400, 1000] {
            let mut ones = Ones::new();
            ones.feed(ahead);
            for _ in 0..40_000 / piece {
                ones.feed(piece);
                ones.run(piece / BLOCK);
            }
            let end = ones.heard.len() - 10_000;
            let least = ones.heard[end..].iter().copied().fold(1.0, f64::min);
            assert_eq!(least, 1.0, "{piece}, {ahead} ahead");
            assert!(ones.step() <= FADE, "{piece}, {ahead}: {}", ones.step());
        }
    }
}

/// What is left of a file after a hole is played to its end, however short it is.
#[test]
fn the_rest_of_a_file_does_not_wait_for_more() {
    for (rest, most) in [(1, 0.0), (480, 0.0), (700, 220.0 / 480.0), (960, 1.0)] {
        let mut ones = Ones::new();
        ones.feed(1000);
        ones.run(10);
        ones.feed(rest);
        let heard = ones.run(74);
        assert!(heard.iter().all(|x| *x == 0.0), "more may come");
        let heard = ones.run(12);
        assert_eq!(ones.counts().0, 1000 + rest as u64);
        let peak = heard.iter().copied().fold(0.0, f64::max);
        assert!((peak - most).abs() < 1e-9, "{rest}: {peak}");
        assert!(ones.step() <= FADE, "{rest}: {}", ones.step());
    }
}

/// With little room there is less to go out over, and it is heard all the same.
#[test]
fn a_player_with_little_room_is_heard() {
    for room in [256, 480, 512, 600, 1500] {
        let mut ones = Ones::with_room(room);
        for _ in 0..200 {
            let fits = ones.feed.room();
            ones.feed(fits);
            ones.run(1);
        }
        let end = ones.heard.len() - 100 * BLOCK;
        assert!(ones.heard[end..].iter().all(|x| *x == 1.0), "{room}");
        ones.run(20);
        assert_eq!(ones.heard.last(), Some(&0.0));
        let fade = (room / 4).min(480) as f64;
        let step = ones.step();
        assert!(step <= 1.0 / fade + 1e-12, "{room}: {step}");
    }
}

/// The first frames of the next file come while many of the last one are left.
#[test]
fn what_is_passed_over_does_not_hide_that_something_came() {
    let mut ones = Ones::new();
    ones.feed(3000);
    ones.run(10);
    let player = ones.player;
    ones.rig.control.change().stop(player).give().expect("fine");
    ones.run(100);
    let from = ones.feed.written();
    ones.feed(BLOCK);
    let change = &mut ones.rig.control;
    change.change().play(player, from).give().expect("fine");
    ones.run(1);
    assert_eq!(ones.counts().0, from, "more may come");
}

/// After a hole, however long, it comes in when the next piece will be there
/// before it has to go out again.
#[test]
fn it_comes_in_again_when_it_is_far_enough_ahead() {
    for (piece, room, pieces) in [
        (900, 100_000, 3),
        (960, 100_000, 3),
        (1000, 100_000, 2),
        // There is no room for more.
        (5000, 5000, 1),
    ] {
        for hole in [20, 200] {
            let mut ones = Ones::with_room(room);
            ones.feed(1000);
            ones.run(hole);
            for _ in 1..pieces {
                ones.feed(piece);
                let heard = ones.run(5);
                assert!(heard.iter().all(|x| *x == 0.0), "{piece}, {hole}");
            }
            ones.feed(piece);
            assert!(ones.run(5)[1] > 0.0, "{piece}, {hole}");
        }
    }
}

/// A piece and 5 ms have room, and no more.
#[test]
fn a_steady_feed_with_little_room_does_not_go_out_again_and_again() {
    for (room, piece) in [(1920, 1024), (3000, 1920), (5000, 2944), (6000, 3968)] {
        for begin in 0..4 {
            let mut ones = Ones::with_room(room);
            ones.feed(begin * 200);
            for block in 0..3000 {
                if (block * BLOCK) % piece < BLOCK {
                    let fits = ones.feed.room().min(piece);
                    ones.feed(fits);
                }
                ones.run(1);
            }
            let end = ones.heard.len() - 100_000;
            let least = ones.heard[end..].iter().copied().fold(1.0, f64::min);
            assert_eq!(least, 1.0, "{room}, {piece}, {begin}");
            assert!(ones.step() <= FADE, "{room}, {piece}: {}", ones.step());
        }
    }
}

/// The block falls into the moment in which a short file is written.
#[test]
fn a_short_file_that_is_just_being_written_begins_at_once() {
    let mut ones = Ones::new();
    ones.feed(100);
    ones.run(1);
    ones.feed(4700);
    let heard = ones.run(50);
    assert!(heard[1] > 0.0);
    assert_eq!(ones.counts().0, 4800);
}
