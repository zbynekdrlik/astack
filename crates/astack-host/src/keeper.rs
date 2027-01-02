//! The half of a live chain that looks after its process.

use std::collections::VecDeque;
use std::sync::atomic::Ordering;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, SyncSender, channel, sync_channel};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use astack_window::Window;
use plughost::{Ask, ChainCanceller, ChainSlot, RealtimeStatus, ScanControl};

use crate::SavedState;
use crate::chain::{Chain, HostError, Knob, slot, whole};
use crate::direct::{self, Keeps};
use crate::events::{Event, Failure, Status};
use crate::held::{Held, Lost, Settings, Which};
use crate::here::{self, Ready};
use crate::retries::Retries;
use crate::way::Shared;

/// How often the process is looked at.
pub(crate) const WATCH: Duration = Duration::from_millis(20);
/// How long a process with sound to work on may finish none of it before it
/// counts as hung.
const HANG: Duration = Duration::from_secs(1);
/// How long a plug-in that runs may take for an answer, once it listens at all.
pub(crate) const ANSWERS: Duration = Duration::from_secs(10);
/// How often the numbers are taken that need a while to mean something, and how
/// often missed quanta are reported at most.
pub(crate) const MEASURE: Duration = Duration::from_secs(1);
/// So many events wait for somebody to ask for them; further ones are lost.
const EVENTS: usize = 1024;

/// The half of a [`LiveChain`](crate::LiveChain) that looks after its process,
/// on a thread of its own. It starts a process that crashed or hangs again with
/// the settings saved last. After three failures in a minute it waits longer
/// before every further start.
///
/// Dropping it ends the process. The other half goes on with the dry sound.
pub struct Keeper {
    /// Known as soon as the plug-ins were loaded.
    names: Arc<OnceLock<Vec<String>>>,
    /// How many there are.
    places: usize,
    pub(crate) shared: Arc<Shared>,
    commands: Sender<Command>,
    /// Behind a lock, so that the keeper can be shared between threads.
    events: Mutex<Receiver<Event>>,
    status: Arc<Mutex<Status>>,
    start: Arc<Mutex<Start>>,
    thread: Option<JoinHandle<()>>,
}

/// What the keeper is asked for.
pub(crate) enum Command {
    Save(Answer<Vec<Option<SavedState>>>),
    Open(usize, Answer<Opened>),
    Close(usize, Answer<()>),
    HasWindow(Answer<bool>),
    Knobs(usize, Answer<Vec<Knob>>),
    Words(usize, u64, f64, Answer<String>),
    /// With how many values were [`Held`] when it was wanted.
    Turn(usize, u64, f64, u64, Answer<()>),
    Switch(usize, bool, Answer<()>),
    /// Something was set ([`Held`]).
    Give,
    End,
}

impl Command {
    /// Whoever asked gets `error` for an answer.
    fn refuse(self, error: HostError) {
        // They may be gone by now.
        match self {
            Self::Save(answer) => drop(answer.send(Err(error))),
            Self::Open(_, answer) => drop(answer.send(Err(error))),
            Self::Close(_, answer) | Self::Turn(.., answer) | Self::Switch(_, _, answer) => {
                drop(answer.send(Err(error)));
            }
            Self::HasWindow(answer) => drop(answer.send(Err(error))),
            Self::Knobs(_, answer) => drop(answer.send(Err(error))),
            Self::Words(_, _, _, answer) => drop(answer.send(Err(error))),
            Self::Give | Self::End => {}
        }
    }
}

/// A window that was opened.
pub(crate) enum Opened {
    Here(Window),
    /// Under Wine, by its number on the display there.
    OnX(u32),
}

pub(crate) type Answer<T> = SyncSender<Result<T, HostError>>;

/// The start of a process, so that the end does not have to wait for it.
#[derive(Default)]
pub(crate) struct Start {
    pub(crate) ending: bool,
    pub(crate) running: Option<ChainCanceller>,
    /// Of the look into the plug-ins' files before the first start.
    pub(crate) scan: ScanControl,
    /// The plug-ins have not run yet.
    is_first: bool,
    /// They do not run just now. The keeper's thread may be busy with a start for
    /// as long as a plug-in takes that hangs, so nobody waits for it then.
    is_down: bool,
    /// What was switched meanwhile: the places, and whether they are on.
    switched: Vec<(usize, bool)>,
    /// What is set by the program, whether they run or not.
    pub(crate) held: Arc<Held>,
}

impl Start {
    /// Of plug-ins that are still to be loaded.
    pub(crate) fn first() -> Self {
        Self {
            is_first: true,
            is_down: true,
            ..Self::default()
        }
    }

    /// The plug-ins run. What was switched until now is the caller's to do.
    pub(crate) fn runs(&mut self) -> Vec<(usize, bool)> {
        (self.is_first, self.is_down) = (false, false);
        self.switched()
    }

    pub(crate) fn switched(&mut self) -> Vec<(usize, bool)> {
        std::mem::take(&mut self.switched)
    }
}

/// What a keeper has to know of its chain.
pub(crate) struct Keeping {
    /// Frames that gathering a quantum adds to the delay plughost knows.
    pub(crate) added: usize,
    /// The longest delay the sound half can make up for, in frames.
    pub(crate) longest: usize,
    /// For the answers of a plug-in that starts, also from the beginning.
    pub(crate) patience: Duration,
}

/// Where the keeper's thread tells what happens and how it goes.
pub(crate) struct Tells {
    pub(crate) tell: SyncSender<Event>,
    pub(crate) status: Arc<Mutex<Status>>,
}

impl Tells {
    /// Values that the plug-ins with these `names` do not take.
    pub(crate) fn lost(&self, names: &[String], lost: Vec<Lost>) {
        for lost in lost {
            self.tell(Event::NotSet {
                slot: lost.slot,
                plugin: names.get(lost.slot).cloned(),
                setting: lost.which.to_string(),
                reason: lost.reason,
            });
        }
    }

