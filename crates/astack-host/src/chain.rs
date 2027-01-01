//! A chain of plug-ins in a process of its own.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use plughost::file::{FileError, WavFormat, WavOptions, render_wav};
use plughost::{
    AudioBusConfig, AudioBusInfo, AudioBusRole, AudioDirection, AudioInputRoute, AudioSource,
    BundleScan, ChainSlot, ChannelAdaptation, HostIdentity, Layout, ParameterEvent, PluginState,
    ProcessMode, ScanControl, ScanOutcome, Scanner, SpawnOptions, StatePurpose, Timeouts,
};

use serde::{Deserialize, Serialize};

use crate::{Room, SavedState, room};

/// A plug-in to load: the file it is installed in, and its settings. Without
/// settings it starts as the maker delivers it.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Plugin {
    pub file: PathBuf,
    pub state: Option<SavedState>,
}

/// What is particular about some of a chain's plug-ins, by their places in it.
#[derive(Clone, Copy, Default)]
pub(crate) struct Places<'a> {
    /// The one that gets a second input.
    pub(crate) key: Option<usize>,
    /// Those that are switched off.
    pub(crate) off: &'a [usize],
    /// What they are expected to call themselves, without their versions;
    /// nothing when they may be whoever they are.
    pub(crate) names: &'a [String],
}

/// Why a chain did not start, and the place of the plug-in, if it is one's.
pub(crate) struct Fault {
    pub(crate) error: HostError,
    pub(crate) slot: Option<usize>,
}

impl Fault {
    fn of(slot: usize) -> impl Fn(HostError) -> Self {
        move |error| Self {
            error,
            slot: Some(slot),
        }
    }
}

impl From<HostError> for Fault {
    fn from(error: HostError) -> Self {
        Self { error, slot: None }
    }
}

impl From<plughost::Error> for Fault {
    fn from(error: plughost::Error) -> Self {
        Self {
            slot: slot(&error),
            error: error.into(),
        }
    }
}

impl From<Fault> for HostError {
    fn from(fault: Fault) -> Self {
        fault.error
    }
}

/// The plug-in an error happened in.
pub(crate) fn slot(error: &plughost::Error) -> Option<usize> {
    match error {
        plughost::Error::Crashed { slot, .. }
        | plughost::Error::TimedOut { slot }
        | plughost::Error::Cancelled { slot }
        | plughost::Error::Operation { slot, .. } => *slot,
        _ => None,
    }
}

/// The sound a chain is loaded for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sound {
    /// Frames a second.
    pub rate: u32,
    /// The most frames in one block.
    pub block: usize,
    /// What the plug-ins are told: that they play live, or that a file is
    /// rendered, where a plug-in may take more time for a better result.
    pub live: bool,
}

/// One setting of a loaded plug-in, as the plug-in itself words it.
#[derive(Clone, Debug, PartialEq)]
pub struct Parameter {
    pub id: u64,
    pub title: String,
    /// The value with its unit, if the plug-in writes it there.
    pub value: String,
    /// Where the value lies in its range, 0 to 1.
    pub at: f64,
    /// The unit by itself. Many plug-ins give none, and write it into the value.
    pub unit: String,
    /// The steps from the least value to the greatest. 0 is none: any value.
    pub steps: u32,
    /// The plug-in lets it be changed while it plays.
    pub automatic: bool,
}

/// One setting as a number, without the plug-in's words for it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Knob {
    pub id: u64,
    pub title: String,
    /// Where the value lies in its range, 0 to 1.
    pub at: f64,
    /// The steps from the least value to the greatest. 0 is none: any value.
    pub steps: u32,
    /// The plug-in lets it be changed while it plays.
    pub automatic: bool,
}

impl Knob {
    /// Whether it is the switch with which the plug-in learns. All of those of
    /// the stream call it so that it begins like this: "Learning On/Off" in one,
    /// "Learn On/Off" in another.
    #[must_use]
    pub fn learns(&self) -> bool {
        self.steps == 1 && self.title.starts_with("Learn")
    }
}

