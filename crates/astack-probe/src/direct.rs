//! `astack-probe direct`: chains that give a block back within its own time, as in
//! a mixer for a hall, but without a sound card. The clock hands out the blocks.

use std::error::Error;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use astack_host::{Direct, DirectChain, Door, Keeper, Plugin, Room};
use clap::Args;

use crate::live;

/// How far the blocks may fall behind the clock and still catch up.
const CATCH_UP: Duration = Duration::from_millis(100);
/// How long the keepers may take to have the last numbers.
const SETTLE: Duration = Duration::from_millis(100);

#[derive(Args)]
pub struct DirectArgs {
    /// The plug-ins as for the other commands, with a `+` between two chains
    #[arg(required = true)]
    plugins: Vec<String>,
    #[arg(long, default_value_t = 30, value_parser = clap::value_parser!(u32).range(1..))]
    seconds: u32,
    #[arg(long, default_value_t = 96_000, value_parser = clap::value_parser!(u32).range(1..))]
    rate: u32,
    /// Frames of a block
    #[arg(long, default_value_t = 128)]
    frames: usize,
    /// How much of a block's time the plug-ins have, in percent
    #[arg(long, default_value_t = 75, value_parser = clap::value_parser!(u32).range(1..=100))]
    within: u32,
    /// Give a plug-in the sound as its second input too: `1.0` is the first
    /// plug-in of the first chain
    #[arg(long, value_name = "CHAIN.PLUGIN", value_parser = key)]
    key: Vec<(usize, usize)>,
    /// The processors of a chain, as `8,9`: given once it is for all of them, else
    /// once for each chain in their order. On Windows
    #[arg(long, value_name = "NUMBERS", value_parser = processors)]
    processors: Vec<Room>,
    /// So many threads that compute without end beside it, as on a computer that
    /// has much to do
    #[arg(long, default_value_t = 0)]
    busy: usize,
    /// The clock goes so many times slower, so a block that takes longer than its
    /// own time is waited for too, and its time is among the numbers
    #[arg(long, default_value_t = 1, value_parser = clap::value_parser!(u32).range(1..))]
    slow: u32,
}

/// Chains are counted from 1 on, as they are printed, and plug-ins from 0 on, as
/// by the other commands.
fn key(text: &str) -> Result<(usize, usize), String> {
    let found = text.split_once('.').and_then(|(chain, plugin)| {
        let chain = chain.parse::<usize>().ok()?.checked_sub(1)?;
        Some((chain, plugin.parse().ok()?))
    });
    found.ok_or_else(|| "it is written as 1.0".into())
}

fn processors(text: &str) -> Result<Room, String> {
    let numbers: Result<Vec<u32>, _> = text.split(',').map(str::parse).collect();
    let numbers = numbers.map_err(|_| "they are written as 8,9")?;
    Room::new(Some(&numbers), None).map_err(|error| error.to_string())
}

pub fn run(args: &DirectArgs) -> Result<(), Box<dyn Error>> {
    let given = live::chains(&args.plugins)?;
    if let Some((chain, _)) = args.key.iter().find(|(chain, _)| *chain >= given.len()) {
        return Err(format!("there is no chain {}", chain + 1).into());
    }
    let rooms = args.processors.len();
    if rooms > 1 && rooms != given.len() {
        return Err(format!("{rooms} times processors for {} chains", given.len()).into());
    }
    let (mut chains, mut keepers) = (Vec::new(), Vec::new());
    for (place, plugins) in given.iter().enumerate() {
        let (chain, keeper) = open(args, place, plugins)?;
        let names = keeper.names().join(", ");
        println!("chain {}: {names}, {} frames", place + 1, chain.latency());
        chains.push(chain);
        keepers.push(keeper);
    }

    let is_over = AtomicBool::new(false);
    let mut took = std::thread::scope(|scope| {
        for _ in 0..args.busy {
            scope.spawn(|| {
                while !is_over.load(Ordering::Relaxed) {
                    std::hint::spin_loop();
                }
            });
        }
        let player = scope.spawn(|| play(args, chains));
        let took = player.join();
        is_over.store(true, Ordering::Relaxed);
        took.map_err(|_| "the sound thread ended")
    })?;
    std::thread::sleep(SETTLE);
    took.sort_unstable();
    print(args, &took, &keepers);
    Ok(())
}

