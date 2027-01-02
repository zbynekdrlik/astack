//! A process that is killed and does not end, as under Windows one whose plug-in
//! still has a window with graphics: for seconds it has no exit status and makes
//! no sound, and everything it had open stays open. On Linux somebody who traces
//! a process can keep it so, at the very end of it.
//!
//! Who traces a process hears of it in the place of its parent, and has to be one
//! of those it descends from. So each of these tests runs once more in a process
//! of its own, and the one that started it does the tracing.

use std::io::{Read as _, Write as _};
use std::os::unix::net::{UnixListener, UnixStream};

use super::racks::{KNOCK, my_rack, processes, script, signal, until};
use super::*;

/// Where the one who traces listens.
const TRACER: &str = "ASTACK_HOST_TRACER";

/// Runs `test`, the one called `name`, below a process that traces for it.
fn traced(name: &str, test: fn()) {
    if std::env::var_os(TRACER).is_some() {
        return test();
    }
    let _alone = ALONE.lock().unwrap_or_else(PoisonError::into_inner);
    let folder = tempfile::tempdir().expect("a folder");
    let place = folder.path().join("tracer");
    let listener = UnixListener::bind(&place).expect("it listens");
    // They end with this program at the latest, and let go of everything then.
    std::thread::spawn(move || {
        for asks in listener.incoming() {
            // Only the thread that traces a process may say anything to it.
            std::thread::spawn(move || keep(asks.expect("somebody asks")));
        }
    });
    let status = std::process::Command::new(std::env::current_exe().expect("this program"))
        .args([&format!("dying::{name}"), "--exact", "--nocapture"])
        .env(TRACER, &place)
        .status();
    assert!(status.expect("it runs").success(), "see above");
}

/// A process that does not end before this is dropped, whoever kills it.
struct Kept {
    process: u32,
    _tracer: UnixStream,
}

impl Kept {
    fn new(process: u32) -> Self {
        let place = std::env::var_os(TRACER).expect("somebody traces");
        let mut tracer = UnixStream::connect(place).expect("it listens");
        let said = tracer.write_all(&process.to_ne_bytes());
        said.expect("it listens");
        tracer.read_exact(&mut [0]).expect("the process is traced");
        Self {
            process,
            _tracer: tracer,
        }
    }

    fn is_there(&self) -> bool {
        processes().contains_key(&self.process)
    }
}

/// Keeps the process that `asks` names until the other side is dropped.
#[allow(unsafe_code)] // Linux' own functions.
fn keep(mut asks: UnixStream) {
    let mut process = [0; 4];
    asks.read_exact(&mut process).expect("it says which");
    let process = u32::from_ne_bytes(process);
    let id = libc::pid_t::try_from(process).expect("a process");
    let tell = |request, word: libc::c_int| {
        // SAFETY: none of these requests has Linux write to this process.
        unsafe { libc::ptrace(request, id, 0_usize, word as usize) }
    };
    let hear = |kinds| {
        // SAFETY: of this structure zeros are a value.
        let mut told: libc::siginfo_t = unsafe { std::mem::zeroed() };
        let kinds = kinds | libc::__WALL;
        // SAFETY: `told` is there until this returns.
        let waited = unsafe { libc::waitid(libc::P_PID, process, &mut told, kinds) };
        assert_eq!(waited, 0, "{}", std::io::Error::last_os_error());
        // SAFETY: that is what `waitid` fills in.
        unsafe { told.si_status() }
    };
    let seized = tell(libc::PTRACE_SEIZE, libc::PTRACE_O_TRACEEXIT);
    assert_eq!(seized, 0, "{}", std::io::Error::last_os_error());
    asks.write_all(&[1]).expect("somebody waits for it");
    loop {
        let status = hear(libc::WSTOPPED);
        match status >> 8 {
            0 => tell(libc::PTRACE_CONT, status),
            libc::PTRACE_EVENT_EXIT => break,
            _ => tell(libc::PTRACE_LISTEN, 0),
        };
    }
    let _ = asks.read(&mut [0]);
    tell(libc::PTRACE_CONT, 0);
    // Its parent hears of the end after this.
    hear(libc::WEXITED);
}

fn is_back(run: &mut Run, times: usize, how: Failure) {
    run.until_back(times);
    let Event::Failed { how: told, .. } = run.failures()[0] else {
        panic!("no failure")
    };
    assert_eq!(*told, how);
}

/// Whoever drops the keeper leaves nothing behind, also not what its parent has
/// not asked about.
fn leaves_nothing(mut run: Run, kept: Vec<Kept>) {
    let all: Vec<u32> = kept.iter().map(|kept| kept.process).collect();
    assert!(kept.iter().all(Kept::is_there), "nobody kept them");
    let lets_go = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(500));
        drop(kept);
    });
    drop(run.keeper.take());
    for process in all {
        let place = PathBuf::from(format!("/proc/{process}"));
        assert!(!place.exists(), "{process} is still there");
    }
    lets_go.join().expect("it let go");
}

/// Without that it was the real program that was kept.
fn did_not_start(run: &Run) {
    let Event::Failed { how, .. } = run.failures()[1] else {
        panic!("no failure")
    };
    assert_eq!(*how, Failure::NotStarted);
}