/// What [`Chain::render`] wrote.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rendered {
    pub frames: u64,
    /// Frames a second in the file; [`frames`](Self::frames) counts them.
    pub rate: u32,
    /// Frames of delay the plug-ins added, at the chain's rate, already taken
    /// out of the file.
    pub latency: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, thiserror::Error)]
pub enum HostError {
    #[error("no plug-in can be loaded from {}: {reason}", .file.display())]
    NoPlugin { file: PathBuf, reason: String },
    #[error("the plug-in in {} is {is}, not {expected}", .file.display())]
    OtherPlugin {
        file: PathBuf,
        is: String,
        expected: String,
    },
    #[error("the settings given to {name} are those of another plug-in")]
    OtherSettings { name: String },
    #[error("the plug-in: {0}")]
    Plugin(String),
    #[error("the sound file: {0}")]
    File(String),
    #[error("the plug-ins delay the sound by {frames} frames, more than can be made up for")]
    TooLong { frames: usize },
    #[error("a thread does not start: {0}")]
    Thread(String),
    #[error("the rack of the plug-ins: {0}")]
    Rack(String),
    #[error("the door to the plug-ins: {0}")]
    Door(String),
    #[error("{name} has no second input")]
    NoKey { name: String },
    #[error("the plug-ins do not run just now")]
    Down,
    /// Their sound goes on.
    #[error("the plug-ins do not answer just now, as while one of them has a dialog open")]
    Busy,
    #[error("{name} has no setting {setting}")]
    NoSetting { name: String, setting: String },
    #[error("{name} has more than one setting {title}, so it has to be meant by its number")]
    ManySettings { name: String, title: String },
    #[error("{name} opened no window that this program knows of")]
    NoWindow { name: String },
}

impl HostError {
    pub(crate) fn thread(error: impl std::fmt::Display) -> Self {
        Self::Thread(error.to_string())
    }

    pub(crate) fn no_place(place: usize) -> Self {
        Self::Plugin(format!("there is none at {place}"))
    }

    pub(crate) fn door(problem: impl std::fmt::Display) -> Self {
        Self::Door(problem.to_string())
    }

    pub(crate) fn rack(problem: impl std::fmt::Display) -> Self {
        Self::Rack(problem.to_string())
    }
}

impl From<plughost::Error> for HostError {
    fn from(error: plughost::Error) -> Self {
        match error {
            plughost::Error::Busy => Self::Busy,
            error => Self::Plugin(whole(&error)),
        }
    }
}

impl From<FileError> for HostError {
    fn from(error: FileError) -> Self {
        let text = whole(&error);
        match error {
            FileError::Render(_) => Self::Plugin(text),
            _ => Self::File(text),
        }
    }
}

/// An error with everything that caused it; plughost's own text is only the
/// headline.
pub(crate) fn whole(error: &dyn std::error::Error) -> String {
    let mut text = error.to_string();
    let mut cause = error.source();
    while let Some(error) = cause {
        text.push_str(": ");
        text.push_str(&error.to_string());
        cause = error.source();
    }
    text
}

/// Why a scan found nothing to load.
fn nothing_found(scan: &BundleScan) -> HostError {
    let reason = match &scan.outcome {
        _ if !scan.path.exists() => "it does not exist".into(),
        ScanOutcome::Found(_) => {
            "the file is a plug-in module, but there is no plug-in in it".into()
        }
        ScanOutcome::UnsupportedArchitecture => "it is made for another kind of computer".into(),
        ScanOutcome::InvalidBundle => "it is not a plug-in".into(),
        ScanOutcome::Failed(failure) => whole(failure),
        ScanOutcome::Crashed(status) => format!("it crashed while it was loaded ({status})"),
        ScanOutcome::TimedOut => {
            "it does not answer; it may be waiting for a click in a window, a licence for example"
                .into()
        }
        other => format!("{other:?}"),
    };
    HostError::NoPlugin {
        file: scan.path.clone(),
        reason,
    }
}

