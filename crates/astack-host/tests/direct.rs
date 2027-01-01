//! Chains within the block with the test plug-in, in the three programs it takes:
//! one that looks after the plug-ins (this test once more), the plug-ins' own
//! process, and this one with the sound.
//!
//! How fast it goes is measured by `astack-probe direct`. Here a block may take as
//! long as it needs, so that a busy computer changes nothing, except where a test
//! is about one that is late.

#![allow(clippy::expect_used, clippy::panic)]

use std::io::{BufRead as _, BufReader, Write as _};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::time::{Duration, Instant};

use assert_no_alloc::{AllocDisabler, assert_no_alloc, violation_count};
use astack_host::{
    Direct, DirectChain, Door, Event, Failure, HostError, Keeper, Knob, Plugin, Room, SavedState,
};
use astack_testplug::{CRASH, HANG, KEY, LONGER, SPOIL, Settings, stall};

#[global_allocator]
static ALLOCATOR: AllocDisabler = AllocDisabler;

const RATE: u32 = 96_000;
const FRAMES: usize = 128;
/// For what comes at once, but not on a computer that has much else to do.
const LONG: Duration = Duration::from_secs(20);
/// Tells this test that it is the program that looks after the plug-ins.
const KEEPER: &str = "ASTACK_HOST_KEEPER";

fn helper() -> &'static Path {
    Path::new(env!("CARGO_BIN_EXE_astack-home"))
}

fn plugin(folder: &Path, settings: Settings) -> Plugin {
    Plugin {
        file: astack_testplug::install(folder).expect("the test plug-in was built"),
        state: Some(SavedState::new(settings.to_state())),
    }
}

fn direct(key: Option<usize>) -> Direct {
    Direct {
        rate: RATE,
        frames: FRAMES,
        key,
        off: Vec::new(),
        names: Vec::new(),
        room: Room::default(),
        variables: key.map(|_| (KEY.into(), "1".into())).into_iter().collect(),
    }
}

/// Of a gain and a delay.
fn settings(gain: f64, delay: u32) -> Settings {
    Settings {
        gain,
        delay,
        ..Settings::default()
    }
}

/// A chain that this program looks after too.
struct Own {
    chain: DirectChain,
    keeper: Keeper,
    door: Door,
    _folder: tempfile::TempDir,
}

fn own(settings: Settings, key: Option<usize>) -> Own {
    let folder = tempfile::tempdir().expect("a folder");
    let plugins = [plugin(folder.path(), settings)];
    let (door, keeper) = Door::open(helper(), &plugins, &direct(key)).expect("it opens");
    Own {
        chain: DirectChain::enter(&door).expect("nobody is in it"),
        keeper,
        door,
        _folder: folder,
    }
}

/// One block there and back: `sample` in both channels, the right one negative.
/// The sound thread's half of it takes no memory.
fn block(chain: &mut DirectChain, sample: f64, key: f64, patience: Duration) -> Vec<f64> {
    event(chain, sample, sample, key, patience)
}

/// The same, where the first sample is another one: what the plug-in does
/// something at.
fn event(
    chain: &mut DirectChain,
    first: f64,
    sample: f64,
    key: f64,
    patience: Duration,
) -> Vec<f64> {
    let mut sound = [vec![sample; FRAMES], vec![-sample; FRAMES]];
    (sound[0][0], sound[1][0]) = (first, -first);
    let key = [vec![key; FRAMES], vec![-key; FRAMES]];
    let mut heard = [vec![9.0; FRAMES], vec![9.0; FRAMES]];
    assert_no_alloc(|| {
        chain.hand([&sound[0], &sound[1]], [&key[0], &key[1]]);
        let [left, right] = &mut heard;
        chain.take([left, right], Instant::now() + patience);
    });
    assert_eq!(violation_count(), 0);
    let [left, right] = heard;
    let mirrored: Vec<f64> = right.iter().map(|sample| -sample).collect();
    assert_eq!(left, mirrored);
    left
}

/// Blocks of `sample` until `is_it` is what is heard of one.
fn until(chain: &mut DirectChain, sample: f64, is_it: impl Fn(&[f64]) -> bool) -> Vec<f64> {
    let start = Instant::now();
    loop {
        let heard = block(chain, sample, 0.0, Duration::from_millis(5));
        if is_it(&heard) {
            return heard;
        }
        assert!(start.elapsed() < LONG, "still heard: {:?}", &heard[..4]);
    }
}

fn all(sample: f64) -> impl Fn(&[f64]) -> bool {
    move |heard| heard.iter().all(|heard| *heard == sample)
}

#[test]
fn a_block_comes_back_within_itself_and_only_the_plug_ins_delay_it() {
    let mut own = own(settings(0.5, 200), None);
    assert_eq!(own.chain.latency(), 200);
    let sample = |number: usize| (number % 1000) as f64 / 1024.0;
    let mut heard = Vec::new();
    for begin in (0..40).map(|number| number * FRAMES) {
        let sound: Vec<f64> = (begin..begin + FRAMES).map(sample).collect();
        let mut out = [vec![9.0; FRAMES], vec![9.0; FRAMES]];
        own.chain.hand([&sound, &sound], [&[], &[]]);
        let [left, right] = &mut out;
        own.chain.take([left, right], Instant::now() + LONG);
        heard.extend_from_slice(&out[0]);
    }
    let expected = |frame: usize| {
        frame
            .checked_sub(200)
            .map_or(0.0, |from| sample(from) / 2.0)
    };
    let expected: Vec<f64> = (0..heard.len()).map(expected).collect();
    assert_eq!(heard, expected);
}

/// The plug-in takes the second input out of the first one.
#[test]
fn a_second_input_reaches_the_plug_in_that_is_to_have_it() {
    let mut own = own(settings(0.5, 0), Some(0));
    assert!(all(0.25)(&block(&mut own.chain, 0.75, 0.25, LONG)));
    assert!(all(0.375)(&block(&mut own.chain, 0.75, 0.0, LONG)));
}

#[test]
fn who_has_no_second_input_says_so() {
    let folder = tempfile::tempdir().expect("a folder");
    let plugins = [plugin(folder.path(), settings(0.5, 0))];
    for slot in [0, 1] {
        let direct = Direct {
            key: Some(slot),
            ..direct(None)
        };
        let opened = Door::open(helper(), &plugins, &direct);
        let error = opened.map(|_| ()).expect_err("there is none");
        assert!(matches!(error, HostError::NoKey { .. }), "{error}");
    }
}

