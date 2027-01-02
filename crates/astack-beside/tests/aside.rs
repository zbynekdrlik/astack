//! Devices that are late, hang, panic and give nonsense, in threads of their own.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Barrier, Condvar, Mutex};
use std::thread::{self, ThreadId};
use std::time::{Duration, Instant};

use assert_no_alloc::{assert_no_alloc, violation_count};
use astack_beside::{
    Aside, AsideError, Handover, HandoverError, Look, Rank, Relay, Seat, SeatError, Watch,
};
use astack_core::{Beside, Insert};
use astack_graph::{Key, Layout, Place, Plan};

#[global_allocator]
static ALLOCATOR: assert_no_alloc::AllocDisabler = assert_no_alloc::AllocDisabler;

const RATE: u32 = 48_000;
const FRAMES: usize = 64;
/// No test takes that long, so whoever waits until then fails by the clock.
const LONG: Duration = Duration::from_secs(20);

/// In the first sample of a block: what the device is to do with it.
const PANIC: f64 = 99.0;
const NONSENSE: f64 = 77.0;

/// What a test sees of a device and tells it.
#[derive(Default)]
struct Strings {
    /// While it is held the device gives nothing back.
    held: Mutex<bool>,
    released: Condvar,
    latency: AtomicUsize,
    restarts: AtomicU64,
    /// It panics at the next block.
    panics: AtomicBool,
    blocks: AtomicU64,
    ended: Mutex<Option<ThreadId>>,
}

impl Strings {
    fn hold(&self, is_held: bool) {
        *self.held.lock().expect("nobody panics with it") = is_held;
        self.released.notify_all();
    }

    fn ended(&self) -> Option<ThreadId> {
        *self.ended.lock().expect("nobody panics with it")
    }
}

/// Half the sound and the whole key, as late as it says.
struct Half {
    strings: Arc<Strings>,
    line: [VecDeque<f64>; 2],
}

impl Half {
    fn new(latency: usize) -> (Self, Arc<Strings>) {
        let strings = Arc::new(Strings::default());
        strings.latency.store(latency, Ordering::Relaxed);
        let line = || VecDeque::from(vec![0.0; latency]);
        let device = Self {
            strings: Arc::clone(&strings),
            line: [line(), line()],
        };
        (device, strings)
    }
}

impl Insert for Half {
    fn latency(&self) -> usize {
        self.strings.latency.load(Ordering::Relaxed)
    }

    fn process(&mut self, sound: [&mut [f64]; 2], key: [&[f64]; 2]) {
        self.strings.blocks.fetch_add(1, Ordering::Relaxed);
        let held = self.strings.held.lock().expect("nobody panics with it");
        drop((self.strings.released.wait_while(held, |held| *held)).expect("nobody panics"));
        let panics = self.strings.panics.load(Ordering::Relaxed);
        assert!(!panics && sound[0][0] != PANIC, "told to");
        let latency = self.latency();
        let is_nonsense = sound[0][0] == NONSENSE;
        for ((side, key), line) in sound.into_iter().zip(key).zip(&mut self.line) {
            for (at, sample) in side.iter_mut().enumerate() {
                line.push_back(*sample / 2.0 + key.get(at).unwrap_or(&0.0));
                while line.len() < latency + 1 {
                    line.push_front(0.0);
                }
                while line.len() > latency + 1 {
                    line.pop_front();
                }
                *sample = line.pop_front().unwrap_or_default();
            }
            if is_nonsense {
                side[1] = f64::NAN;
            }
        }
    }

    fn restart(&mut self) {
        self.strings.restarts.fetch_add(1, Ordering::Relaxed);
        for line in &mut self.line {
            line.iter_mut().for_each(|sample| *sample = 0.0);
        }
    }
}

impl Drop for Half {
    fn drop(&mut self) {
        *self.strings.ended.lock().expect("nobody panics with it") = Some(thread::current().id());
    }
}

/// A tone, so that every step in it is seen.
fn tone(frame: usize) -> f64 {
    (frame as f64 * 0.01).sin()
}

/// Does what the sound thread does, which makes no memory and gives none back.
fn still(work: impl FnOnce()) {
    let before = violation_count();
    assert_no_alloc(work);
    assert_eq!(violation_count(), before, "the sound thread made memory");
}

struct Rig<B = Aside> {
    aside: B,
    watch: Watch,
    strings: Arc<Strings>,
    frame: usize,
}