/// The way of the second input of the whole chain to the one of the plug-in at
/// `slot`, called `name`.
fn key_route(
    chain: &mut plughost::Chain,
    slot: usize,
    name: Option<&String>,
) -> Result<AudioInputRoute, HostError> {
    let no_key = |name: &String| HostError::NoKey { name: name.clone() };
    let name = name.ok_or_else(|| no_key(&format!("the plug-in at {slot}")))?;
    let buses = chain.audio_buses(slot)?;
    let is_key = |bus: &&AudioBusInfo| {
        bus.direction == AudioDirection::Input && bus.role == AudioBusRole::Auxiliary
    };
    let bus = buses.iter().find(is_key).ok_or_else(|| no_key(name))?;
    let (layout, adaptation) = if bus.channels == 1 {
        (Layout::Mono, ChannelAdaptation::StereoToMono)
    } else {
        (Layout::Stereo, ChannelAdaptation::Exact)
    };
    let bus = AudioBusConfig::new(bus.id, layout, true);
    Ok(AudioInputRoute::new(bus, AudioSource::External { bus: 1 }).with_adaptation(adaptation))
}

/// Plug-ins in a row, the first one's output feeding the next one.
pub struct Chain {
    pub(crate) inner: plughost::Chain,
    names: Vec<String>,
}

impl Chain {
    /// Starts a process with `plugins` in it, stereo, for `sound`.
    /// `application` is the executable that calls
    /// [`run_if_helper`](crate::run_if_helper).
    ///
    /// # Errors
    ///
    /// Fails when a file holds no plug-in, when the settings are another
    /// plug-in's, and when a plug-in does not load, refuses its settings or
    /// does not run in stereo at that rate.
    pub fn open(application: &Path, plugins: &[Plugin], sound: Sound) -> Result<Self, HostError> {
        Self::open_with(application, plugins, sound, Vec::new())
    }

    /// [`open`](Self::open), with environment variables for the plug-ins'
    /// process besides those of this one.
    ///
    /// # Errors
    ///
    /// As [`open`](Self::open).
    pub fn open_with(
        application: &Path,
        plugins: &[Plugin],
        sound: Sound,
        variables: Vec<(OsString, OsString)>,
    ) -> Result<Self, HostError> {
        let mut options = SpawnOptions::new(HostIdentity::default(), Timeouts::default());
        options.environment = variables;
        let control = ScanControl::default();
        let places = Places::default();
        let chain = Self::spawn(application, plugins, sound, places, &options, &control)?;
        Ok(chain)
    }

    /// [`open_with`](Self::open_with), with the `options` of the start, and where
    /// the plug-ins' process runs. `scan` stops it while it looks into the
    /// files, the canceller of the `options` afterwards.
    pub(crate) fn start(
        application: &Path,
        plugins: &[Plugin],
        sound: Sound,
        places: Places<'_>,
        mut options: SpawnOptions,
        scan: &ScanControl,
        (room, variables): (&Room, &[(OsString, OsString)]),
    ) -> Result<Self, Fault> {
        options.environment = variables.to_vec();
        if !room.is_open() {
            let told = (room::VARIABLE.into(), room.to_variable().into());
            options.environment.push(told);
        }
        Self::spawn(application, plugins, sound, places, &options, scan)
    }