#[test]
fn a_second_is_the_longest_delay() {
    let folder = tempfile::tempdir().expect("a folder");
    let mut plugin = plugin(folder.path(), settings(0.5, RATE));
    let open = |plugin: &Plugin| {
        let plugins = std::slice::from_ref(plugin);
        Door::open(helper(), plugins, &direct(None)).map(|_| ())
    };
    open(&plugin).expect("a second is fine");
    let state = settings(0.5, RATE + 1).to_state();
    plugin.state = Some(SavedState::new(state));
    let error = open(&plugin).expect_err("it is too long");
    assert!(matches!(error, HostError::TooLong { frames } if frames == RATE as usize + 1));
}

#[test]
fn one_at_a_time_goes_through_a_door_and_the_next_one_goes_on() {
    let mut own = own(settings(0.5, 0), None);
    assert!(all(0.5)(&block(&mut own.chain, 1.0, 0.0, LONG)));
    let second = DirectChain::enter(&own.door).map(|_| ());
    assert!(matches!(second, Err(HostError::Door(_))), "{second:?}");
    let door = own.door.clone();
    drop(own.chain);
    let mut next = DirectChain::enter(&door).expect("there is room again");
    assert!(all(0.25)(&block(&mut next, 0.5, 0.0, LONG)));
    drop(own.keeper);
    assert!(DirectChain::enter(&door).is_err(), "the door goes with it");
}

/// What is late is not waited for, and the dry sound has the level it was given.
#[test]
fn what_comes_too_late_is_covered_at_the_level_that_was_asked_for() {
    let mut own = own(settings(0.5, 0), None);
    own.chain.stand_in_at(0.25);
    assert!(all(0.5)(&block(&mut own.chain, 1.0, 0.0, LONG)));
    let begun = Instant::now();
    let patience = Duration::from_millis(20);
    let heard = event(&mut own.chain, stall(400), 1.0, 0.0, patience);
    let took = begun.elapsed();
    assert!(took >= patience, "it waited for {took:?}");
    assert!(took < Duration::from_millis(300), "it waited for {took:?}");
    // By a fade, from 0.5 to a quarter of the sound.
    assert!(heard[1] < 0.5);
    assert!(heard[1..].windows(2).all(|pair| pair[0] > pair[1]));
    assert_eq!(heard[FRAMES - 1], 0.25);
    // While the plug-in stalls there is nothing else, and then it is back.
    let dry = block(&mut own.chain, 1.0, 0.0, Duration::from_millis(1));
    assert!(all(0.25)(&dry));
    until(&mut own.chain, 1.0, all(0.5));
    let status = until_told(&own.keeper, |status| status.missed >= 2 && status.late >= 1);
    assert!(status.dry >= status.missed);
}