impl Rig {
    fn new(latency: usize) -> Self {
        let (device, strings) = Half::new(latency);
        let (aside, watch) = Aside::new(device, RATE, FRAMES, &Seat::default()).expect("it can be");
        Self {
            aside,
            watch,
            strings,
            frame: 0,
        }
    }
}

impl<B: Beside> Rig<B> {
    fn hand(&mut self, frames: usize) {
        let sound: Vec<f64> = (self.frame..self.frame + frames).map(tone).collect();
        still(|| self.aside.hand([&sound, &sound], [&[], &[]]));
        self.frame += frames;
    }

    fn take(&mut self, frames: usize, patience: Duration) -> Vec<f64> {
        let mut heard = [vec![9.0; frames], vec![9.0; frames]];
        let [left, right] = &mut heard;
        still(|| self.aside.take([left, right], Instant::now() + patience));
        let [left, right] = heard;
        assert_eq!(left, right);
        left
    }

    fn block(&mut self, patience: Duration) -> Vec<f64> {
        self.hand(FRAMES);
        self.take(FRAMES, patience)
    }

    /// A block whose first sample tells the device something.
    fn tell(&mut self, what: f64) -> Vec<f64> {
        self.aside.hand([&[what; FRAMES]; 2], [&[]; 2]);
        self.take(FRAMES, LONG)
    }

    /// The last block as it is `latency` frames later, at `level`.
    fn due(&self, latency: usize, level: f64) -> Vec<f64> {
        let frames = self.frame - FRAMES..self.frame;
        let at = |frame: usize| frame.checked_sub(latency).map_or(0.0, tone);
        frames.map(|frame| at(frame) * level).collect()
    }

    fn look(&self) -> Look {
        self.watch.look()
    }
}

fn eventually(what: &str, is_so: impl Fn() -> bool) {
    let begun = Instant::now();
    while !is_so() {
        assert!(begun.elapsed() < LONG, "never: {what}");
        thread::sleep(Duration::from_millis(1));
    }
}

fn largest_step(heard: &[f64]) -> f64 {
    let steps = heard.windows(2).map(|pair| (pair[1] - pair[0]).abs());
    steps.fold(0.0, f64::max)
}

#[test]
fn each_block_comes_back_within_itself() {
    for latency in [0, 100] {
        let mut rig = Rig::new(latency);
        assert_eq!(rig.aside.latency(), latency);
        for _ in 0..50 {
            let heard = rig.block(LONG);
            assert_eq!(heard, rig.due(latency, 0.5));
        }
        for frames in [1, 17, FRAMES] {
            rig.hand(frames);
            let heard = rig.take(frames, LONG);
            let due = (rig.frame - 1).saturating_sub(latency);
            assert_eq!(heard[frames - 1], tone(due) / 2.0);
        }
        let look = rig.look();
        assert_eq!((look.blocks, look.dry, look.missed), (53, 0, 0));
        assert!(look.longest > Duration::ZERO && look.longest < look.worked);
        assert_eq!(look.panic, None);
    }
}

#[test]
fn both_sides_and_the_key_go_their_own_way() {
    let mut rig = Rig::new(0);
    let mut heard = [[9.0; 4]; 2];
    // A key that is longer than the sound is no harm, nor one of one side.
    for (key, due) in [([0.25, -0.25], [0.75, -0.5]), ([0.5, 0.0], [1.0, -0.25])] {
        let keys = key.map(|sample| [sample; 2 * FRAMES]);
        let right = if key[1] == 0.0 { &[][..] } else { &keys[1][..] };
        rig.aside.hand([&[1.0; 4], &[-0.5; 4]], [&keys[0], right]);
        let [one, other] = &mut heard;
        rig.aside.take([one, other], Instant::now() + LONG);
        assert_eq!(heard, due.map(|sample| [sample; 4]));
    }
}