    fn spawn(
        application: &Path,
        plugins: &[Plugin],
        sound: Sound,
        places: Places<'_>,
        options: &SpawnOptions,
        control: &ScanControl,
    ) -> Result<Self, Fault> {
        if let Some(place) = places.off.iter().find(|place| **place >= plugins.len()) {
            return Err(HostError::no_place(*place).into());
        }
        // Sound may be there already beside which it looks into the files. Of the
        // other variables one has the door, which is not for it.
        let mut environment = options.environment.clone();
        environment.retain(|(name, _)| name == room::VARIABLE);
        let scanner = Scanner::without_cache(application).environment(environment);
        let mut slots = Vec::with_capacity(plugins.len());
        let mut names = Vec::with_capacity(plugins.len());
        for (place, plugin) in plugins.iter().enumerate() {
            let fault = Fault::of(place);
            let scan = scanner.inspect_controlled(&plugin.file, control, &|_| {})?;
            let (reference, info) = scan
                .plugins()
                .into_iter()
                .next()
                .ok_or_else(|| fault(nothing_found(&scan)))?;
            if let Some(expected) = places.names.get(place)
                && *expected != info.name
            {
                return Err(fault(HostError::OtherPlugin {
                    file: plugin.file.clone(),
                    is: info.name.clone(),
                    expected: expected.clone(),
                }));
            }
            let slot = ChainSlot::new(reference).with_host_bypass(places.off.contains(&place));
            slots.push(match &plugin.state {
                Some(state) if !state.belongs_to(info.id.class_id().as_str()) => {
                    return Err(fault(HostError::OtherSettings {
                        name: info.name.clone(),
                    }));
                }
                Some(state) => {
                    slot.with_state(PluginState::new(info, state.as_bytes().to_vec(), None))
                }
                None => slot,
            });
            names.push(format!("{} {}", info.name, info.version));
        }
        let mut inner = plughost::Chain::spawn(application, &slots, options)?;
        let outputs = vec![Layout::Stereo; slots.len()];
        let mut config =
            inner.main_bus_config(f64::from(sound.rate), sound.block, Layout::Stereo, &outputs)?;
        if let Some(slot) = places.key {
            let route = key_route(&mut inner, slot, names.get(slot)).map_err(Fault::of(slot))?;
            config.inputs.push(Layout::Stereo);
            config.slots[slot].inputs.push(route);
        }
        if sound.live {
            config.mode = ProcessMode::Realtime;
        }
        inner.prepare_audio(&config)?;
        Ok(Self { inner, names })
    }

    /// The plug-ins' names and versions, in their order.
    #[must_use]
    pub fn names(&self) -> &[String] {
        &self.names
    }

    /// The delay the whole chain adds, in frames, as the plug-ins report it.
    #[must_use]
    pub fn latency(&self) -> u32 {
        self.inner.latency()
    }

    /// The process the plug-ins run in.
    #[must_use]
    pub fn process_id(&self) -> u32 {
        self.inner.helper_monitor().process_id()
    }

    /// The settings of the plug-in at `slot`, as it would be saved now.
    ///
    /// # Errors
    ///
    /// Fails when the plug-in cannot save, or its process is gone.
    pub fn state(&mut self, slot: usize) -> Result<Vec<u8>, HostError> {
        let state = self.inner.save_state(slot, StatePurpose::Project)?;
        Ok(state.component().to_vec())
    }

    /// The settings of the plug-in at `slot` that have a value, in the
    /// plug-in's own words.
    ///
    /// # Errors
    ///
    /// Fails when the plug-in has no words for one of its values, and when its
    /// process is gone.
    pub fn parameters(&mut self, slot: usize) -> Result<Vec<Parameter>, HostError> {
        let mut parameters = Vec::new();
        for (info, value) in self.inner.parameters(slot)? {
            let Some(value) = value else { continue };
            parameters.push(Parameter {
                id: info.id,
                value: self.words(slot, info.id, value)?,
                at: value,
                unit: info.units,
                steps: info.step_count,
                automatic: info.flags.automatable,
                title: info.title,
            });
        }
        Ok(parameters)
    }

    /// The settings of the plug-in at `slot` that have a value, as numbers: one
    /// question for all of them, where [`parameters`](Self::parameters) asks for
    /// every one.
    ///
    /// # Errors
    ///
    /// Fails when the plug-in's process is gone.
    pub fn knobs(&mut self, slot: usize) -> Result<Vec<Knob>, HostError> {
        let knobs = self.inner.parameters(slot)?.into_iter();
        let knobs = knobs.filter_map(|(info, value)| {
            Some(Knob {
                id: info.id,
                title: info.title,
                at: value?,
                steps: info.step_count,
                automatic: info.flags.automatable,
            })
        });
        Ok(knobs.collect())
    }

    /// The plug-in's words for the value that lies at `at` in the range of the
    /// setting `id`, 0 to 1.
    ///
    /// # Errors
    ///
    /// Fails when the plug-in has no words for it, and when its process is gone.
    pub fn words(&mut self, slot: usize, id: u64, at: f64) -> Result<String, HostError> {
        Ok(self.inner.parameter_text(slot, id, at)?)
    }

    /// Changes the setting `id`, as a hand in the plug-in's window would.
    ///
    /// # Errors
    ///
    /// Fails when the plug-in has no such setting or lets nobody change it, and
    /// when its process is gone.
    pub fn set(&mut self, slot: usize, id: u64, at: f64) -> Result<(), HostError> {
        Ok(self.inner.set_parameter(slot, id, at)?)
    }

