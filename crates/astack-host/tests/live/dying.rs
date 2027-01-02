//! A process that is killed and does not end, as under Windows one whose plug-in
//! still has a window with graphics: for seconds it has no exit status and makes
//! no sound, and everything it had open stays open. On Linux somebody who traces
//! a process can keep it so, at the very end of it.

use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread::JoinHandle;

use super::racks::{my_rack, processes, signal};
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

/// Kills `process`, which has not ended when the plug-ins are heard again.
fn back_before_it_ended(run: &mut Run, process: u32) -> Kept {
    let kept = Kept::new(process);
    signal(process, "-KILL");
    run.until("the failure is reported", |run| run.failures().len() == 1);
    run.until_back(1);
    assert!(kept.is_there(), "nobody kept it");
    let Event::Failed { how, .. } = run.failures()[0] else {
        panic!("no failure")
    };
    assert_eq!(*how, Failure::Hung);
    kept
}

#[test]
fn nobody_waits_for_a_process_that_takes_its_time_to_end() {
    let mut run = Run::open(&Home::Here, &[QUARTER]);
    run.until_plugins();
    let process = run.keeper().status().process.expect("it runs");
    drop(back_before_it_ended(&mut run, process));
    // Somebody reaps it.
    let start = Instant::now();
    while processes().contains_key(&process) {
        assert!(start.elapsed() < LONGEST_WAIT, "it is still there");
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn nobody_waits_for_a_rack_that_takes_its_time_to_end() {
    let mut run = Run::open(&rack(), &[QUARTER]);
    run.until_plugins();
    let first = my_rack();
    let kept = back_before_it_ended(&mut run, first);
    let me = std::process::id();
    let is_next = |(id, parent): &(u32, u32)| *parent == me && *id != first;
    let (next, _) = (processes().into_iter().find(is_next)).expect("the next rack is there");
    signal(next, "-KILL");
    run.until_back(2);
    // Whoever drops the keeper leaves nothing behind.
    let lets_go = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(500));
        drop(kept);
    });
    drop(run.keeper.take());
    assert!(!processes().contains_key(&first), "it is still there");
    lets_go.join().expect("it let go");
}