#[test]
fn who_computes_too_long_is_passed_over_and_comes_back_with_a_fade() {
    let mut rig = Rig::new(100);
    rig.aside.stand_in_at(0.25);
    let mut heard = Vec::new();
    for _ in 0..4 {
        heard.extend(rig.block(LONG));
    }
    rig.strings.hold(true);
    let short = Duration::from_millis(3);
    let begun = Instant::now();
    let missed = rig.block(short);
    assert!(begun.elapsed() >= short);
    assert_eq!(missed[FRAMES - 1], rig.due(100, 0.25)[FRAMES - 1]);
    heard.extend(missed);
    assert_eq!((rig.look().missed, rig.look().dry), (1, 1));
    rig.strings.hold(false);
    // Nothing is missing in what it remembers: all of this block comes out of
    // the one it was late with and the one before.
    let back = rig.block(LONG);
    assert_eq!(back[FRAMES - 1], rig.due(100, 0.5)[FRAMES - 1]);
    heard.extend(back);
    let next = rig.block(LONG);
    assert_eq!(next, rig.due(100, 0.5));
    heard.extend(next);
    let step = largest_step(&heard);
    assert!(step < 0.02, "{step}");
    let look = rig.look();
    assert_eq!((look.blocks, look.missed, look.dry), (7, 1, 1));
    // Again within a second, it is left out for longer.
    rig.strings.hold(true);
    rig.block(Duration::ZERO);
    rig.strings.hold(false);
    for _ in 0..8 {
        rig.block(LONG);
        assert_eq!(rig.look().missed, 2);
    }
    assert_eq!(rig.look().dry, 10);
    rig.block(LONG);
    assert_eq!(rig.block(LONG), rig.due(100, 0.5));
    assert_eq!(rig.look().dry, 10);
}

/// Of a device that hangs nobody expects anything after eight blocks.
#[test]
fn who_is_eight_blocks_behind_is_not_waited_for() {
    let mut rig = Rig::new(100);
    rig.strings.hold(true);
    for _ in 0..8 {
        rig.block(Duration::ZERO);
    }
    let begun = Instant::now();
    assert_eq!(rig.block(LONG), rig.due(100, 1.0));
    assert!(begun.elapsed() < LONG);
    assert_eq!((rig.look().missed, rig.look().dry), (8, 9));
    rig.strings.hold(false);
    eventually("it does all eight", || {
        rig.strings.blocks.load(Ordering::Relaxed) == 8
    });
    // One is missing now, so what it makes of the next two has a hole in it: of
    // its delay only 64 frames are filled behind that.
    let mut dry = 9;
    let mut heard = Vec::new();
    while heard != rig.due(100, 0.5) {
        heard = rig.block(LONG);
        dry = rig.look().dry;
        assert!(dry < 40, "it never comes back");
    }
    // Two for that, and the eight of a device that was late again and again.
    assert_eq!((rig.look().missed, dry), (8, 19));
}

#[test]
fn a_panic_is_told_and_nobody_waits_for_it() {
    let mut rig = Rig::new(0);
    for _ in 0..3 {
        rig.block(LONG);
    }
    let begun = Instant::now();
    rig.tell(PANIC);
    for _ in 0..20 {
        rig.block(LONG);
        let heard = rig.block(LONG);
        assert_eq!(heard, rig.due(0, 1.0));
    }
    assert!(begun.elapsed() < LONG);
    eventually("the panic is told", || rig.look().panic.is_some());
    let look = rig.look();
    assert!(look.panic.expect("it is").contains("told to"));
    assert_eq!((look.blocks, look.dry, look.missed), (44, 41, 0));
    eventually("it is dropped", || rig.strings.ended().is_some());
    assert_ne!(rig.strings.ended(), Some(thread::current().id()));
}

#[test]
fn what_is_no_number_is_not_heard_and_the_device_begins_again() {
    let mut rig = Rig::new(0);
    rig.block(LONG);
    let heard = rig.tell(NONSENSE);
    assert_eq!(heard[FRAMES - 1], NONSENSE, "the dry sound");
    let look = rig.look();
    assert_eq!((look.unusable, look.dry, look.missed), (1, 1, 0));
    assert_eq!(rig.strings.restarts.load(Ordering::Relaxed), 1);
    rig.block(LONG);
    assert_eq!(rig.block(LONG), rig.due(0, 0.5));
    // One with a delay is heard when that has filled with sound again.
    let mut rig = Rig::new(FRAMES);
    rig.tell(NONSENSE);
    rig.block(LONG);
    assert_eq!(rig.look().unusable, 1);
    assert_eq!(rig.look().dry, 2);
    rig.block(LONG);
    assert_eq!(rig.look().dry, 2);
}