    /// The settings that changed in the plug-in's window since the last call,
    /// each with its value from 0 to 1. Of two values of one setting only the
    /// newer one is there.
    ///
    /// # Errors
    ///
    /// Fails when the plug-in's process is gone.
    pub fn changes(&mut self, slot: usize) -> Result<Vec<(u64, f64)>, HostError> {
        let events = self.inner.take_parameter_events(slot)?.events;
        let values = events.into_iter().filter_map(|event| match event {
            ParameterEvent::Value { id, normalized } => Some((id, normalized)),
            _ => None,
        });
        Ok(values.collect())
    }

    /// Opens the window of the plug-in at `slot`, without giving it the
    /// keyboard, and gives Windows' handle of it. It opens in front of the
    /// others.
    ///
    /// # Errors
    ///
    /// Fails when the plug-in has no window, and when its process is gone.
    pub fn open_window(&mut self, slot: usize) -> Result<u64, HostError> {
        self.inner.open_editor_without_focus(slot)?;
        if let Some(window) = self.inner.editor_window(slot)? {
            return Ok(window);
        }
        // Nobody could find it, so nobody would close it.
        self.close_window(slot)?;
        Err(self.no_window(slot))
    }

    pub(crate) fn no_window(&self, slot: usize) -> HostError {
        HostError::NoWindow {
            name: self.names.get(slot).cloned().unwrap_or_default(),
        }
    }

    /// Closes it.
    ///
    /// # Errors
    ///
    /// Fails when the plug-in's process is gone.
    pub fn close_window(&mut self, slot: usize) -> Result<(), HostError> {
        Ok(self.inner.close_editor(slot)?)
    }

    /// Runs the WAV file `input` through the chain into `output`, as fast as it
    /// goes, with the plug-ins' delay taken out. `output` has 32-bit float
    /// samples, so nothing above full scale is cut off.
    ///
    /// # Errors
    ///
    /// Fails for a file that cannot be read or written or is not in stereo, and
    /// when a plug-in fails on the way; `output` is then left as it was.
    pub fn render(&mut self, input: &Path, output: &Path) -> Result<Rendered, HostError> {
        let mut options = WavOptions::default();
        options.format = Some(WavFormat::Float32);
        let rendered = render_wav(&mut self.inner, input, output, &options)?;
        Ok(Rendered {
            frames: rendered.frames,
            rate: rendered.sample_rate,
            latency: rendered.latency,
        })
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    /// A file may be looked into beside the sound of other chains.
    #[test]
    fn the_look_into_a_file_has_the_room_of_its_chain_and_nothing_else_of_it() {
        let folder = tempfile::tempdir().expect("a folder");
        let (program, said) = (folder.path().join("home"), folder.path().join("said"));
        // Written by another process: one that this one starts just then would have
        // it open too, and a file that is written cannot be started.
        let text = format!(
            "#!/bin/sh\necho \"$ASTACK_ROOM,$OTHER\" >> '{}'\n",
            said.display()
        );
        let made = std::process::Command::new("sh")
            .args(["-c", r#"printf %s "$1" > "$2" && chmod +x "$2""#, "sh"])
            .args([text.as_ref(), program.as_os_str()])
            .status();
        assert!(made.expect("a shell").success());
        let file = astack_testplug::install(folder.path()).expect("the test plug-in was built");
        let room = Room::new(Some(&[1, 2]), None).expect("they can be there");
        let started = Chain::start(
            &program,
            &[Plugin { file, state: None }],
            Sound {
                rate: 48_000,
                block: 64,
                live: true,
            },
            Places::default(),
            SpawnOptions::new(HostIdentity::default(), Timeouts::default()),
            &ScanControl::default(),
            (&room, &[("OTHER".into(), "x".into())]),
        );
        assert!(started.is_err(), "that is no home of plug-ins");
        let said = std::fs::read_to_string(said).expect("it was started");
        assert_eq!(
            said.lines().next(),
            Some(&*format!("{},", room.to_variable()))
        );
    }
}