    /// The status has the process first: whoever hears of an event may ask for it
    /// at once.
    pub(crate) fn tell(&self, event: Event) {
        event.note(&mut lock(&self.status));
        // Full when nobody asks for the events; then nobody misses this one.
        let _ = self.tell.try_send(event);
    }
}

pub(crate) fn lock<T>(value: &Mutex<T>) -> MutexGuard<'_, T> {
    // What these locks guard is replaced as a whole, so it is never half done.
    value.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Keeper {
    /// Of a chain in a process of this one's.
    pub(crate) fn start(
        mut ready: Ready,
        shared: Arc<Shared>,
        keeping: Keeping,
        held: Held,
    ) -> Result<Self, HostError> {
        let lost = ready.hold(&held);
        let start = Start {
            held: Arc::new(held),
            ..Start::default()
        };
        let start = Arc::new(Mutex::new(start));
        let names = ready.chain.names().to_vec();
        let (theirs, starts) = (Arc::clone(&shared), Arc::clone(&start));
        let known = names.clone();
        Self::with(names, shared, start, move |tells| {
            tells.lost(&known, lost);
            let watch = Watch::new(ready, theirs, starts, tells, keeping, Retries::default());
            move |orders| watch.run(&orders)
        })
    }

    /// [`later`](Self::later), of plug-ins that run.
    pub(crate) fn with<Run: FnOnce(Receiver<Command>) + Send + 'static>(
        names: Vec<String>,
        shared: Arc<Shared>,
        start: Arc<Mutex<Start>>,
        begin: impl FnOnce(Tells) -> Run,
    ) -> Result<Self, HostError> {
        let places = names.len();
        let names = Arc::new(OnceLock::from(names));
        Self::later(names, places, shared, start, begin)
    }

    /// Has what `begin` makes run on a thread of its own until [`Command::End`],
    /// or until nobody is left to give commands. `places` is how many plug-ins
    /// there are.
    pub(crate) fn later<Run: FnOnce(Receiver<Command>) + Send + 'static>(
        names: Arc<OnceLock<Vec<String>>>,
        places: usize,
        shared: Arc<Shared>,
        start: Arc<Mutex<Start>>,
        begin: impl FnOnce(Tells) -> Run,
    ) -> Result<Self, HostError> {
        let (commands, orders) = channel();
        let (tell, events) = sync_channel(EVENTS);
        let status = Arc::new(Mutex::new(Status::default()));
        let run = begin(Tells {
            tell,
            status: Arc::clone(&status),
        });
        let thread = std::thread::Builder::new()
            .name("astack-keeper".into())
            .spawn(move || run(orders))
            .map_err(HostError::thread)?;
        Ok(Self {
            names,
            places,
            shared,
            commands,
            events: Mutex::new(events),
            status,
            start,
            thread: Some(thread),
        })
    }

    /// The plug-ins' names and versions, in the chain's order. Behind a door that
    /// was opened at once ([`Door::open_at_once`](crate::Door::open_at_once))
    /// there are none until they were loaded for the first time.
    #[must_use]
    pub fn names(&self) -> &[String] {
        self.names.get().map_or(&[], Vec::as_slice)
    }

    /// Switches the plug-ins on or off. Off, the dry sound is heard from the
    /// same place in time; the plug-ins go on working, so that switching them on
    /// again is heard at once.
    ///
    /// The change is heard from the moment `at` of the stream on, 0 for at once.
    /// A chain within the block ([`DirectChain`](crate::DirectChain)) knows of no
    /// stream: there it is at once in any case.
    pub fn set_on(&self, on: bool, at: u64) {
        self.shared.choose(on, at);
    }

    /// Whether the plug-ins are switched on.
    #[must_use]
    pub fn is_on(&self) -> bool {
        self.shared.on.get()
    }

    /// How much stronger the sound comes out of the plug-ins than it went in, in
    /// dB, over the last moments and as the same sound is compared. There is no
    /// number in silence, and while the dry sound is heard.
    #[must_use]
    pub fn gain(&self) -> Option<f64> {
        let gain = f64::from_bits(self.shared.gain.load(Ordering::Relaxed));
        (!gain.is_nan()).then_some(gain)
    }

    /// The chain in numbers, a few hundredths of a second old.
    #[must_use]
    pub fn status(&self) -> Status {
        *lock(&self.status)
    }

    /// What happened since the last call.
    pub fn events(&self) -> impl Iterator<Item = Event> + '_ {
        let events: Vec<_> = lock(&self.events).try_iter().collect();
        events.into_iter()
    }

    /// Saves the settings of every plug-in as they are now, in the chain's
    /// order. A process started again gets these. `None` is a plug-in that saves
    /// none.
    ///
    /// It waits for the keeper, which may be starting a process: that can take
    /// as long as the plug-ins need to load.
    ///
    /// # Errors
    ///
    /// Fails while the plug-ins do not run, and when one of them cannot save;
    /// the settings saved before then stay the last ones. Also, as every question
    /// here, with [`HostError::Busy`] while the plug-ins do not listen or when the
    /// answer takes longer than ten seconds: a dialog that one of them has open
    /// keeps all of them from it until somebody closes that. The sound goes on.
    pub fn save(&self) -> Result<Vec<Option<SavedState>>, HostError> {
        self.ask(Command::Save)
    }

    /// Opens the window of the plug-in at `slot` on the desktop, if it is not
    /// open, and waits for that. It does not get the keyboard. Those of the
    /// other plug-ins are closed: the menus a plug-in opens do not say whose
    /// they are. A process started again has its windows closed.
    ///
    /// A process that ends or hangs meanwhile is noticed, and a plug-in can be switched
    /// on and off ([`set_plugin_on`](Self::set_plugin_on)); with a rack
    /// ([`Home::Rack`](crate::Home::Rack)) that waits for the window. Everything
    /// else waits, also a new delay that a plug-in announces, and the new start of
    /// plug-ins that were too late again and again.
    ///
    /// # Errors
    ///
    /// Fails while the plug-ins do not run, also when they end or hang meanwhile,
    /// for a plug-in without a window, and where there is no desktop. With
    /// [`HostError::Busy`] when the window is not there after ten seconds, or the
    /// plug-ins do not listen ([`save`](Self::save)). One that comes later is
    /// closed.
    pub fn open_window(&self, slot: usize) -> Result<Window, HostError> {
        match self.ask(|answer| Command::Open(slot, answer))? {
            Opened::Here(window) => Ok(window),
            // Not in the thread that looks after the rack: a display that hangs
            // would keep it.
            Opened::OnX(number) => Window::numbered(number).map_err(HostError::rack),
        }
    }

    /// Closes the window of the plug-in at `slot`, if it is open. While the
    /// plug-in has a dialog open, the window only goes off the screen, and is
    /// closed when somebody has closed the dialog.
    ///
    /// # Errors
    ///
    /// Fails while the plug-ins do not run, and with [`HostError::Busy`] when they
    /// begin to be busy just then. It is closed when they listen again.
    pub fn close_window(&self, slot: usize) -> Result<(), HostError> {
        self.ask(|answer| Command::Close(slot, answer))
    }

    /// Whether a window of one of the plug-ins is open. Whoever works with it
    /// may have closed it.
    ///
    /// # Errors
    ///
    /// Fails while the plug-ins do not run: then none is.
    pub fn has_window(&self) -> Result<bool, HostError> {
        self.ask(Command::HasWindow)
    }

    /// The settings of the plug-in at `slot` as they are now.
    ///
    /// # Errors
    ///
    /// Fails while the plug-ins do not run.
    pub fn knobs(&self, slot: usize) -> Result<Vec<Knob>, HostError> {
        self.ask(|answer| Command::Knobs(slot, answer))
    }

    /// The plug-in's words for the value that lies at `at` in the range of the
    /// setting `id`, 0 to 1.
    ///
    /// # Errors
    ///
    /// Fails while the plug-ins do not run, and when it has no words for it.
    pub fn words(&self, slot: usize, id: u64, at: f64) -> Result<String, HostError> {
        self.ask(|answer| Command::Words(slot, id, at, answer))
    }

    /// Changes the setting `id` of the plug-in at `slot` to `at`, 0 to 1, as a
    /// hand in its window would. A process started again has the settings saved
    /// last ([`save`](Self::save)), without it. One that the program holds
    /// ([`set`](Self::set)) is not held any more, unless it was set again
    /// meanwhile.
    ///
    /// # Errors
    ///
    /// Fails while the plug-ins do not run, and when the plug-in has no such
    /// setting or lets nobody change it. After [`HostError::Busy`] the plug-in may
    /// still turn it when it listens again; what the program holds stays held then.
    pub fn turn(&self, slot: usize, id: u64, at: f64) -> Result<(), HostError> {
        let count = lock(&self.start).held.count();
        self.ask(|answer| Command::Turn(slot, id, at, count, answer))
    }

    /// Holds a setting of the plug-in at `slot` at `at`, 0 to 1: the plug-in has
    /// it within a few blocks, and so has every process that is started again,
    /// whatever was saved. `which` is its title or its number, as
    /// [`knobs`](Self::knobs) has them.
    ///
    /// It waits for nobody, so that somebody who mutes a microphone can tell a
    /// plug-in with it. What does not run just now, or has a window that opens or a dialog
    /// open, gets it afterwards, and of several values for one setting the newest.
    /// The plug-in's window or an automation of its own can still move the
    /// setting; the next process begins with the value that was set here.
    ///
    /// # Errors
    ///
    /// Fails at once when the plug-in has no such setting, when several have that
    /// title, and for a value that is none from 0 to 1. Behind a door that was
    /// opened at once ([`Door::open_at_once`](crate::Door::open_at_once)) nobody
    /// knows the settings before the plug-ins were loaded: until then everything is
    /// taken. What a plug-in turns out not to have, or does not let anybody
    /// change, is told with [`Event::NotSet`].
    pub fn set(&self, slot: usize, which: impl Into<Which>, at: f64) -> Result<(), HostError> {
        if slot >= self.places {
            return Err(HostError::no_place(slot));
        }
        let start = lock(&self.start);
        if start.ending {
            return Err(HostError::Down);
        }
        start.held.set(slot, which.into(), at)?;
        // Who loads them gives it to them after that.
        if !start.is_first {
            let _ = self.commands.send(Command::Give);
        }
        Ok(())
    }

    /// What is held now.
    #[cfg(test)]
    pub(crate) fn held(&self) -> Vec<(usize, Which, f64)> {
        lock(&self.start).held.values()
    }

    /// The settings of each plug-in, by number and title.
    pub(crate) fn settings(&self) -> Vec<Settings> {
        lock(&self.start).held.settings()
    }

    /// Switches the plug-in at `slot` on or off, within 10 ms. Off, its sound is
    /// left out, and what it got goes on, as late as with it, so that the way
    /// through the chain stays as long as it is. It goes on working, so that it is
    /// heard at once as it should be when it is switched on again; and should it
    /// be late or crash meanwhile, that harms the chain as ever.
    ///
    /// It holds for every process that is started again. One that does not run
    /// just now gets it with its next start, and so does one that hangs.
    ///
    /// # Errors
    ///
    /// Fails when there is no plug-in at `slot`.
    pub fn set_plugin_on(&self, slot: usize, on: bool) -> Result<(), HostError> {
        if slot >= self.places {
            return Err(HostError::no_place(slot));
        }
        {
            let mut start = lock(&self.start);
            if start.is_down {
                start.switched.push((slot, on));
                return Ok(());
            }
        }
        self.ask(|answer| Command::Switch(slot, on, answer))
    }

    fn ask<T>(&self, command: impl FnOnce(Answer<T>) -> Command) -> Result<T, HostError> {
        if lock(&self.start).is_first {
            return Err(HostError::Down);
        }
        let (answer, answered) = sync_channel(1);
        self.commands
            .send(command(answer))
            .map_err(|_| HostError::Down)?;
        answered.recv().map_err(|_| HostError::Down)?
    }
}