/// Each of them waits for the other three in every block, which takes no time
/// when they compute at once and is never over when they take turns.
#[test]
fn four_compute_at_once() {
    struct Together(Arc<Barrier>);
    impl Insert for Together {
        fn latency(&self) -> usize {
            0
        }
        fn process(&mut self, sound: [&mut [f64]; 2], _: [&[f64]; 2]) {
            self.0.wait();
            sound
                .into_iter()
                .flatten()
                .for_each(|sample| *sample *= 3.0);
        }
        fn restart(&mut self) {}
    }
    let barrier = Arc::new(Barrier::new(4));
    let mut asides = [(); 4].map(|()| {
        let device = Together(Arc::clone(&barrier));
        Aside::new(device, RATE, FRAMES, &Seat::default()).expect("it can be")
    });
    let sound = [1.0; FRAMES];
    let mut heard = [[0.0; FRAMES]; 2];
    for _ in 0..200 {
        still(|| {
            for (aside, _) in &mut asides {
                aside.hand([&sound, &sound], [&[], &[]]);
            }
            let until = Instant::now() + LONG;
            for (aside, _) in &mut asides {
                let [left, right] = &mut heard;
                aside.take([left, right], until);
                assert_eq!(heard, [[3.0; FRAMES]; 2]);
            }
        });
    }
    for (_, watch) in &asides {
        assert_eq!((watch.look().blocks, watch.look().dry), (200, 0));
    }
}

#[test]
fn after_a_restart_nothing_of_before_is_heard() {
    let mut rig = Rig::new(100);
    for _ in 0..4 {
        rig.block(LONG);
    }
    rig.hand(FRAMES);
    still(|| rig.aside.restart());
    assert_eq!(rig.take(FRAMES, LONG), [0.0; FRAMES]);
    let from = rig.frame;
    let mut heard = Vec::new();
    for _ in 0..4 {
        heard.extend(rig.block(LONG));
    }
    assert_eq!(heard[..100], [0.0; 100]);
    assert_eq!(heard[100], tone(from) / 2.0);
    assert_eq!(rig.strings.restarts.load(Ordering::Relaxed), 1);
    assert_eq!(rig.look().dry, 0);
}

/// The dry sound goes to the new place first, and the device is heard from there
/// when its delay has filled: between the two places lies as much as the whole
/// sound.
#[test]
fn another_delay_is_told_and_reached_without_a_step() {
    for (before, after) in [(0, 50), (0, 480), (480, 100), (100, 480), (480, 0)] {
        let mut rig = Rig::new(before);
        let mut heard = Vec::new();
        for _ in 0..20 {
            heard.extend(rig.block(LONG));
        }
        rig.strings.latency.store(after, Ordering::Relaxed);
        heard.extend(rig.block(LONG));
        assert_eq!(rig.aside.latency(), after);
        for _ in 0..20 {
            heard.extend(rig.block(LONG));
        }
        // The tone itself has steps of 0.01, and a fade is a block long.
        let step = largest_step(&heard);
        assert!(step < 0.06, "{before} to {after}: {step}");
        assert_eq!(heard[40 * FRAMES..], rig.due(after, 0.5));
        let filled = after.div_ceil(FRAMES).max(1) as u64;
        assert_eq!(rig.look().dry, filled, "{before} to {after}");
    }
}

/// That is all the dry sound can wait for.
#[test]
fn a_delay_is_kept_up_to_a_second() {
    let mut rig = Rig::new(0);
    rig.strings.latency.store(60_000, Ordering::Relaxed);
    rig.block(LONG);
    assert_eq!(rig.aside.latency(), RATE as usize);
    let (device, _) = Half::new(60_000);
    let (aside, _) = Aside::new(device, RATE, FRAMES, &Seat::default()).expect("it can be");
    assert_eq!(aside.latency(), RATE as usize);
    let mut rig = Rig::new(60_000);
    rig.strings.hold(true);
    let mut heard = Vec::new();
    for _ in 0..800 {
        heard = rig.block(Duration::ZERO);
    }
    assert_eq!(heard, rig.due(RATE as usize, 1.0));
    rig.strings.hold(false);
}

#[test]
fn a_block_that_is_not_for_it_is_dry_and_leaves_a_hole() {
    let mut rig = Rig::new(FRAMES);
    rig.block(LONG);
    rig.hand(FRAMES + 1);
    let heard = rig.take(FRAMES + 1, LONG);
    assert_eq!(heard[FRAMES], tone(FRAMES), "one block of it is its delay");
    assert_eq!((rig.look().blocks, rig.look().dry), (2, 1));
    rig.block(LONG);
    assert_eq!(rig.look().dry, 2, "its delay has not filled");
    rig.block(LONG);
    assert_eq!(rig.look().dry, 2);
    rig.hand(0);
    assert_eq!(rig.take(3, LONG), [0.0; 3]);
    assert_eq!(rig.look().blocks, 4, "nothing is no block");
    rig.block(LONG);
    assert_eq!(rig.look().dry, 2, "and no hole");
}

