//! A process that is killed and does not end, as under Windows one whose plug-in
//! still has a window with graphics: for seconds it has no exit status and makes
//! no sound, and everything it had open stays open. On Linux somebody who traces
//! a process can keep it so, at the very end of it.

use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread::JoinHandle;

use super::racks::{KNOCK, my_rack, processes, script, signal, until};
use super::*;

/// A process that does not end before this is dropped, whoever kills it.
struct Kept {
    process: u32,
    lets_go: Option<Sender<()>>,
    thread: Option<JoinHandle<()>>,
}

impl Kept {
    fn new(process: u32) -> Self {
        let (ready, is_ready) = channel();
        let (lets_go, until) = channel();
        // Only the thread that traces a process may say anything to it.
        let thread = std::thread::spawn(move || keep(process, &ready, &until));
        is_ready.recv().expect("the process is traced");
        Self {
            process,
            lets_go: Some(lets_go),
            thread: Some(thread),
        }
    }

    fn is_there(&self) -> bool {
        processes().contains_key(&self.process)
    }
}

impl Drop for Kept {
    fn drop(&mut self) {
        drop(self.lets_go.take());
        let _ = self.thread.take().map(JoinHandle::join);
    }
}

#[allow(unsafe_code)] // Linux' own functions.
fn keep(process: u32, ready: &Sender<()>, until: &Receiver<()>) {
    let id = libc::pid_t::try_from(process).expect("a process");
    let tell = |request, word: libc::c_int| {
        // SAFETY: none of these requests has Linux write to this process.
        unsafe { libc::ptrace(request, id, 0_usize, word as usize) }
    };
    let seized = tell(libc::PTRACE_SEIZE, libc::PTRACE_O_TRACEEXIT);
    assert_eq!(seized, 0, "{}", std::io::Error::last_os_error());
    ready.send(()).expect("somebody waits for it");
    loop {
        // SAFETY: of this structure zeros are a value.
        let mut told: libc::siginfo_t = unsafe { std::mem::zeroed() };
        // Without `WEXITED`, or its parent would never hear how it ended.
        let kinds = libc::WSTOPPED | libc::__WALL;
        // SAFETY: `told` is there until this returns.
        let waited = unsafe { libc::waitid(libc::P_PID, process, &mut told, kinds) };
        assert_eq!(waited, 0, "{}", std::io::Error::last_os_error());
        // SAFETY: that is what `waitid` fills in.
        let status = unsafe { told.si_status() };
        match status >> 8 {
            0 => tell(libc::PTRACE_CONT, status),
            libc::PTRACE_EVENT_EXIT => break,
            _ => tell(libc::PTRACE_LISTEN, 0),
        };
    }
    // Comes back when the other side is dropped.
    let _ = until.recv();
    tell(libc::PTRACE_CONT, 0);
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
    let mut run = Run::open(&Home::Here, &[QUARTER]);
    run.until_plugins();
    let process = run.keeper().status().process.expect("it runs");
    let kept = Kept::new(process);
    signal(process, "-KILL");
    is_back(&mut run, 1, Failure::Hung);
    leaves_nothing(run, vec![kept]);
}

#[test]
fn nobody_waits_for_a_rack_that_takes_its_time_to_end() {
    let mut run = Run::open(&rack(), &[QUARTER]);
    run.until_plugins();
    let first = my_rack();
    let kept = Kept::new(first);
    signal(first, "-KILL");
    is_back(&mut run, 1, Failure::Hung);
    signal(another(&[first]), "-KILL");
    is_back(&mut run, 2, Failure::Hung);
    leaves_nothing(run, vec![kept]);
}

/// The next process never says a word, and is kept when it is ended for that.
#[test]
fn nobody_waits_for_a_process_that_did_not_start() {
    use std::os::unix::fs::PermissionsExt as _;

    let folder = tempfile::tempdir().expect("a folder");
    let (mark, program) = (folder.path().join("mark"), folder.path().join("program"));
    let text = format!(
        "#!/bin/sh\n[ -e '{}' ] && exec sleep 100\nexec '{}' \"$@\"\n",
        mark.display(),
        helper().display()
    );
    std::fs::write(&program, text).expect("written");
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o700)).expect("it runs");
    let mut run = Run::open_by(&program, &setting(&Home::Here), &[QUARTER]);
    run.until_plugins();
    let first = run.keeper().status().process.expect("it runs");
    std::fs::write(&mark, "").expect("it is a file");
    signal(first, "-KILL");
    let kept = Kept::new(another(&[first]));
    std::fs::remove_file(&mark).expect("it was there");
    is_back(&mut run, 1, Failure::Crashed);
    leaves_nothing(run, vec![kept]);
}

/// The next rack is of another version, and is kept when it is ended for that.
#[test]
fn nobody_waits_for_a_rack_that_did_not_start() {
    let folder = tempfile::tempdir().expect("a folder");
    let (mark, goes) = (folder.path().join("mark"), folder.path().join("goes"));
    let other = format!(
        "if [ -e \"$1\" ]; then until [ -e \"$2\" ]; do sleep 0.02; done; {KNOCK} \
         echo ${{ASTACK_RACK#* }} 0.0.1 >&3; sleep 100; fi; shift 2; exec \"$@\""
    );
    let home = script(&other, &[mark.as_os_str(), goes.as_os_str()]);
    let mut run = Run::open(&home, &[QUARTER]);
    run.until_plugins();
    let first = my_rack();
    std::fs::write(&mark, "").expect("it is a file");
    signal(first, "-KILL");
    let kept = Kept::new(another(&[first]));
    std::fs::remove_file(&mark).expect("it was there");
    std::fs::write(&goes, "").expect("it is a file");
    is_back(&mut run, 1, Failure::Crashed);
    leaves_nothing(run, vec![kept]);
}

/// The next process does not take what the program holds, and is ended for that
/// by a call whose error nobody looks at.
#[test]
fn a_process_that_is_ended_while_it_gets_its_settings_is_missed_at_once() {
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
}