fn open(
    args: &DirectArgs,
    place: usize,
    plugins: &[Plugin],
) -> Result<(DirectChain, Keeper), Box<dyn Error>> {
    let key = args.key.iter().find(|(chain, _)| *chain == place);
    let room = args.processors.get(place).or(args.processors.first());
    let direct = Direct {
        rate: args.rate,
        frames: args.frames,
        key: key.map(|(_, plugin)| *plugin),
        off: Vec::new(),
        names: Vec::new(),
        room: room.cloned().unwrap_or_default(),
        variables: Vec::new(),
    };
    let (door, keeper) = Door::open(&std::env::current_exe()?, plugins, &direct)?;
    Ok((DirectChain::enter(&door)?, keeper))
}

/// A block's own time.
fn length(args: &DirectArgs) -> Duration {
    Duration::from_secs_f64(args.frames as f64 / f64::from(args.rate))
}

/// As the thread of a sound card runs, and the plug-ins' own.
#[cfg(windows)]
#[allow(unsafe_code)]
fn go_before_others() {
    use windows::Win32::System::Threading::{
        AvSetMmThreadCharacteristicsW, GetCurrentThread, SetThreadPriority,
        THREAD_PRIORITY_TIME_CRITICAL,
    };
    let mut task = 0;
    // SAFETY: the name is a constant, and the number is written during the call.
    let gone = unsafe { AvSetMmThreadCharacteristicsW(windows::core::w!("Pro Audio"), &mut task) };
    if let Err(error) = gone {
        println!("without Windows' service for sound: {error}");
        // SAFETY: the handle of the calling thread is always valid.
        match unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_TIME_CRITICAL) } {
            Ok(()) => println!("the sound thread goes before others by itself, time critical"),
            Err(error) => println!("the sound thread runs like any other: {error}"),
        }
    }
}

/// Elsewhere it runs like any other, which the numbers show.
#[cfg(not(windows))]
fn go_before_others() {}

/// How long all chains took for each block, from the first one handed over to the
/// last one back.
fn play(args: &DirectArgs, mut chains: Vec<DirectChain>) -> Vec<Duration> {
    go_before_others();
    let sound = live::noise(args.rate);
    let length = length(args) * args.slow;
    let all = args.seconds as usize * args.rate as usize;
    let blocks = all.div_ceil(args.frames);
    let mut took = Vec::with_capacity(blocks);
    let mut frames = (0..sound[0].len()).cycle();
    let mut coming = [vec![0.0; args.frames], vec![0.0; args.frames]];
    let mut heard = coming.clone();
    let mut due = Instant::now();
    for _ in 0..blocks {
        for (frame, at) in (0..args.frames).zip(&mut frames) {
            coming[0][frame] = sound[0][at];
            coming[1][frame] = sound[1][at];
        }
        std::thread::sleep(due.saturating_duration_since(Instant::now()));
        let began = Instant::now();
        if began.duration_since(due) > CATCH_UP {
            due = began;
        }
        let block = [&coming[0][..], &coming[1][..]];
        for chain in &mut chains {
            chain.hand(block, block);
        }
        let until = began + length * args.within / 100;
        for chain in &mut chains {
            let [left, right] = &mut heard;
            chain.take([left, right], until);
        }
        took.push(began.elapsed());
        due += length;
    }
    took
}

fn print(args: &DirectArgs, took: &[Duration], keepers: &[Keeper]) {
    let micros = |time: Duration| time.as_secs_f64() * 1e6;
    let share = |share: f64| {
        let place = (took.len() as f64 * share) as usize;
        micros(took[place.min(took.len() - 1)])
    };
    if args.slow > 1 {
        println!("the clock goes {} times slower", args.slow);
    }
    println!(
        "{} blocks of {} frames, {:.0} us each, {} % of it for the plug-ins, {} busy threads",
        took.len(),
        args.frames,
        micros(length(args)),
        args.within,
        args.busy
    );
    println!(
        "there and back, all chains: half in {:.0} us, 99 % in {:.0}, 99.9 % in {:.0}, 99.99 % in {:.0}, the longest {:.0}",
        share(0.5),
        share(0.99),
        share(0.999),
        share(0.9999),
        share(1.0)
    );
    for (number, keeper) in (1..).zip(keepers) {
        let status = keeper.status();
        println!(
            "chain {number}: {} missed, {} heard without the plug-ins, they computed {:.0} us at most",
            status.missed,
            status.dry,
            micros(status.longest)
        );
    }
}

#[cfg(test)]
mod tests {
    use super::key;

    #[test]
    fn chains_count_from_one_on_and_plug_ins_from_zero_on() {
        assert_eq!(key("1.0"), Ok((0, 0)));
        assert_eq!(key("3.2"), Ok((2, 2)));
        for wrong in ["0.0", "1", "1.", "a.b", ""] {
            assert!(key(wrong).is_err(), "{wrong}");
        }
    }
}