#[test]
fn what_is_asked_for_beyond_the_block_is_silent() {
    let mut rig = Rig::new(0);
    rig.hand(FRAMES);
    let heard = rig.take(2 * FRAMES, LONG);
    assert_eq!(heard[FRAMES - 1], tone(FRAMES - 1) / 2.0);
    assert_eq!(heard[FRAMES..], [0.0; FRAMES]);
    rig.hand(FRAMES);
    let heard = rig.take(FRAMES / 2, LONG);
    assert_eq!(heard[9], tone(FRAMES + 9) / 2.0, "the block's beginning");
    assert_eq!(rig.take(3, LONG), [0.0; 3]);
}

#[test]
fn blocks_that_nobody_takes_cost_nothing() {
    let mut rig = Rig::new(0);
    for block in 1..=50 {
        rig.hand(FRAMES);
        eventually("it is done", || {
            rig.strings.blocks.load(Ordering::Relaxed) == block
        });
    }
    // The last of them may be on its way back, but there is room for more.
    assert_eq!(rig.block(LONG), rig.due(0, 0.5));
    assert_eq!(rig.look().dry, 0);
}

#[test]
fn who_drops_it_waits_for_nobody_and_the_device_ends_in_its_thread() {
    let mut rig = Rig::new(0);
    rig.strings.hold(true);
    rig.block(Duration::ZERO);
    eventually("it has the block", || {
        rig.strings.blocks.load(Ordering::Relaxed) == 1
    });
    let Rig {
        aside,
        strings,
        watch,
        ..
    } = rig;
    drop(aside);
    assert_eq!(strings.ended(), None);
    strings.hold(false);
    eventually("it ends", || strings.ended().is_some());
    assert_ne!(strings.ended(), Some(thread::current().id()));
    assert_eq!(watch.look().panic, None);
    // One that sleeps is woken for it.
    let Rig { aside, strings, .. } = Rig::new(0);
    thread::sleep(Duration::from_millis(20));
    drop(aside);
    eventually("it ends", || strings.ended().is_some());
}

/// A relay with a device of this delay in it.
fn relay(latency: usize, level: f64) -> (Rig<Relay>, Handover) {
    let mut rig = Rig::new(latency);
    rig.aside.stand_in_at(level);
    let (aside, handover) = Relay::new(rig.aside);
    let rig = Rig {
        aside,
        watch: rig.watch,
        strings: rig.strings,
        frame: 0,
    };
    (rig, handover)
}

impl Rig<Relay> {
    /// Gives the next one and looks at that from now on.
    fn next(&mut self, handover: &mut Handover, latency: usize, level: f64) {
        let Rig {
            mut aside,
            watch,
            strings,
            ..
        } = Rig::new(latency);
        aside.stand_in_at(level);
        handover.give(aside).expect("there is room");
        (self.watch, self.strings) = (watch, strings);
    }
}

#[test]
fn after_a_panic_the_next_one_goes_on_without_a_step() {
    for (before, after) in [(0, 0), (100, 100), (0, 100), (100, 0)] {
        let (mut rig, mut handover) = relay(before, 0.25);
        let mut heard = Vec::new();
        for _ in 0..4 {
            heard.extend(rig.block(LONG));
        }
        rig.strings.panics.store(true, Ordering::Relaxed);
        for _ in 0..3 {
            heard.extend(rig.block(LONG));
        }
        assert_eq!(heard[6 * FRAMES..], rig.due(before, 0.25));
        let (old, ended) = (rig.watch.clone(), Arc::clone(&rig.strings));
        eventually("it is told", || old.look().panic.is_some());
        rig.next(&mut handover, after, 0.25);
        assert!(handover.is_waiting());
        for _ in 0..8 {
            heard.extend(rig.block(LONG));
            assert!(!handover.is_waiting());
        }
        let step = largest_step(&heard);
        assert!(step < 0.03, "{before} to {after}: {step}");
        assert_eq!(heard[14 * FRAMES..], rig.due(after, 0.5));
        assert_eq!(rig.aside.latency(), after);
        // Two blocks fill 100 frames; without a delay it is the one of the change.
        let dry = if after == 0 { 1 } else { 2 };
        let look = rig.look();
        assert_eq!((look.blocks, look.dry, look.panic), (8, dry, None));
        assert_eq!((old.look().blocks, old.look().dry), (7, 3));
        eventually("it is dropped", || ended.ended().is_some());
        assert!(handover.take_back().is_some());
        assert!(handover.take_back().is_none());
    }
}