impl Keeper {
    /// Ends the plug-ins' process, as dropping the keeper does, for whoever
    /// shares it: a thread that waits in [`open_window`](Self::open_window) or
    /// for a start comes back with [`HostError::Down`]. Nothing starts the
    /// process again. It does not wait for the end; dropping the keeper does. Only
    /// a plug-in that hangs while it is asked for something else, as its settings,
    /// keeps both for up to eleven seconds.
    pub fn end(&self) {
        let mut start = lock(&self.start);
        start.ending = true;
        start.scan.cancel();
        if let Some(running) = start.running.take() {
            running.cancel();
        }
        drop(start);
        // Neither can fail while the thread lives, and when it does not, it has
        // ended already.
        let _ = self.commands.send(Command::End);
    }
}

impl Drop for Keeper {
    fn drop(&mut self) {
        self.end();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// A window that a plug-in is making. Its main thread does nothing else meanwhile.
struct Opening {
    slot: usize,
    since: Instant,
    /// What the process was asked for and has not answered yet.
    asked: VecDeque<Ask>,
    /// What came of it so far.
    window: Result<Option<u64>, HostError>,
    /// `None` when nobody waits for it any more.
    answer: Option<Answer<Opened>>,
    /// What else the keeper was asked for, which needs that thread.
    later: Vec<Command>,
}

/// Whether a process that ended while a window opened was in two plug-ins: the one
/// with the window and the one that computed. Nobody knows which of them it was.
fn differ(calling: [Option<usize>; 2]) -> bool {
    matches!(calling, [Some(window), Some(sound)] if window != sound)
}

/// The keeper's thread.
pub(crate) struct Watch {
    chain: Chain,
    /// The plug-ins with the settings saved last.
    snapshot: Vec<ChainSlot>,
    /// Frames that gathering a quantum adds to the delay plughost knows.
    added: usize,
    /// The longest delay the sound half can make up for.
    longest: usize,
    /// For the answers of a plug-in that starts, also from the beginning.
    patience: Duration,
    shared: Arc<Shared>,
    start: Arc<Mutex<Start>>,
    tells: Tells,
    retries: Retries,
    /// When the process is started again; `None` while it runs.
    again: Option<Instant>,
    opening: Option<Opening>,
    /// The one that was opened last, and the plug-in it belongs to. It may be
    /// closed by now.
    window: Option<(usize, Window)>,
    /// How often the plug-ins announced another delay. It takes a start from
    /// the beginning to know it, and some announce one with every start.
    announced: Retries,
    /// Until then no announcement is followed.
    quiet: Instant,
    /// How often the plug-ins were so slow that they have to start from the
    /// beginning, and how many quanta were given up by then.
    overruns: Retries,
    overflows: u64,
    /// Until then they are left out: heard for a moment only, dropped and heard
    /// again, they do more harm than good.
    resume: Instant,
    /// Of a chain within the block.
    pulse: direct::Pulse,
    /// When the process was looked at last.
    looked: Instant,
    /// How long it has had work without finishing any.
    stuck: Duration,
    /// Quanta finished when it was looked at last.
    done: u64,
    /// Quanta refused or not usable that were seen.
    unusable: u64,
    missed: Missed,
    measured: Measured,
}

/// The missed quanta that were reported.
#[derive(Default)]
struct Missed {
    quanta: u64,
    at: Option<Instant>,
}

/// The numbers when they were taken last.
struct Measured {
    at: Instant,
    processing: Duration,
    load: f64,
    /// The processor time of this process, and of all before it.
    cpu: Duration,
    before: Duration,
}

impl Measured {
    fn new(chain: &Chain) -> Self {
        Self {
            at: Instant::now(),
            processing: Duration::ZERO,
            load: 0.0,
            // What the start took.
            cpu: chain.inner.helper_monitor().cpu_time().unwrap_or_default(),
            before: Duration::ZERO,
        }
    }
}

impl Watch {
    /// Tells that the chain has started.
    pub(crate) fn new(
        ready: Ready,
        shared: Arc<Shared>,
        start: Arc<Mutex<Start>>,
        tells: Tells,
        keeping: Keeping,
        retries: Retries,
    ) -> Self {
        let mut watch = Self {
            measured: Measured::new(&ready.chain),
            chain: ready.chain,
            snapshot: ready.snapshot,
            added: keeping.added,
            longest: keeping.longest,
            patience: keeping.patience,
            shared,
            start,
            tells,
            retries,
            again: None,
            opening: None,
            window: None,
            announced: Retries::default(),
            quiet: Instant::now(),
            overruns: Retries::default(),
            overflows: 0,
            resume: Instant::now(),
            pulse: direct::Pulse::default(),
            looked: Instant::now(),
            stuck: Duration::ZERO,
            done: 0,
            unusable: 0,
            missed: Missed::default(),
        };
        watch.tell(Event::Started {
            process: watch.chain.process_id(),
            latency: watch.shared.latency.load(Ordering::Relaxed),
        });
        watch.look();
        watch
    }

    pub(crate) fn run(mut self, orders: &Receiver<Command>) {
        loop {
            match orders.recv_timeout(WATCH) {
                Ok(Command::End) | Err(RecvTimeoutError::Disconnected) => {
                    if self.opening.is_some() || !matches!(self.chain.inner.is_behind(), Ok(false))
                    {
                        // It would not end by itself.
                        self.chain.inner.canceller().cancel();
                    }
                    return;
                }
                Ok(order) => self.obey(order),
                Err(RecvTimeoutError::Timeout) => {}
            }
            self.look();
        }
    }

    fn tell(&self, event: Event) {
        self.tells.tell(event);
    }

    fn obey(&mut self, order: Command) {
        // Only what the plug-ins' main thread does needs it to listen. In a dialog
        // of a plug-in it does not, for as long as that is open.
        let asks_it = !matches!(order, Command::Switch(..) | Command::Give | Command::End);
        if asks_it && self.again.is_none() && self.opening.is_none() {
            // Nobody looks after the process meanwhile.
            if let Ok(false) = self.chain.inner.is_free(HANG) {
                return self.refuse(order);
            }
        }
        self.chain.inner.set_control_timeout(ANSWERS);
        self.chain.inner.set_patient(true);
        self.answer(order);
        self.chain.inner.set_patient(false);
        self.chain.inner.set_control_timeout(self.patience);
    }

    /// The plug-ins' main thread is busy.
    fn refuse(&mut self, order: Command) {
        match order {
            Command::Close(slot, answer) => {
                // One that is gone is closed. One that opens late is closed then.
                let window = self.window.filter(|(of, _)| *of == slot);
                let _ = window.map(|(_, window)| window.close());
                let _ = answer.send(Ok(()));
            }
            order => order.refuse(HostError::Busy),
        }
    }

    fn answer(&mut self, order: Command) {
        let order = match (&mut self.opening, order) {
            (Some(opening), Command::Switch(slot, on, answer)) => {
                let ask = Ask::SetHostBypass { slot, enabled: !on };
                opening.asked.push_back(ask);
                self.note(slot, on);
                // When it cannot be asked any more, that shows when it is looked at,
                // and the next process has the change.
                let _ = self.chain.inner.ask(ask);
                let _ = answer.send(Ok(()));
                return;
            }
            (_, Command::Give) => return,
            (Some(opening), order) if opening.answer.is_some() => {
                return opening.later.push(order);
            }
            (Some(_), order) => return self.refuse(order),
            (None, order) => order,
        };
        // Who asked may be gone by the time of the answer.
        match order {
            Command::Save(answer) => {
                let _ = answer.send(self.running().and_then(Self::save));
            }
            Command::Open(slot, answer) => {
                if let Err(error) = self.running().and_then(|watch| watch.open(slot, &answer)) {
                    let _ = answer.send(Err(error));
                }
            }
            Command::Close(slot, answer) => {
                let closed = |watch: &mut Self| watch.chain.close_window(slot);
                let _ = answer.send(self.running().and_then(closed));
            }
            Command::HasWindow(answer) => {
                let _ = answer.send(self.running().and_then(|watch| {
                    for slot in 0..watch.chain.names().len() {
                        if watch.chain.inner.editor_open(slot)? {
                            return Ok(true);
                        }
                    }
                    Ok(false)
                }));
            }
            Command::Knobs(slot, answer) => {
                let knobs = |watch: &mut Self| watch.chain.knobs(slot);
                let _ = answer.send(self.running().and_then(knobs));
            }
            Command::Words(slot, id, at, answer) => {
                let words = |watch: &mut Self| watch.chain.words(slot, id, at);
                let _ = answer.send(self.running().and_then(words));
            }
            Command::Turn(slot, id, at, count, answer) => {
                let turn = |watch: &mut Self| watch.turn(slot, id, at, count);
                let _ = answer.send(self.running().and_then(turn));
            }
            Command::Switch(slot, on, answer) => {
                let _ = answer.send(self.switch(slot, on));
            }
            Command::Give | Command::End => {}
        }
    }

    fn running(&mut self) -> Result<&mut Self, HostError> {
        match self.again {
            Some(_) => Err(HostError::Down),
            None => Ok(self),
        }
    }

    /// Asks for the window of the plug-in at `slot`, and for those of the others to
    /// be closed. [`hear`](Self::hear) has what comes of it.
    fn open(&mut self, slot: usize, answer: &Answer<Opened>) -> Result<(), HostError> {
        let places = self.chain.names().len();
        if slot >= places {
            return Err(HostError::no_place(slot));
        }
        let others = (0..places).filter(|other| *other != slot);
        let mut asked: VecDeque<_> = others.map(|slot| Ask::CloseEditor { slot }).collect();
        asked.push_back(Ask::OpenEditorWithoutFocus { slot });
        asked.push_back(Ask::EditorWindow { slot });
        for ask in &asked {
            self.chain.inner.ask(*ask)?;
        }
        self.opening = Some(Opening {
            slot,
            since: Instant::now(),
            asked,
            window: Ok(None),
            answer: Some(answer.clone()),
            later: Vec::new(),
        });
        Ok(())
    }

    /// Hears what the process answered about a window that opens.
    fn hear(&mut self) {
        while let Some(opening) = &mut self.opening {
            let answered = match self.chain.inner.answer() {
                Ok(Some(answer)) => Ok(answer),
                Ok(None) if opening.since.elapsed() < ANSWERS => return,
                Ok(None) => {
                    // The sound goes on. Nobody waits any longer.
                    if let Some(answer) = opening.answer.take() {
                        let _ = answer.send(Err(HostError::Busy));
                    }
                    for order in std::mem::take(&mut opening.later) {
                        self.refuse(order);
                    }
                    return;
                }
                Err(
                    error @ (plughost::Error::Operation { .. } | plughost::Error::Input { .. }),
                ) => Err(error),
                // That is seen in a moment.
                Err(_) => return,
            };
            let ask = opening.asked.pop_front();
            match answered {
                Ok(plughost::Answer::EditorWindow(window)) => {
                    opening.window = opening.window.clone().map(|_| window);
                }
                Ok(plughost::Answer::Done) => {}
                // One that cannot be switched stays as it is.
                Err(_) if matches!(ask, Some(Ask::SetHostBypass { .. })) => {}
                Err(error) => opening.window = Err(error.into()),
            }
            if opening.asked.is_empty() {
                self.opened();
            }
        }
    }

    /// The window is there, or there is none. The plug-in has time for everything
    /// else again.
    fn opened(&mut self) {
        let Some(opening) = self.opening.take() else {
            return;
        };
        let process = self.chain.process_id();
        let slot = opening.slot;
        let window = opening
            .window
            .map(|window| window.map(|handle| Window { handle, process }));
        self.window = None;
        // One that nobody knows of would stay open.
        if matches!(window, Ok(None)) || opening.answer.is_none() {
            self.chain.inner.set_control_timeout(ANSWERS);
            self.chain.inner.set_patient(true);
            let _ = self.chain.close_window(slot);
            self.chain.inner.set_patient(false);
            self.chain.inner.set_control_timeout(self.patience);
        } else if let Ok(Some(window)) = window {
            self.window = Some((slot, window));
        }
        if let Some(answer) = opening.answer {
            let window = window.and_then(|window| window.ok_or_else(|| self.chain.no_window(slot)));
            let _ = answer.send(window.map(Opened::Here));
        }
        for order in opening.later {
            self.obey(order);
        }
    }

    /// Every process that is started has it from now on.
    fn note(&mut self, slot: usize, on: bool) {
        if let Some(slot) = self.snapshot.get_mut(slot) {
            slot.host_bypass = !on;
        }
    }

    fn switch(&mut self, slot: usize, on: bool) -> Result<(), HostError> {
        self.note(slot, on);
        if self.again.is_some() {
            return Ok(());
        }
        // The thread that computes takes it between two blocks. The main one only
        // says whether it can be, and may be busy.
        let enabled = !on;
        let switched = match self.chain.inner.is_behind() {
            Ok(true) => self.chain.inner.tell(Ask::SetHostBypass { slot, enabled }),
            _ => {
                self.chain.inner.set_control_timeout(HANG);
                self.chain.inner.set_patient(true);
                let switched = self.chain.inner.set_host_bypass(slot, enabled);
                self.chain.inner.set_patient(false);
                self.chain.inner.set_control_timeout(self.patience);
                switched
            }
        };
        match switched {
            // It is looked after as ever, and the next process has the change.
            Err(plughost::Error::Busy | plughost::Error::Crashed { .. }) => Ok(()),
            switched => Ok(switched?),
        }
    }

    /// What was switched while there was no process.
    fn switch_all(&mut self, switched: Vec<(usize, bool)>) {
        for (slot, on) in switched {
            // The next process has what this one does not take.
            let _ = self.switch(slot, on);
        }
    }

    fn save(&mut self) -> Result<Vec<Option<SavedState>>, HostError> {
        self.snapshot = self.chain.inner.snapshot()?.slots;
        let state = |slot: &ChainSlot| {
            let state = slot.state.as_ref()?;
            Some(SavedState::new(state.component().to_vec()))
        };
        Ok(self.snapshot.iter().map(state).collect())
    }

    /// Looks at the process, and does what is needed.
    fn look(&mut self) {
        let now = Instant::now();
        let passed = now.duration_since(self.looked);
        self.looked = now;
        match self.again {
            Some(at) if now >= at => self.start_again(),
            Some(_) => {}
            None => {
                self.hear();
                if self.again.is_none() {
                    self.check(now, passed);
                }
                self.give();
            }
        }
        self.report(now);
    }

    fn turn(&mut self, slot: usize, id: u64, at: f64, count: u64) -> Result<(), HostError> {
        let held = Arc::clone(&lock(&self.start).held);
        // What was set before it comes before it.
        let lost = here::give(&mut self.chain, &held);
        self.tells.lost(self.chain.names(), lost);
        if !matches!(self.chain.inner.is_behind(), Ok(false)) {
            return Err(HostError::Busy);
        }
        let turned = self.chain.set(slot, id, at);
        held.turned(slot, id, count, turned.is_ok());
        turned
    }

    /// Gives the plug-ins what was set, when they listen.
    fn give(&mut self) {
        let held = Arc::clone(&lock(&self.start).held);
        if self.again.is_some() || self.opening.is_some() || !held.has_more() {
            return;
        }
        if !matches!(self.chain.inner.is_free(HANG), Ok(true)) {
            return;
        }
        self.chain.inner.set_control_timeout(ANSWERS);
        self.chain.inner.set_patient(true);
        let lost = here::give(&mut self.chain, &held);
        self.chain.inner.set_patient(false);
        self.chain.inner.set_control_timeout(self.patience);
        self.tells.lost(self.chain.names(), lost);
    }

    fn check(&mut self, now: Instant, passed: Duration) {
        let Some(status) = self.status() else {
            return;
        };
        // plughost's `stalled` also counts the time before the sound came, or
        // came again. Only what is seen here makes a hang, and not the time in
        // which this thread did not run.
        let waiting = !status.stalled.is_zero();
        if waiting && status.completions == self.done {
            self.stuck += passed.min(2 * WATCH);
        } else {
            self.stuck = Duration::ZERO;
        }
        self.done = status.completions;
        let unusable = unusable(&status);
        let announced = status.latency_changed && now >= self.quiet;

        let has_ended = self.chain.inner.helper_monitor().exit_status().is_some();
        // One that plughost ended, as it did not answer, may take seconds for it.
        if has_ended || self.chain.inner.is_ending() {
            let (plugin, reason) = if self.opening.is_some() && differ(self.chain.inner.calling()) {
                (None, "its process ended while a window opened".into())
            } else {
                self.last_words()
            };
            self.fail(Failure::Crashed, plugin, reason);
        } else if self.stuck >= HANG {
            // It would keep a processor busy for ever.
            self.chain.inner.canceller().cancel();
            // It may take seconds to end, and answers nobody any more.
            let [window, sound] = self.chain.inner.calling();
            let plugin = self.plugin(sound).or_else(|| self.plugin(window));
            let reason = format!("no answer for {} s", HANG.as_secs());
            self.fail(Failure::Hung, plugin, reason);
        } else if unusable > self.unusable {
            self.unusable = unusable;
            let (plugin, reason) = self.refusal(&status);
            self.fail(Failure::Unusable, plugin, reason);
        } else if (status.resync || announced) && !waiting && !self.is_opening() {
            if status.overflows > self.overflows {
                self.overflows = status.overflows;
                self.overrun(now);
            }
            if now >= self.resume {
                if !self.begins_again(status.resync) {
                    return;
                }
                if announced {
                    self.quiet = self.announced.answered(now);
                }
                self.resynchronise(announced);
            }
        }
    }

    /// Whether somebody waits for a window.
    fn is_opening(&self) -> bool {
        let waits = |opening: &Opening| opening.answer.is_some();
        self.opening.as_ref().is_some_and(waits)
    }

    /// Whether the plug-ins' main thread is there to have them start from the
    /// beginning. Without that there is no sound when they were given up, `silent`,
    /// so its process is ended; a new delay can wait.
    fn begins_again(&mut self, silent: bool) -> bool {
        let is_busy = match self.opening {
            Some(_) => true,
            None if silent => {
                // An answer that is owed for a moment only is waited for.
                matches!(self.chain.inner.catches_up(HANG), Ok(false))
                    || matches!(self.chain.inner.is_free(self.patience), Ok(false))
            }
            None => matches!(self.chain.inner.is_free(HANG), Ok(false)),
        };
        if is_busy && silent {
            let [window, _] = self.chain.inner.calling();
            let plugin = self.plugin(window);
            let reason = "it was too late, and does not answer, as with a dialog open".into();
            self.fail(Failure::Hung, plugin, reason);
        }
        !is_busy
    }

    /// The plug-ins did not keep up: from when on they get the sound again.
    fn overrun(&mut self, now: Instant) {
        let again_in = self.overruns.failed(now);
        self.resume = now + again_in;
        if !again_in.is_zero() {
            self.tell(Event::Failed {
                how: Failure::TooSlow,
                plugin: None,
                reason: "it was too late again and again".into(),
                again_in,
            });
        }
    }

    /// Lets the plug-ins start from the beginning, in the same process.
    fn resynchronise(&mut self, announced: bool) {
        self.shared.unsettle(true);
        match self.chain.inner.resync_realtime() {
            Ok(latency) => {
                self.overruns.started(Instant::now());
                self.settle(latency, announced);
            }
            Err(error) => {
                let plugin = self.plugin(slot(&error));
                self.fail(kind(&error), plugin, whole(&error));
            }
        }
    }

    /// The plug-ins start from the beginning, `latency` frames behind what they
    /// are handed: from now on what comes from them can be heard. `announced`
    /// tells that a plug-in asked for this, which is worth a report even if the
    /// delay is the same in the end.
    fn settle(&mut self, latency: u32, announced: bool) {
        let latency = latency as usize + self.added;
        if latency > self.longest {
            let reason = HostError::TooLong { frames: latency }.to_string();
            return self.fail(Failure::Unusable, None, reason);
        }
        let before = self.shared.latency.swap(latency, Ordering::Release);
        if let Some(memory) = &self.shared.far {
            (memory.keeps(Keeps::Latency)).store(latency as u64, Ordering::Relaxed);
        }
        self.shared.unsettle(false);
        if announced || latency != before {
            self.tell(Event::LatencyChanged { frames: latency });
        }
    }

    /// The chain does without its process until it is started again.
    fn fail(&mut self, how: Failure, plugin: Option<String>, reason: String) {
        self.shared.unsettle(true);
        self.chain.inner.canceller().cancel();
        lock(&self.start).is_down = true;
        let now = Instant::now();
        let again_in = self.retries.failed(now);
        self.again = Some(now + again_in);
        self.tell(Event::Failed {
            how,
            plugin,
            reason,
            again_in,
        });
        self.window = None;
        if let Some(opening) = self.opening.take() {
            if let Some(answer) = opening.answer {
                let _ = answer.send(Err(HostError::Down));
            }
            for order in opening.later {
                self.obey(order);
            }
        }
    }

    fn start_again(&mut self) {
        let canceller = ChainCanceller::new();
        let switched = {
            let mut start = lock(&self.start);
            if start.ending {
                return;
            }
            start.running = Some(canceller.clone());
            start.switched()
        };
        self.switch_all(switched);
        let chain = &mut self.chain.inner;
        let started = chain.recover_realtime_with_canceller(&self.snapshot, &canceller);
        lock(&self.start).running = None;
        match started {
            Ok(chain) => {
                // The old one ends its process on another thread.
                self.chain.inner = chain;
                self.again = None;
                let switched = lock(&self.start).runs();
                self.switch_all(switched);
                let held = Arc::clone(&lock(&self.start).held);
                let lost = here::hold(&mut self.chain, &held);
                self.tells.lost(self.chain.names(), lost);
                self.stuck = Duration::ZERO;
                self.measured.before += std::mem::take(&mut self.measured.cpu);
                self.retries.started(Instant::now());
                self.tell(Event::Back {
                    process: self.chain.process_id(),
                });
                if let Some(status) = self.status() {
                    // Sound of the old process may have come in until now.
                    self.unusable = unusable(&status);
                    self.overflows = status.overflows;
                    self.settle(status.latency, false);
                }
            }
            Err(error) => {
                let plugin = self.plugin(slot(&error));
                self.fail(Failure::NotStarted, plugin, whole(&error));
            }
        }
    }

    /// How the process ended and the plug-in it was in, which it left written
    /// down for whoever asks it next.
    fn last_words(&mut self) -> (Option<String>, String) {
        match self.chain.inner.take_diagnostics() {
            Ok(_) => (None, "its process ended".into()),
            Err(error) => (self.plugin(slot(&error)), whole(&error)),
        }
    }

    fn refusal(&self, status: &RealtimeStatus) -> (Option<String>, String) {
        if let Some(memory) = &self.shared.far {
            let by = direct::refused_by(memory);
            return (
                self.plugin(by),
                "no sound that can be used came of it".into(),
            );
        }
        match status.last_failure {
            Some(failure) if status.resync => (
                self.plugin(failure.slot),
                format!("it refused the sound: {:?}", failure.kind),
            ),
            _ => (None, "a sample that is no number".into()),
        }
    }

    /// How it goes, as plughost tells it. Of sound that does not go through
    /// plughost it knows nothing, so that is put in here.
    fn status(&self) -> Option<RealtimeStatus> {
        let mut status = self.chain.inner.realtime_status()?;
        if let Some(memory) = &self.shared.far {
            direct::tell(memory, &mut status);
        }
        Some(status)
    }

    fn plugin(&self, slot: Option<usize>) -> Option<String> {
        self.chain.names().get(slot?).cloned()
    }

    fn report(&mut self, now: Instant) {
        self.shared.listen(&mut self.pulse, now);
        let Some(status) = self.status() else {
            return;
        };
        let missed = status.missed + status.overflows;
        let passed = |at: Instant| now.duration_since(at) >= MEASURE;
        if missed > self.missed.quanta && self.missed.at.is_none_or(passed) {
            self.tell(Event::Missed {
                quanta: missed - self.missed.quanta,
            });
            self.missed = Missed {
                quanta: missed,
                at: Some(now),
            };
        }
        let took = now.duration_since(self.measured.at);
        if took >= MEASURE {
            let processing = status.processing_time;
            let worked = processing.saturating_sub(self.measured.processing);
            self.measured.load = worked.as_secs_f64() / took.as_secs_f64();
            self.measured.processing = processing;
            self.measured.at = now;
            if let Some(cpu) = self.chain.inner.helper_monitor().cpu_time() {
                self.measured.cpu = cpu;
            }
        }
        *lock(&self.tells.status) = Status {
            process: self.again.is_none().then(|| self.chain.process_id()),
            resting: now < self.resume,
            latency: self.shared.latency.load(Ordering::Relaxed),
            quanta: status.callbacks,
            done: status.completions,
            missed,
            late: status.late,
            dry: self.shared.dry.load(Ordering::Relaxed),
            load: self.measured.load,
            longest: status.longest_processing,
            cpu: self.measured.before + self.measured.cpu,
        };
    }
}

/// Quanta that were refused, or came back as something that cannot be heard.
fn unusable(status: &RealtimeStatus) -> u64 {
    status.failures + status.non_finite_outputs
}

/// What an error in a running process means for its chain.
fn kind(error: &plughost::Error) -> Failure {
    match error {
        plughost::Error::Crashed { .. } => Failure::Crashed,
        plughost::Error::TimedOut { .. } => Failure::Hung,
        _ => Failure::Unusable,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_error_is_called_what_it_is() {
        let crashed = plughost::Error::Crashed {
            slot: Some(0),
            status: None,
        };
        assert_eq!(kind(&crashed), Failure::Crashed);
        let hung = plughost::Error::TimedOut { slot: Some(0) };
        assert_eq!(kind(&hung), Failure::Hung);
        assert_eq!(kind(&plughost::Error::Protocol), Failure::Unusable);
    }

    /// Who hears of an event and asks how it goes then is not told what was before.
    #[test]
    fn the_status_has_the_process_before_its_event_is_told() {
        let (tell, events) = std::sync::mpsc::sync_channel(8);
        let status = Arc::new(Mutex::new(Status::default()));
        let tells = Tells {
            tell,
            status: Arc::clone(&status),
        };
        let failed = |how| Event::Failed {
            how,
            plugin: None,
            reason: String::new(),
            again_in: Duration::ZERO,
        };
        for (event, process) in [
            (
                Event::Started {
                    process: 7,
                    latency: 3,
                },
                Some(7),
            ),
            (failed(Failure::TooSlow), Some(7)),
            (failed(Failure::Crashed), None),
            (Event::Back { process: 8 }, Some(8)),
            (Event::Missed { quanta: 1 }, Some(8)),
        ] {
            std::thread::scope(|scope| {
                let held = lock(&status);
                scope.spawn(|| tells.tell(event.clone()));
                let soon = Duration::from_millis(50);
                assert!(events.recv_timeout(soon).is_err(), "{event} comes first");
                drop(held);
                assert_eq!(events.recv().expect("it is told"), event);
                assert_eq!(lock(&status).process, process, "{event}");
                let rests = matches!(
                    event,
                    Event::Failed {
                        how: Failure::TooSlow,
                        ..
                    }
                );
                assert_eq!(lock(&status).resting, rests, "{event}");
            });
        }
        assert_eq!(lock(&status).latency, 3);
        tells.tell(Event::LatencyChanged { frames: 5 });
        assert_eq!(lock(&status).latency, 5);
    }

    #[test]
    fn nobody_is_blamed_when_it_may_have_been_either() {
        assert!(differ([Some(1), Some(0)]));
        for known in [
            [Some(1), Some(1)],
            [Some(1), None],
            [None, Some(1)],
            [None; 2],
        ] {
            assert!(!differ(known), "{known:?}");
        }
    }
}