/// The child of these tests that is none of `known`.
fn another(known: &[u32]) -> u32 {
    let me = std::process::id();
    until("another process is there", || {
        let is_it = |(id, parent): &(u32, u32)| *parent == me && !known.contains(id);
        Some(processes().into_iter().find(is_it)?.0)
    })
}

#[test]
fn nobody_waits_for_a_process_that_takes_its_time_to_end() {
    traced(
        "nobody_waits_for_a_process_that_takes_its_time_to_end",
        || {
            let mut run = Run::open(&Home::Here, &[QUARTER]);
            run.until_plugins();
            let process = run.keeper().status().process.expect("it runs");
            let kept = Kept::new(process);
            signal(process, "-KILL");
            is_back(&mut run, 1, Failure::Hung);
            leaves_nothing(run, vec![kept]);
        },
    );
}

#[test]
fn nobody_waits_for_a_rack_that_takes_its_time_to_end() {
    traced("nobody_waits_for_a_rack_that_takes_its_time_to_end", || {
        let mut run = Run::open(&rack(), &[QUARTER]);
        run.until_plugins();
        let first = my_rack();
        let kept = Kept::new(first);
        signal(first, "-KILL");
        is_back(&mut run, 1, Failure::Hung);
        signal(another(&[first]), "-KILL");
        is_back(&mut run, 2, Failure::Hung);
        leaves_nothing(run, vec![kept]);
    });
}

/// The next process never says a word, and is kept when it is ended for that.
#[test]
fn nobody_waits_for_a_process_that_did_not_start() {
    traced("nobody_waits_for_a_process_that_did_not_start", || {
        use std::os::unix::fs::PermissionsExt as _;

        let folder = tempfile::tempdir().expect("a folder");
        let (mark, program) = (folder.path().join("mark"), folder.path().join("program"));
        let text = format!(
            "#!/bin/sh\n[ -e '{0}' ] && : > '{0}.seen' && exec sleep 100\nexec '{1}' \"$@\"\n",
            mark.display(),
            helper().display()
        );
        std::fs::write(&program, text).expect("written");
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o700))
            .expect("it runs");
        let mut run = Run::open_by(&program, &setting(&Home::Here), &[QUARTER]);
        run.until_plugins();
        let first = run.keeper().status().process.expect("it runs");
        std::fs::write(&mark, "").expect("it is a file");
        signal(first, "-KILL");
        let kept = Kept::new(another(&[first]));
        let seen = mark.with_extension("seen");
        until("it has looked", || seen.exists().then_some(()));
        std::fs::remove_file(&mark).expect("it was there");
        is_back(&mut run, 1, Failure::Crashed);
        did_not_start(&run);
        leaves_nothing(run, vec![kept]);
    });
}

/// The next rack is of another version, and is kept when it is ended for that.
#[test]
fn nobody_waits_for_a_rack_that_did_not_start() {
    traced("nobody_waits_for_a_rack_that_did_not_start", || {
        let folder = tempfile::tempdir().expect("a folder");
        let (mark, goes) = (folder.path().join("mark"), folder.path().join("goes"));
        let other = format!(
            "if [ -e \"$1\" ]; then : > \"$1.seen\"; until [ -e \"$2\" ]; do sleep 0.02; done; {KNOCK} \
         echo ${{ASTACK_RACK#* }} 0.0.1 >&3; exec sleep 100; fi; shift 2; exec \"$@\""
        );
        let home = script(&other, &[mark.as_os_str(), goes.as_os_str()]);
        let mut run = Run::open(&home, &[QUARTER]);
        run.until_plugins();
        let first = my_rack();
        std::fs::write(&mark, "").expect("it is a file");
        signal(first, "-KILL");
        let kept = Kept::new(another(&[first]));
        let seen = mark.with_extension("seen");
        until("it has looked", || seen.exists().then_some(()));
        std::fs::remove_file(&mark).expect("it was there");
        std::fs::write(&goes, "").expect("it is a file");
        is_back(&mut run, 1, Failure::Crashed);
        did_not_start(&run);
        leaves_nothing(run, vec![kept]);
    });
}

/// The next process does not take what the program holds, and is ended for that
/// by a call whose error nobody looks at.
#[test]
fn a_process_that_is_ended_while_it_gets_its_settings_is_missed_at_once() {
    traced(
        "a_process_that_is_ended_while_it_gets_its_settings_is_missed_at_once",
        || {
            let folder = tempfile::tempdir().expect("a folder");
            let turning = folder.path().join("turning");
            let setting = Setting {
                variables: vec![(astack_testplug::TURNING.into(), (&turning).into())],
                ..setting(&Home::Here)
            };
            let mut run = Run::open_as(&setting, &[QUARTER]);
            run.until_plugins();
            run.keeper()
                .set(0, "Gain", QUARTER.gain)
                .expect("it has it");
            let first = run.keeper().status().process.expect("it runs");
            run.until("it has it", |run| knob(run, "Gain").at == QUARTER.gain);
            std::fs::write(&turning, "").expect("it is a file");
            signal(first, "-KILL");
            let kept = Kept::new(another(&[first]));
            run.until("the next one failed", |run| run.failures().len() == 2);
            let Event::Failed { how, .. } = run.failures()[1] else {
                panic!("no failure")
            };
            assert_eq!(*how, Failure::Crashed);
            std::fs::remove_file(&turning).expect("it was there");
            is_back(&mut run, 2, Failure::Crashed);
            leaves_nothing(run, vec![kept]);
        },
    );
}