/// The dry sound between them is as loud as the next one was told.
#[test]
fn between_two_that_work_there_is_no_step() {
    for (before, after) in [(0, 0), (100, 100), (0, 100), (100, 0)] {
        let (mut rig, mut handover) = relay(before, 0.0);
        let mut heard = Vec::new();
        for _ in 0..4 {
            heard.extend(rig.block(LONG));
        }
        let old = Arc::clone(&rig.strings);
        rig.next(&mut handover, after, 0.75);
        let first = rig.block(LONG);
        let due = rig.due(after, 0.75);
        assert!((first[FRAMES - 1] - due[FRAMES - 1]).abs() < 1e-12);
        heard.extend(first);
        // That is not the next one yet.
        assert_eq!(rig.look().dry, 1);
        for _ in 0..7 {
            heard.extend(rig.block(LONG));
        }
        let step = largest_step(&heard);
        assert!(step < 0.03, "{before} to {after}: {step}");
        assert_eq!(heard[11 * FRAMES..], rig.due(after, 0.5));
        // It sleeps until somebody takes it back, and ends in its own thread.
        assert_eq!(old.blocks.load(Ordering::Relaxed), 4);
        assert_eq!(old.ended(), None);
        drop(handover.take_back());
        eventually("it ends", || old.ended().is_some());
    }
}

/// As a filter that says its delay only when it is switched on.
#[test]
fn the_next_one_may_say_its_delay_later() {
    let (mut rig, mut handover) = relay(0, 1.0);
    let mut heard = rig.block(LONG);
    rig.next(&mut handover, 0, 1.0);
    heard.extend(rig.block(LONG));
    rig.strings.latency.store(2 * FRAMES, Ordering::Relaxed);
    for _ in 0..8 {
        heard.extend(rig.block(LONG));
    }
    assert!(largest_step(&heard) < 0.04);
    assert_eq!(heard[9 * FRAMES..], rig.due(2 * FRAMES, 0.5));
    // A jump of the mixer is for the one that plays.
    still(|| rig.aside.restart());
    assert_eq!(rig.block(LONG), [0.0; FRAMES]);
    assert_eq!(rig.strings.restarts.load(Ordering::Relaxed), 1);
}

/// Whoever goes back to the one before gets nothing of what that heard then.
#[test]
fn one_that_plays_again_has_forgotten_the_sound_before() {
    let (mut rig, mut handover) = relay(0, 1.0);
    rig.block(LONG);
    let first = Arc::clone(&rig.strings);
    rig.next(&mut handover, 0, 1.0);
    rig.block(LONG);
    let again = handover.take_back().expect("it came back");
    handover.give(again).expect("there is room");
    for _ in 0..3 {
        rig.block(LONG);
    }
    assert_eq!(first.blocks.load(Ordering::Relaxed), 4);
    assert_eq!(first.restarts.load(Ordering::Relaxed), 1);
    assert_eq!(rig.strings.restarts.load(Ordering::Relaxed), 0, "a new one");
}

/// Until the next one says its delay, that of the one before holds.
#[test]
fn a_next_one_that_is_late_leaves_the_dry_sound_where_it_is() {
    let (mut rig, mut handover) = relay(100, 1.0);
    for _ in 0..4 {
        rig.block(LONG);
    }
    rig.next(&mut handover, 0, 1.0);
    rig.strings.hold(true);
    let heard = rig.block(Duration::ZERO);
    assert_eq!(rig.aside.latency(), 100);
    assert_eq!(heard[FRAMES - 1], rig.due(100, 1.0)[FRAMES - 1]);
    rig.strings.hold(false);
}

#[test]
fn only_one_waits_and_it_has_to_fit() {
    let (mut rig, mut handover) = relay(0, 1.0);
    let make = |rate, frames| {
        let (device, _) = Half::new(0);
        let (aside, _) = Aside::new(device, rate, frames, &Seat::default()).expect("it can be");
        aside
    };
    for (rate, frames) in [(RATE, FRAMES / 2), (2 * RATE, FRAMES)] {
        let refused = handover.give(make(rate, frames));
        assert_eq!(refused, Err(HandoverError::Sound));
    }
    assert!(!handover.is_waiting());
    rig.next(&mut handover, 0, 1.0);
    let refused = handover.give(make(RATE, FRAMES));
    assert_eq!(refused, Err(HandoverError::Waiting));
    // One after the other, and nobody takes any back but who gives.
    for _ in 0..20 {
        rig.block(LONG);
        rig.next(&mut handover, 0, 1.0);
    }
    // The dry one, and the one that leads over.
    rig.block(LONG);
    rig.block(LONG);
    assert_eq!(rig.block(LONG), rig.due(0, 0.5));
    assert!(handover.take_back().is_some());
    assert!(handover.take_back().is_none());
}