fn until_told(
    keeper: &Keeper,
    is_it: impl Fn(&astack_host::Status) -> bool,
) -> astack_host::Status {
    let start = Instant::now();
    loop {
        let status = keeper.status();
        if is_it(&status) {
            return status;
        }
        assert!(start.elapsed() < LONG, "{status:?}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn after_a_crash_a_hang_and_a_broken_sample_the_plug_in_comes_back() {
    let mut own = own(settings(0.5, 0), None);
    for broken in [CRASH, HANG, SPOIL] {
        until(&mut own.chain, 1.0, all(0.5));
        let before = own.keeper.status().process;
        event(&mut own.chain, broken, 1.0, 0.0, Duration::from_millis(50));
        // The dry sound, and none of the broken one.
        until(&mut own.chain, 1.0, all(1.0));
        until(&mut own.chain, 1.0, all(0.5));
        let status = until_told(&own.keeper, |status| status.process != before);
        assert!(status.process.is_some());
    }
}

/// A plug-in that announces a longer delay is started from the beginning, and is
/// not heard before its delay has filled.
#[test]
fn a_new_delay_is_followed() {
    let mut own = own(settings(0.5, 480), None);
    until(&mut own.chain, 1.0, all(0.5));
    event(&mut own.chain, LONGER, 1.0, 0.0, LONG);
    let start = Instant::now();
    while own.chain.latency() != 960 {
        let heard = block(&mut own.chain, 1.0, 0.0, LONG);
        let most = heard.iter().fold(0.0_f64, |most, sample| most.max(*sample));
        assert!(most <= LONGER, "{most}");
        assert!(heard.iter().all(|sample| *sample >= 0.5), "no gap");
        assert!(start.elapsed() < LONG);
    }
    for _ in 0..20 {
        let heard = block(&mut own.chain, 1.0, 0.0, LONG);
        assert!(heard.iter().all(|sample| *sample >= 0.5), "no gap");
    }
    until(&mut own.chain, 1.0, all(0.5));
}

#[test]
fn switched_off_the_dry_sound_is_heard_as_it_is_and_settings_are_read_and_turned() {
    let mut own = own(settings(0.5, 0), None);
    own.chain.stand_in_at(0.0);
    until(&mut own.chain, 1.0, all(0.5));
    own.keeper.set_on(false, 0);
    until(&mut own.chain, 1.0, all(1.0));
    own.keeper.set_on(true, 0);
    until(&mut own.chain, 1.0, all(0.5));
    // It is a mean, so the time without them has to pass first.
    let start = Instant::now();
    while !(own.keeper.gain()).is_some_and(|gain| (gain + 6.02).abs() < 0.01) {
        assert!(start.elapsed() < LONG, "{:?}", own.keeper.gain());
        block(&mut own.chain, 1.0, 0.0, LONG);
    }

    let knobs = own.keeper.knobs(0).expect("it says them");
    let knob = knobs.iter().find(|knob| knob.at == 0.5).expect("the gain");
    own.keeper.turn(0, knob.id, 0.25).expect("it is turned");
    until(&mut own.chain, 1.0, all(0.25));
}

/// A block no door is made for is not lost: it is the dry sound. Nobody has to
/// take every block either, and one that was never handed over is silence.
#[test]
fn blocks_of_other_lengths_and_steps_left_out_do_no_harm() {
    let mut own = own(settings(0.5, 0), None);
    let mut through = |frames: usize| {
        let sound = vec![1.0; frames];
        let mut heard = [vec![9.0; frames], vec![9.0; frames]];
        own.chain.hand([&sound, &sound], [&[], &[]]);
        let [left, right] = &mut heard;
        own.chain.take([left, right], Instant::now() + LONG);
        heard[0].clone()
    };
    for frames in [1, 100, FRAMES] {
        assert_eq!(through(frames), vec![0.5; frames]);
    }
    assert_eq!(through(3 * FRAMES).last(), Some(&1.0));
    assert_eq!(through(FRAMES).last(), Some(&0.5));
    assert!(through(0).is_empty());

    let sound = [0.5; FRAMES];
    own.chain.hand([&sound, &sound], [&[], &[]]);
    let heard = block(&mut own.chain, 1.0, 0.0, LONG);
    assert_eq!(heard, vec![0.5; FRAMES]);
    let mut heard = [[9.0; FRAMES]; 2];
    let [left, right] = &mut heard;
    own.chain.take([left, right], Instant::now() + LONG);
    assert_eq!(heard, [[0.0; FRAMES]; 2]);
}

/// The program that looks after a chain, in a process of its own.
struct Program {
    child: Child,
    /// As long as this is open it goes on.
    _stays: ChildStdin,
    _says: BufReader<ChildStdout>,
    door: Door,
}

impl Program {
    /// Starts the test `name`, which this is called from, once more.
    fn start(name: &str, file: &Path) -> Self {
        let mut child = Command::new(std::env::current_exe().expect("this program"))
            .args([name, "--exact", "--nocapture"])
            .env(KEEPER, file)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .expect("it starts");
        let mut says = BufReader::new(child.stdout.take().expect("it is a pipe"));
        let door = loop {
            let mut line = String::new();
            assert_ne!(says.read_line(&mut line).expect("it says something"), 0);
            if let Some((_, door)) = line.split_once("door: ") {
                break serde_json::from_str(door).expect("a door");
            }
        };
        Self {
            _stays: child.stdin.take().expect("it is a pipe"),
            _says: says,
            child,
            door,
        }
    }

    /// What that program does, when this is it.
    fn is_this() -> bool {
        let Some(file) = std::env::var_os(KEEPER) else {
            return false;
        };
        let state = Some(SavedState::new(settings(0.5, 0).to_state()));
        let plugins = [Plugin {
            file: file.into(),
            state,
        }];
        let (door, keeper) = Door::open(helper(), &plugins, &direct(None)).expect("it opens");
        let door = serde_json::to_string(&door).expect("it is text");
        println!("door: {door}");
        std::io::stdout().flush().expect("somebody listens");
        let _ = std::io::stdin().read_line(&mut String::new());
        drop(keeper);
        true
    }
}

/// Three chains, each of a program of its own, are handed their blocks first and
/// taken then. When such a program is gone its chain goes on dry, and soon
/// without waiting.
#[test]
fn chains_of_other_programs_compute_beside_each_other_and_end_alone() {
    if Program::is_this() {
        return;
    }
    let name = "chains_of_other_programs_compute_beside_each_other_and_end_alone";
    let folder = tempfile::tempdir().expect("a folder");
    let file = astack_testplug::install(folder.path()).expect("the test plug-in was built");
    let mut programs: Vec<Program> = (0..3).map(|_| Program::start(name, &file)).collect();
    let enter = |program: &Program| DirectChain::enter(&program.door).expect("nobody is in it");
    let mut chains: Vec<DirectChain> = programs.iter().map(enter).collect();

    // Each of them stalls for so long, and all together for no more.
    let mut sound = [1.0; FRAMES];
    sound[0] = stall(300);
    let begun = Instant::now();
    for chain in &mut chains {
        chain.hand([&sound, &[-1.0; FRAMES]], [&[], &[]]);
    }
    let mut heard = [[0.0; FRAMES]; 2];
    for chain in &mut chains {
        let [left, right] = &mut heard;
        chain.take([left, right], begun + LONG);
        assert_eq!(heard[1], [-0.5; FRAMES]);
    }
    let took = begun.elapsed();
    assert!(
        took < Duration::from_millis(800),
        "one after the other: {took:?}"
    );

    programs[0].child.kill().expect("it is killed");
    programs[0].child.wait().expect("it is gone");
    until(&mut chains[0], 1.0, all(1.0));
    // It takes some blocks without an answer until nobody waits any more.
    for _ in 0..8 {
        block(&mut chains[0], 1.0, 0.0, Duration::from_millis(5));
    }
    let begun = Instant::now();
    for _ in 0..50 {
        block(&mut chains[0], 1.0, 0.0, LONG);
    }
    assert!(begun.elapsed() < LONG, "nobody waits for the dead");
    until(&mut chains[1], 1.0, all(0.5));

    // The next door clears away what the killed one left behind, and nothing of
    // those that live.
    let file = |program: &Program| {
        let door = serde_json::to_value(&program.door).expect("it is text");
        PathBuf::from(door["file"].as_str().expect("a path"))
    };
    drop(chains.remove(0));
    let begun = Instant::now();
    while file(&programs[0]).exists() {
        assert!(begun.elapsed() < LONG, "it stays for ever");
        drop(own(settings(0.5, 0), None));
    }
    assert!(programs[1..].iter().all(|program| file(program).exists()));
    until(&mut chains[0], 1.0, all(0.5));
}

/// The highest priority among the threads of the program that is called `name`.
#[cfg(windows)]
#[allow(unsafe_code)]
fn highest_priority(name: &str) -> i32 {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32NextW, TH32CS_SNAPPROCESS,
        TH32CS_SNAPTHREAD, THREADENTRY32, Thread32Next,
    };
    let mut process = PROCESSENTRY32W {
        dwSize: size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    let mut thread = THREADENTRY32 {
        dwSize: size_of::<THREADENTRY32>() as u32,
        ..Default::default()
    };
    let (mut processes, mut highest) = (Vec::new(), 0);
    // SAFETY: both say their own size, and the handle is closed once.
    unsafe {
        let all = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS | TH32CS_SNAPTHREAD, 0)
            .expect("Windows tells what runs");
        while Process32NextW(all, &mut process).is_ok() {
            if String::from_utf16_lossy(&process.szExeFile).starts_with(name) {
                processes.push(process.th32ProcessID);
            }
        }
        while Thread32Next(all, &mut thread).is_ok() {
            if processes.contains(&thread.th32OwnerProcessID) {
                highest = highest.max(thread.tpBasePri);
            }
        }
        CloseHandle(all).expect("it was open");
    }
    highest
}

/// Also where Windows' service for sound is switched off, which CI tries too.
#[cfg(windows)]
#[test]
fn the_plug_ins_are_computed_before_all_ordinary_threads() {
    computed_before_others("before-others.exe", Room::default());
}

/// They have to be done within the block, whatever class their process has.
#[cfg(windows)]
#[test]
fn the_plug_ins_are_computed_before_them_from_a_lower_class_too() {
    let room = Room::new(None, Some(astack_host::Priority::BelowNormal)).expect("it can be");
    computed_before_others("from-below.exe", room);
}

#[cfg(windows)]
fn computed_before_others(name: &str, room: Room) {
    let folder = tempfile::tempdir().expect("a folder");
    let helper = folder.path().join(name);
    std::fs::copy(self::helper(), &helper).expect("there is room");
    let plugins = [plugin(folder.path(), settings(0.5, 0))];
    let direct = Direct {
        room,
        ..direct(None)
    };
    let (_door, keeper) = Door::open(&helper, &plugins, &direct).expect("it opens");
    let start = Instant::now();
    while highest_priority(name) < 15 {
        let highest = highest_priority(name);
        assert!(start.elapsed() < LONG, "the highest is {highest}");
        std::thread::sleep(Duration::from_millis(50));
    }
    drop(keeper);
    // It ends, so that its file can be deleted.
    while highest_priority(name) > 0 {
        assert!(start.elapsed() < 2 * LONG, "it is still there");
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Two plug-ins, of which one can be taken out while the other one stays.
#[test]
fn one_plug_in_is_switched_while_the_others_play_on() {
    let folder = tempfile::tempdir().expect("a folder");
    let first = plugin(folder.path(), settings(0.5, 200));
    let second = Plugin {
        state: Some(SavedState::new(settings(0.25, 40).to_state())),
        ..first.clone()
    };
    let file = first.file.clone();
    let plugins = [first, second];
    let open = |off: Vec<usize>| {
        let direct = Direct {
            off,
            ..direct(None)
        };
        Door::open(helper(), &plugins, &direct)
    };
    let error = open(vec![1, 2]).map(|_| ()).expect_err("there are two");
    assert!(error.to_string().contains("none at 2"), "{error}");

    let (door, keeper) = open(vec![1]).expect("it opens");
    let mut chain = DirectChain::enter(&door).expect("nobody is in it");
    // The one that is off delays the sound as well, and was never heard.
    assert_eq!(chain.latency(), 240);
    let mut heard = Vec::new();
    for _ in 0..20 {
        heard.extend(block(&mut chain, 1.0, 0.0, LONG));
    }
    assert!(heard[240..].iter().all(|sample| *sample == 0.5));

    keeper.set_plugin_on(1, true).expect("it is there");
    let heard = until(&mut chain, 1.0, |heard| heard[FRAMES - 1] < 0.5);
    assert!(heard[FRAMES - 1] > 0.3, "it comes in without a step");
    until(&mut chain, 1.0, all(0.125));
    keeper.set_plugin_on(0, false).expect("it is there");
    until(&mut chain, 1.0, all(0.25));
    assert_eq!(chain.latency(), 240);
    assert!(keeper.set_plugin_on(2, false).is_err());

    // It works on while it is off, so it can still take the others with it. The
    // process after that one has the same one off.
    event(&mut chain, CRASH, 1.0, 0.0, Duration::from_millis(50));
    until(&mut chain, 1.0, all(1.0));
    until(&mut chain, 1.0, |heard| {
        assert!(heard[FRAMES - 1] >= 0.25, "both were heard");
        all(0.25)(heard)
    });

    // While there is none it is taken all the same.
    let away = file.with_extension("away");
    std::fs::rename(&file, &away).expect("renamed");
    event(&mut chain, CRASH, 1.0, 0.0, Duration::from_millis(50));
    until(&mut chain, 1.0, all(1.0));
    until_told(&keeper, |status| status.process.is_none());
    keeper.set_plugin_on(0, true).expect("the next one has it");
    keeper.set_plugin_on(1, false).expect("the next one has it");
    std::fs::rename(&away, &file).expect("renamed back");
    until(&mut chain, 1.0, all(0.5));
}

/// It is the plug-in that hangs that somebody wants out of the way.
#[test]
fn a_switch_does_not_make_a_hang_longer() {
    let mut own = own(settings(0.5, 0), None);
    until(&mut own.chain, 1.0, all(0.5));
    event(&mut own.chain, HANG, 1.0, 0.0, Duration::from_millis(50));
    let start = Instant::now();
    own.keeper.set_plugin_on(0, false).expect("it is taken");
    let failed = told(&own.keeper, |event| match event {
        Event::Failed { how, .. } => Some(how),
        _ => None,
    });
    let took = start.elapsed();
    assert!(took < Duration::from_secs(5), "{took:?}");
    assert_eq!(failed, Failure::Hung);
    until_told(&own.keeper, |status| status.process.is_some());
    own.keeper.set_plugin_on(0, true).expect("it is there");
    until(&mut own.chain, 1.0, all(0.5));
}

/// What a keeper tells next that `wanted` takes.
fn told<T>(keeper: &Keeper, wanted: impl Fn(Event) -> Option<T>) -> T {
    let start = Instant::now();
    loop {
        if let Some(told) = keeper.events().find_map(&wanted) {
            return told;
        }
        assert!(start.elapsed() < LONG, "{:?}", keeper.status());
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn not_started(event: Event) -> Option<(Option<String>, String)> {
    match event {
        Event::Failed {
            how: Failure::NotStarted,
            plugin,
            reason,
            ..
        } => Some((plugin, reason)),
        _ => None,
    }
}

/// On a morning when one of them cannot be loaded, the mixer plays all the same.
#[test]
fn a_door_is_there_before_its_plug_ins_and_they_come_when_they_can() {
    let folder = tempfile::tempdir().expect("a folder");
    let first = plugin(folder.path(), settings(0.5, 200));
    let second = Plugin {
        state: Some(SavedState::new(settings(0.25, 40).to_state())),
        ..first.clone()
    };
    let file = first.file.clone();
    let away = file.with_extension("away");
    std::fs::rename(&file, &away).expect("renamed");
    let (door, keeper) =
        Door::open_at_once(helper(), &[first, second], &direct(None)).expect("it is there");
    let mut chain = DirectChain::enter(&door).expect("nobody is in it");
    chain.stand_in_at(0.75);
    // Nothing else is heard from the first block on, and nobody waits for it.
    let start = Instant::now();
    for _ in 0..50 {
        assert!(all(0.75)(&block(&mut chain, 1.0, 0.0, LONG)));
    }
    assert!(start.elapsed() < LONG, "it waited");

    let (who, reason) = told(&keeper, not_started);
    assert_eq!(
        who.as_deref(),
        file.file_stem().and_then(|name| name.to_str())
    );
    assert!(reason.contains("does not exist"), "{reason}");
    let status = until_told(&keeper, |status| status.dry >= 50);
    assert_eq!((status.process, status.quanta, status.done), (None, 50, 0));
    assert!(keeper.names().is_empty());
    assert!(matches!(keeper.knobs(0), Err(HostError::Down)));
    assert!(matches!(keeper.save(), Err(HostError::Down)));
    assert!(matches!(keeper.has_window(), Err(HostError::Down)));
    assert!(matches!(keeper.close_window(0), Err(HostError::Down)));
    assert!(matches!(keeper.open_window(0), Err(HostError::Down)));
    assert!(matches!(keeper.words(0, 0, 0.0), Err(HostError::Down)));
    assert!(keeper.set_plugin_on(2, false).is_err());
    for on in [false, true, false] {
        keeper.set_plugin_on(1, on).expect("it is kept");
    }
    keeper.set_plugin_on(0, false).expect("it is kept");
    keeper.set_plugin_on(0, true).expect("it is kept");

    std::fs::rename(&away, &file).expect("renamed back");
    until(&mut chain, 1.0, |heard| {
        // The first one alone, by a fade: no gap, and never the second.
        let is_between = |sample: &f64| (0.5..=0.75).contains(sample);
        assert!(heard.iter().all(is_between), "{heard:?}");
        all(0.5)(heard)
    });
    assert_eq!(chain.latency(), 240);
    assert_eq!(keeper.names().len(), 2);
    let process = until_told(&keeper, |status| status.process.is_some()).process;
    let started = told(&keeper, |event| match event {
        Event::Started { process, latency } => Some((process, latency)),
        _ => None,
    });
    assert_eq!(started, (process.expect("it runs"), 240));
}

#[test]
fn what_is_set_before_the_plug_ins_come_is_what_they_begin_with() {
    let folder = tempfile::tempdir().expect("a folder");
    let plugins = [plugin(folder.path(), settings(0.5, 0))];
    let (door, keeper) =
        Door::open_at_once(helper(), &plugins, &direct(None)).expect("it is there");
    // Nobody knows its settings yet.
    for (which, at) in [("Gain", 0.75), ("Muted", 1.0), ("Gain", 0.25)] {
        keeper.set(0, which, at).expect("it is taken");
    }
    keeper
        .set(1, "Gain", 1.0)
        .expect_err("there is one plug-in");
    let mut chain = DirectChain::enter(&door).expect("nobody is in it");
    until(&mut chain, 1.0, |heard| {
        // Never as it was saved: the sound fades from 1 to that.
        heard.last() == Some(&0.25)
    });
    let (plugin, setting, reason) = told(&keeper, |event| match event {
        Event::NotSet {
            plugin,
            setting,
            reason,
            ..
        } => Some((plugin, setting, reason)),
        _ => None,
    });
    assert_eq!(
        plugin.as_deref(),
        keeper.names().first().map(String::as_str)
    );
    assert_eq!(setting, "Muted");
    assert!(reason.contains("has no setting Muted"), "{reason}");
    keeper.set(0, "Muted", 1.0).expect_err("it is known by now");
    keeper.set(0, "Gain", 0.5).expect("it has it");
    until(&mut chain, 1.0, all(0.5));
}

#[test]
fn switched_off_as_a_whole_it_stays_so_when_the_plug_ins_come() {
    let folder = tempfile::tempdir().expect("a folder");
    let plugins = [plugin(folder.path(), settings(0.5, 0))];
    let (door, keeper) =
        Door::open_at_once(helper(), &plugins, &direct(None)).expect("it is there");
    keeper.set_on(false, 0);
    let mut chain = DirectChain::enter(&door).expect("nobody is in it");
    let start = Instant::now();
    while keeper.status().process.is_none() {
        assert!(all(1.0)(&block(&mut chain, 1.0, 0.0, LONG)));
        assert!(start.elapsed() < LONG);
    }
    for _ in 0..50 {
        assert!(all(1.0)(&block(&mut chain, 1.0, 0.0, LONG)));
    }
    keeper.set_on(true, 0);
    until(&mut chain, 1.0, all(0.5));
    // From now on it is looked after as any other.
    event(&mut chain, CRASH, 1.0, 0.0, Duration::from_millis(50));
    until(&mut chain, 1.0, all(1.0));
    until(&mut chain, 1.0, all(0.5));
}

#[test]
fn another_plug_in_in_the_file_is_not_let_in() {
    let folder = tempfile::tempdir().expect("a folder");
    let plugins = [plugin(folder.path(), settings(0.5, 0))];
    let (_, keeper) = Door::open(helper(), &plugins, &direct(None)).expect("it opens");
    let (name, _) = keeper.names()[0].rsplit_once(' ').expect("and its version");
    let named = |name: &str| Direct {
        names: vec![name.into()],
        ..direct(None)
    };
    Door::open(helper(), &plugins, &named(name)).expect("it is the one");

    let error = Door::open(helper(), &plugins, &named("Another")).map(|_| ());
    let error = error.expect_err("it is another one");
    assert!(
        matches!(&error, HostError::OtherPlugin { is, expected, .. } if is == name && expected == "Another"),
        "{error}"
    );
    let opened = Door::open_at_once(helper(), &plugins, &named("Another"));
    let (_door, keeper) = opened.expect("the door is there");
    let (who, reason) = told(&keeper, not_started);
    assert_eq!(who.as_deref(), Some("Another"));
    assert_eq!(reason, error.to_string());
    // Two more at once, and then it leaves the computer alone for a while.
    let wait = told(&keeper, |event| match event {
        Event::Failed { again_in, .. } if !again_in.is_zero() => Some(again_in),
        _ => None,
    });
    assert_eq!(wait, Duration::from_secs(10));
    std::thread::sleep(Duration::from_secs(2));
    assert_eq!(keeper.events().filter_map(not_started).count(), 0);
}

/// A plug-in that cannot be used is a failure of that try, and what nobody can
/// mend by waiting is said at once.
#[test]
fn a_mistake_is_told_at_once_and_what_a_plug_in_lacks_by_its_keeper() {
    let folder = tempfile::tempdir().expect("a folder");
    let plugins = [plugin(folder.path(), settings(0.5, RATE + 1))];
    let open = |direct: &Direct| Door::open_at_once(helper(), &plugins, direct);
    let good = || direct(None);
    for wrong in [
        Direct {
            frames: 0,
            ..good()
        },
        Direct { rate: 0, ..good() },
        Direct {
            key: Some(1),
            ..good()
        },
        Direct {
            off: vec![0, 1],
            ..good()
        },
        Direct {
            names: vec![String::new(); 2],
            ..good()
        },
    ] {
        assert!(open(&wrong).is_err(), "{wrong:?}");
    }
    assert!(Door::open_at_once(helper(), &[], &good()).is_err());
    let (_door, keeper) = open(&good()).expect("the door is there");
    let (who, reason) = told(&keeper, not_started);
    assert_eq!(who, None);
    assert!(reason.contains("96001 frames"), "{reason}");

    let keyed = Direct {
        key: Some(0),
        ..good()
    };
    let (_door, keeper) = open(&keyed).expect("the door is there");
    let (who, reason) = told(&keeper, not_started);
    assert!(who.is_some());
    assert!(reason.contains("no second input"), "{reason}");
}

/// Nobody waits at the end of a program for a plug-in that still loads.
#[test]
fn a_plug_in_that_never_loads_does_not_keep_its_keeper() {
    let folder = tempfile::tempdir().expect("a folder");
    let plugins = [plugin(folder.path(), settings(0.5, 0))];
    let silent = folder.path().join("silent");
    std::fs::write(&silent, "").expect("it is a file");
    let direct = Direct {
        variables: vec![(astack_testplug::SILENT.into(), silent.into())],
        ..direct(None)
    };
    let (_door, keeper) = Door::open_at_once(helper(), &plugins, &direct).expect("it is there");
    // It is in the middle of it then.
    std::thread::sleep(Duration::from_secs(2));
    assert!(keeper.events().next().is_none());
    // Nobody waits for it meanwhile either.
    let start = Instant::now();
    for on in [false, true] {
        keeper.set_plugin_on(0, on).expect("it is kept");
        assert!(matches!(keeper.save(), Err(HostError::Down)));
    }
    drop(keeper);
    let took = start.elapsed();
    assert!(took < Duration::from_secs(2), "{took:?}");
}

/// The same while it is still looked for what is in the file.
#[cfg(unix)]
#[test]
fn a_file_that_never_says_what_is_in_it_does_not_keep_its_keeper() {
    use std::os::unix::fs::PermissionsExt as _;

    let folder = tempfile::tempdir().expect("a folder");
    let plugins = [plugin(folder.path(), settings(0.5, 0))];
    let helper = folder.path().join("sleeps");
    std::fs::write(&helper, "#!/bin/sh\nexec sleep 20\n").expect("written");
    std::fs::set_permissions(&helper, std::fs::Permissions::from_mode(0o700)).expect("it runs");
    let opened = Door::open_at_once(&helper, &plugins, &direct(None));
    let (_door, keeper) = opened.expect("it is there");
    std::thread::sleep(Duration::from_secs(1));
    assert!(keeper.events().next().is_none());
    let start = Instant::now();
    drop(keeper);
    let took = start.elapsed();
    assert!(took < Duration::from_secs(2), "{took:?}");
}

/// A start may take as long as a plug-in likes, and a mixer's key is pressed then.
#[test]
fn a_switch_does_not_wait_for_a_start_and_holds_after_it() {
    let folder = tempfile::tempdir().expect("a folder");
    let plugins = [plugin(folder.path(), settings(0.5, 0))];
    let silent = folder.path().join("silent");
    let direct = Direct {
        variables: vec![(astack_testplug::SILENT.into(), (&silent).into())],
        ..direct(None)
    };
    for is_first in [false, true] {
        let opened = if is_first {
            std::fs::write(&silent, "").expect("it is a file");
            Door::open_at_once(helper(), &plugins, &direct)
        } else {
            Door::open(helper(), &plugins, &direct)
        };
        let (door, keeper) = opened.expect("it opens");
        let mut chain = DirectChain::enter(&door).expect("nobody is in it");
        if !is_first {
            until(&mut chain, 1.0, all(0.5));
            std::fs::write(&silent, "").expect("it is a file");
            event(&mut chain, CRASH, 1.0, 0.0, Duration::from_millis(50));
            until(&mut chain, 1.0, all(1.0));
        }
        // It is in the middle of the start then.
        std::thread::sleep(Duration::from_secs(1));
        let start = Instant::now();
        keeper.set_plugin_on(0, false).expect("it is kept");
        let took = start.elapsed();
        assert!(took < Duration::from_millis(500), "{took:?}");
        std::fs::remove_file(&silent).expect("it was there");
        until_told(&keeper, |status| status.process.is_some());
        // Off for good once the fade is over.
        for _ in 0..50 {
            block(&mut chain, 1.0, 0.0, LONG);
        }
        for _ in 0..50 {
            assert!(all(1.0)(&block(&mut chain, 1.0, 0.0, LONG)));
        }
        keeper.set_plugin_on(0, true).expect("it is there");
        until(&mut chain, 1.0, all(0.5));
    }
}

/// A display in memory, for the windows of plug-ins on Linux. Windows has its
/// own.
struct Display {
    #[cfg(not(windows))]
    server: Child,
    variables: Vec<(std::ffi::OsString, std::ffi::OsString)>,
}

impl Display {
    #[cfg(windows)]
    fn new() -> Self {
        let variables = vec![(astack_testplug::WINDOW.into(), "1".into())];
        Self { variables }
    }

    #[cfg(not(windows))]
    fn new() -> Self {
        let mut server = Command::new("Xvfb")
            .args(["-displayfd", "1", "-screen", "0", "800x600x24"])
            .args(["-nolisten", "tcp"])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap_or_else(|error| panic!("Xvfb, of the package xvfb: {error}"));
        let mut number = String::new();
        let said = server.stdout.take().expect("it is piped");
        (BufReader::new(said).read_line(&mut number)).expect("it says its number");
        let variables = vec![("DISPLAY".into(), format!(":{}", number.trim()).into())];
        Self { server, variables }
    }
}

#[cfg(not(windows))]
impl Drop for Display {
    fn drop(&mut self) {
        let _ = self.server.kill();
        let _ = self.server.wait();
    }
}

/// A chain of two, with a file: as long as it is there, a plug-in whose window
/// is asked for does not come back.
struct Opens {
    chain: DirectChain,
    keeper: Keeper,
    opening: PathBuf,
    _display: Display,
    _folder: tempfile::TempDir,
}

fn opens() -> Opens {
    let display = Display::new();
    let folder = tempfile::tempdir().expect("a folder");
    let first = plugin(folder.path(), settings(0.5, 0));
    let second = Plugin {
        state: Some(SavedState::new(settings(0.25, 0).to_state())),
        ..first.clone()
    };
    let opening = folder.path().join("opening");
    std::fs::write(&opening, "").expect("it is a file");
    let mut direct = direct(None);
    direct.variables.clone_from(&display.variables);
    let told = (astack_testplug::OPENING.into(), (&opening).into());
    direct.variables.push(told);
    let (door, keeper) = Door::open(helper(), &[first, second], &direct).expect("it opens");
    let mut chain = DirectChain::enter(&door).expect("nobody is in it");
    chain.stand_in_at(0.75);
    until(&mut chain, 1.0, all(0.125));
    Opens {
        chain,
        keeper,
        opening,
        _display: display,
        _folder: folder,
    }
}

/// The engineer opens the equaliser of a microphone, and it hangs just then.
#[test]
fn a_chain_is_looked_after_while_a_window_opens() {
    let mut own = opens();
    std::thread::scope(|scope| {
        let opened = scope.spawn(|| own.keeper.open_window(0).map(|_| ()));
        std::thread::sleep(Duration::from_millis(300));
        let start = Instant::now();
        event(&mut own.chain, HANG, 1.0, 0.0, Duration::from_millis(5));
        let how = told(&own.keeper, |event| match event {
            Event::Failed { how, .. } => Some(how),
            _ => None,
        });
        let took = start.elapsed();
        // For the next process, and for this one's opening if nobody ended it.
        std::fs::remove_file(&own.opening).expect("it was there");
        assert_eq!(how, Failure::Hung);
        assert!(took < Duration::from_secs(4), "{took:?}");
        let opened = opened.join().expect("it comes back");
        assert!(matches!(opened, Err(HostError::Down)), "{opened:?}");
        until(&mut own.chain, 1.0, all(0.125));
    });
}

/// Somebody mutes a microphone just then.
#[test]
fn nobody_who_sets_something_waits_for_a_window_that_opens() {
    let mut own = opens();
    std::thread::scope(|scope| {
        let opened = scope.spawn(|| own.keeper.open_window(0).map(|_| ()));
        std::thread::sleep(Duration::from_millis(300));
        let start = Instant::now();
        for gain in [0.75, 1.0] {
            own.keeper.set(0, "Gain", gain).expect("it has it");
        }
        let took = start.elapsed();
        assert!(took < Duration::from_millis(100), "{took:?}");
        for _ in 0..50 {
            let heard = block(&mut own.chain, 1.0, 0.0, LONG);
            assert!(all(0.125)(&heard), "{heard:?}");
        }
        std::fs::remove_file(&own.opening).expect("it was there");
        let opened = opened.join().expect("it comes back");
        // It has none on Linux, and says so late.
        let is_lost = matches!(opened, Err(HostError::Down | HostError::Busy));
        assert!(!is_lost, "{opened:?}");
        // The newest of them.
        until(&mut own.chain, 1.0, all(0.25));
    });
}

#[test]
fn a_plug_in_is_switched_while_a_window_opens() {
    let mut own = opens();
    std::thread::scope(|scope| {
        let opened = scope.spawn(|| own.keeper.open_window(0).map(|_| ()));
        std::thread::sleep(Duration::from_millis(300));
        // Further ones too, and the last one holds.
        for on in [false, true, false] {
            let start = Instant::now();
            own.keeper.set_plugin_on(1, on).expect("it is there");
            until(&mut own.chain, 1.0, all(if on { 0.125 } else { 0.5 }));
            let took = start.elapsed();
            if took > Duration::from_secs(2) {
                std::fs::remove_file(&own.opening).expect("it was there");
                panic!("it waited for the window: {took:?}");
            }
        }
        // What can wait is answered after it.
        let saved = scope.spawn(|| own.keeper.save().map(|states| states.len()));
        std::thread::sleep(Duration::from_millis(100));
        assert!(!opened.is_finished() && !saved.is_finished());
        std::fs::remove_file(&own.opening).expect("it was there");
        let opened = opened.join().expect("it comes back");
        assert_eq!(opened.is_ok(), cfg!(windows), "{opened:?}");
        assert!(matches!(saved.join().expect("it comes back"), Ok(2)));
        // Nothing is done twice: it is off all the time.
        for _ in 0..50 {
            assert!(all(0.5)(&block(&mut own.chain, 1.0, 0.0, LONG)));
        }
        own.keeper.set_plugin_on(1, true).expect("it is there");
        until(&mut own.chain, 1.0, all(0.125));
    });
    assert!(
        own.keeper
            .events()
            .all(|event| !matches!(event, Event::Failed { .. }))
    );
}

/// Whoever opens it holds the keeper, and the mixer is told to end.
#[test]
fn a_keeper_is_ended_while_a_window_opens() {
    let own = opens();
    let start = std::thread::scope(|scope| {
        let opened = scope.spawn(|| own.keeper.open_window(0).map(|_| ()));
        std::thread::sleep(Duration::from_millis(300));
        let start = Instant::now();
        own.keeper.end();
        let opened = opened.join().expect("it comes back");
        assert!(matches!(opened, Err(HostError::Down)), "{opened:?}");
        assert!(matches!(own.keeper.save(), Err(HostError::Down)));
        start
    });
    drop(own.keeper);
    let took = start.elapsed();
    assert!(took < Duration::from_secs(2), "{took:?}");
}

/// The engineer hears the microphone all the time, and is told what does not go.
#[test]
fn a_window_that_never_comes_leaves_the_plug_ins_playing() {
    let mut own = opens();
    let (keeper, chain) = (&own.keeper, &mut own.chain);
    let process = keeper.status().process;
    std::thread::scope(|scope| {
        let opened = scope.spawn(|| {
            let start = Instant::now();
            (keeper.open_window(1).map(|_| ()), start.elapsed())
        });
        // What waits for it does not wait longer.
        std::thread::sleep(Duration::from_millis(300));
        let saved = scope.spawn(|| keeper.save().map(|_| ()));
        while !opened.is_finished() {
            let heard = block(chain, 1.0, 0.0, LONG);
            assert!(all(0.125)(&heard), "{:?}", &heard[..4]);
            std::thread::sleep(Duration::from_millis(1));
        }
        let (opened, took) = opened.join().expect("it comes back");
        assert!(matches!(opened, Err(HostError::Busy)), "{opened:?}");
        assert!((10..14).contains(&took.as_secs()), "{took:?}");
        let saved = saved.join().expect("it comes back");
        assert!(matches!(saved, Err(HostError::Busy)), "{saved:?}");
    });
    // Each question is answered at once from now on, and none of them harms.
    let start = Instant::now();
    assert!(matches!(keeper.save(), Err(HostError::Busy)));
    assert!(matches!(keeper.has_window(), Err(HostError::Busy)));
    assert!(matches!(keeper.open_window(0), Err(HostError::Busy)));
    assert!(matches!(keeper.knobs(0), Err(HostError::Busy)));
    assert!(matches!(keeper.words(0, 0, 0.5), Err(HostError::Busy)));
    assert!(matches!(keeper.turn(0, 0, 0.5), Err(HostError::Busy)));
    keeper.close_window(1).expect("there is none");
    let took = start.elapsed();
    assert!(took < Duration::from_secs(1), "{took:?}");
    // A switch does not need the one who is busy.
    keeper.set_plugin_on(1, false).expect("it is there");
    until(chain, 1.0, all(0.5));
    keeper.set_plugin_on(1, true).expect("it is there");
    until(chain, 1.0, all(0.125));

    std::fs::remove_file(&own.opening).expect("it was there");
    until_free(keeper, |keeper| keeper.save().map(|states| states.len()), 2);
    // Nobody waits for the window any more, so it is not left open.
    until_free(keeper, Keeper::has_window, false);
    assert!(all(0.125)(&block(chain, 1.0, 0.0, LONG)));
    assert_eq!(keeper.status().process, process);
    let events: Vec<_> = keeper.events().collect();
    let failed = |event: &Event| matches!(event, Event::Failed { .. });
    assert!(!events.iter().any(failed), "{events:?}");
}

/// Asks until there is an answer, which is to be `wanted`.
fn until_free<T: PartialEq + std::fmt::Debug>(
    keeper: &Keeper,
    ask: impl Fn(&Keeper) -> Result<T, HostError>,
    wanted: T,
) {
    let start = Instant::now();
    loop {
        match ask(keeper) {
            Ok(answer) => return assert_eq!(answer, wanted),
            Err(HostError::Busy) if start.elapsed() < LONG => {
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(error) => panic!("after {:?}: {error}", start.elapsed()),
        }
    }
}

fn gain(keeper: &Keeper, slot: usize) -> Knob {
    let knobs = keeper.knobs(slot).expect("it says its settings");
    let gain = knobs.into_iter().find(|knob| knob.title == "Gain");
    gain.expect("it has one")
}

#[test]
fn a_value_is_not_lost_to_a_hand_before_it() {
    let own = opens();
    let (id, keeper) = (gain(&own.keeper, 0).id, &own.keeper);
    std::thread::scope(|scope| {
        scope.spawn(|| keeper.open_window(0).map(|_| ()));
        std::thread::sleep(Duration::from_millis(300));
        // This one waits for the window.
        let turned = scope.spawn(|| keeper.turn(0, id, 1.0));
        std::thread::sleep(Duration::from_millis(300));
        keeper.set(0, "Gain", 0.25).expect("it has it");
        std::fs::remove_file(&own.opening).expect("it was there");
        assert_eq!(turned.join().expect("it comes back"), Ok(()));
    });
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(gain(keeper, 0).at, 0.25);
}

/// Two plug-ins that do not come back from a change of a setting as long as the
/// file is there.
fn turns() -> (Keeper, std::path::PathBuf, tempfile::TempDir) {
    let folder = tempfile::tempdir().expect("a folder");
    let plugin = plugin(folder.path(), settings(0.5, 0));
    let turning = folder.path().join("turning");
    let mut direct = direct(None);
    let told = (astack_testplug::TURNING.into(), (&turning).into());
    direct.variables.push(told);
    let plugins = [plugin.clone(), plugin];
    let (_door, keeper) = Door::open(helper(), &plugins, &direct).expect("it opens");
    (keeper, turning, folder)
}

fn until_gain(keeper: &Keeper, slot: usize, at: f64) {
    let start = Instant::now();
    loop {
        match keeper.knobs(slot) {
            Ok(_) if gain(keeper, slot).at == at => return,
            Ok(_) | Err(HostError::Busy) => {}
            Err(error) => panic!("{error}"),
        }
        assert!(start.elapsed() < LONG, "it never had it");
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn a_value_is_not_lost_behind_one_that_takes_long() {
    let (keeper, turning, _folder) = turns();
    std::fs::write(&turning, "").expect("it is a file");
    for slot in 0..2 {
        keeper.set(slot, "Gain", 1.0).expect("it has it");
    }
    // Longer than anybody waits for the first answer, and for that again before
    // the second question.
    std::thread::sleep(Duration::from_secs(22));
    std::fs::remove_file(&turning).expect("it was there");
    for slot in 0..2 {
        until_gain(&keeper, slot, 1.0);
    }
}

#[test]
fn a_hand_that_nobody_knows_the_end_of_leaves_what_is_held() {
    let (keeper, turning, _folder) = turns();
    let id = gain(&keeper, 0).id;
    keeper.set(0, "Gain", 1.0).expect("it has it");
    until_gain(&keeper, 0, 1.0);
    std::fs::write(&turning, "").expect("it is a file");
    assert_eq!(keeper.turn(0, id, 0.25), Err(HostError::Busy));
    std::fs::remove_file(&turning).expect("it was there");
    std::thread::sleep(Duration::from_millis(500));
    until_gain(&keeper, 0, 1.0);
}