#[test]
fn what_cannot_be_is_an_error() {
    let refused = |rate, frames, seat: &Seat| {
        let (device, strings) = Half::new(0);
        let error = Aside::new(device, rate, frames, seat).err();
        eventually("the device is dropped", || strings.ended().is_some());
        error.expect("it cannot be")
    };
    for (rate, frames) in [(0, FRAMES), (RATE, 0)] {
        let error = refused(rate, frames, &Seat::default());
        assert!(matches!(error, AsideError::Sound { .. }), "{error}");
    }
    for processors in [vec![], vec![64]] {
        let seat = Seat {
            processors: Some(processors),
            ..Seat::default()
        };
        let error = refused(RATE, FRAMES, &seat);
        assert!(matches!(error, AsideError::Seat(_)), "{error}");
    }
}

/// Says where its thread is, in the first sample of the block.
struct Where<F>(F);

impl<F: FnMut() -> f64 + Send> Insert for Where<F> {
    fn latency(&self) -> usize {
        0
    }
    fn process(&mut self, sound: [&mut [f64]; 2], _: [&[f64]; 2]) {
        sound.into_iter().for_each(|side| side[0] = (self.0)());
    }
    fn restart(&mut self) {}
}

/// What `says` in the thread of a device at `seat`, and why not at its rank.
fn at(seat: &Seat, says: fn() -> f64) -> Result<(f64, Option<String>), AsideError> {
    let (mut aside, watch) = Aside::new(Where(says), RATE, 1, seat)?;
    let mut heard = [[0.0]; 2];
    let [left, right] = &mut heard;
    aside.hand([&[0.5]; 2], [&[]; 2]);
    aside.take([left, right], Instant::now() + LONG);
    Ok((heard[0][0], watch.look().refused))
}

fn ranked(rank: Rank) -> Seat {
    Seat {
        processors: None,
        rank,
    }
}

#[cfg(target_os = "linux")]
mod linux {
    use rustix::process::{Resource, getpriority_process, getrlimit};
    use rustix::thread::{CpuSet, gettid, sched_getaffinity};

    use super::*;

    /// Who sleeps until the next block comes needs no processor.
    #[test]
    #[allow(unsafe_code)]
    fn without_sound_it_does_nothing() {
        let mut time = libc::timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        // SAFETY: the clock of the calling thread is written during the call.
        let worked = move || {
            unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut time) };
            time.tv_sec as f64 + time.tv_nsec as f64 / 1e9
        };
        let (mut aside, _) =
            Aside::new(Where(worked), RATE, 1, &Seat::default()).expect("it can be");
        let mut ask = || {
            let mut heard = [[0.0]; 2];
            let [left, right] = &mut heard;
            aside.hand([&[0.5]; 2], [&[]; 2]);
            aside.take([left, right], Instant::now() + LONG);
            heard[0][0]
        };
        let before = ask();
        thread::sleep(Duration::from_millis(500));
        let took = ask() - before;
        assert!(took < 0.02, "{took} s of a processor");
    }

    fn mine() -> CpuSet {
        sched_getaffinity(None).expect("it says so")
    }

    #[test]
    #[allow(unsafe_code)]
    fn it_runs_on_its_processors() {
        let there: Vec<u32> = (0..64).filter(|nth| mine().is_set(*nth as usize)).collect();
        let on = |processors: Vec<u32>| Seat {
            processors: Some(processors),
            rank: Rank::Normal,
        };
        let only = there[there.len() - 1];
        let says = || {
            let bits = (0..64).filter(|nth| mine().is_set(*nth));
            // Of one processor its number.
            bits.sum::<usize>() as f64
        };
        let (heard, refused) = at(&on(vec![only]), says).expect("it is there");
        assert_eq!((heard, refused), (f64::from(only), None));
        assert!(mine().count() as usize >= there.len(), "this thread stays");
        // SAFETY: it only asks.
        let all = unsafe { libc::sysconf(libc::_SC_NPROCESSORS_CONF) };
        // A computer with all 64 has none to miss.
        if let Some(missing) = u32::try_from(all).ok().filter(|missing| *missing < 64) {
            for processors in [vec![missing], vec![only, missing]] {
                let error = at(&on(processors), says).expect_err("it is not there");
                let is_refused = matches!(error, AsideError::Seat(SeatError::Refused(_)));
                assert!(is_refused, "{error}");
            }
        }
    }

    /// An account without the right to it is told so, and has its sound.
    #[test]
    #[allow(unsafe_code)]
    fn it_has_its_rank_or_says_why_not() {
        // SAFETY: both only ask about the calling thread.
        let policy = || f64::from(unsafe { libc::sched_getscheduler(0) });
        let (heard, refused) = at(&ranked(Rank::Sound), policy).expect("it can be");
        let may = getrlimit(Resource::Rtprio).current != Some(0);
        match refused {
            None => assert_eq!(heard, f64::from(libc::SCHED_FIFO)),
            Some(why) => {
                assert!(!may, "{why}");
                assert_eq!(heard, f64::from(libc::SCHED_OTHER));
            }
        }
        let nice = || f64::from(getpriority_process(Some(gettid())).expect("it says so"));
        let here = nice();
        for (rank, due) in [
            (Rank::High, -10.0),
            (Rank::AboveNormal, -5.0),
            (Rank::Normal, here),
        ] {
            let (heard, refused) = at(&ranked(rank), nice).expect("it can be");
            let due = if refused.is_some() { here } else { due };
            assert_eq!(heard, due, "{rank:?}, {refused:?}");
            assert!(rank != Rank::Normal || refused.is_none());
        }
    }
}

#[cfg(windows)]
#[allow(unsafe_code)]
mod windows {
    use ::windows::Win32::System::Threading::{
        GetCurrentThread, GetThreadPriority, SetThreadAffinityMask,
    };

    use super::*;

    #[test]
    fn it_runs_on_its_processors() {
        // Windows says where a thread was when it is put somewhere.
        // SAFETY: only the calling thread is moved.
        let says = || unsafe { SetThreadAffinityMask(GetCurrentThread(), 1) } as f64;
        let on = |processors: &[u32]| Seat {
            processors: Some(processors.into()),
            rank: Rank::Normal,
        };
        for (processors, due) in [(&[0][..], 1.0), (&[1], 2.0), (&[0, 1], 3.0)] {
            let (heard, _) = at(&on(processors), says).expect("they are there");
            assert_eq!(heard, due);
        }
        // A computer with all 64 has none to miss.
        let many = thread::available_parallelism().expect("it says so").get();
        if many < 64 {
            let error = at(&on(&[63]), says).expect_err("it is not there");
            let is_refused = matches!(error, AsideError::Seat(SeatError::Refused(_)));
            assert!(is_refused, "{error}");
        }
    }

    #[test]
    fn it_has_its_rank() {
        // SAFETY: it only asks about the calling thread.
        let says = || f64::from(unsafe { GetThreadPriority(GetCurrentThread()) });
        for (rank, due) in [
            (Rank::High, 2.0),
            (Rank::AboveNormal, 1.0),
            (Rank::Normal, 0.0),
        ] {
            let (heard, refused) = at(&ranked(rank), says).expect("it can be");
            assert_eq!((heard, refused), (due, None), "{rank:?}");
        }
        // By the service for sound, or without it time critical.
        let (heard, refused) = at(&ranked(Rank::Sound), says).expect("it can be");
        println!("the rank of sound is {heard}");
        assert_eq!(refused, None);
    }
}

/// As the mixer of a hall has them: a filter for each of two microphones, beside
/// each other, and their sum.
#[test]
fn a_mixer_has_it_in_its_strips() {
    let mut layout = Layout::new(RATE, FRAMES, Plan::Early);
    let (sum, steers) = (layout.bus(), layout.input());
    let (mut watches, mut handovers) = (Vec::new(), Vec::new());
    let hands = [(); 2].map(|()| {
        let hand = layout.input();
        let (device, _) = Half::new(0);
        let (aside, watch) = Aside::new(device, RATE, FRAMES, &Seat::default()).expect("it can be");
        let (relay, handover) = Relay::new(aside);
        layout.beside(hand, relay, Key::Now(steers.at(Place::In)));
        handovers.push(handover);
        layout.send(hand.at(Place::BeforeFader), sum);
        watches.push(watch);
        hand
    });
    let output = layout.output(sum.at(Place::In), None);
    let (mut engine, _control) = layout.build().expect("it can be");
    for block in 0..20 {
        for (hand, level) in [(hands[0], 1.0), (hands[1], 3.0), (steers, 0.25)] {
            for side in engine.input(hand, FRAMES) {
                side.fill(level);
            }
        }
        let start = 1_000_000 + block * FRAMES as u64;
        engine.process(start, FRAMES, &[Instant::now() + LONG]);
        assert_eq!(engine.output(output, FRAMES), [[2.5; FRAMES]; 2], "{block}");
    }
    for watch in watches {
        assert_eq!((watch.look().blocks, watch.look().dry), (20, 0));
    }
}
