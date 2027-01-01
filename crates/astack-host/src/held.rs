//! The settings of plug-ins that the program holds ([`Keeper::set`](crate::Keeper::set)):
//! what it wants them to be, for the process that runs and for each one after it.

use std::sync::{Mutex, MutexGuard, PoisonError};

use serde::{Deserialize, Serialize};

use crate::HostError;

/// Which setting of a plug-in is meant.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Which {
    /// By its name, as [`Knob::title`](crate::Knob::title) has it.
    Title(String),
    /// By its number, as [`Knob::id`](crate::Knob::id) has it.
    Number(u64),
}

impl From<&str> for Which {
    fn from(title: &str) -> Self {
        Self::Title(title.into())
    }
}

impl From<String> for Which {
    fn from(title: String) -> Self {
        Self::Title(title)
    }
}

impl From<u64> for Which {
    fn from(number: u64) -> Self {
        Self::Number(number)
    }
}

impl std::fmt::Display for Which {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Title(title) => f.write_str(title),
            Self::Number(number) => write!(f, "number {number}"),
        }
    }
}

/// A plug-in's name, and its settings with number and title.
pub(crate) type Settings = (String, Vec<(u64, String)>);

/// What became of a value that was handed on.
pub(crate) enum Given {
    Yes,
    /// Nobody takes it now.
    Later,
    /// The plug-in does not, for this reason.
    Never(String),
}

/// A value that is not held any more, as it cannot be.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Lost {
    pub(crate) slot: usize,
    pub(crate) which: Which,
    pub(crate) reason: String,
}

#[derive(Default)]
pub(crate) struct Held(Mutex<Values>);

#[derive(Default)]
struct Values {
    /// Of each plug-in, as soon as they were loaded.
    settings: Vec<Settings>,
    /// The one set last is the last.
    values: Vec<Value>,
    /// How many were set up to now.
    count: u64,
}

struct Value {
    slot: usize,
    which: Which,
    /// Known with the settings.
    id: Option<u64>,
    at: f64,
    /// Its place among all that were set.
    nth: u64,
    /// The process that runs has it.
    is_given: bool,
}

impl Values {
    /// The number of the setting that is meant. `None` as long as nobody knows.
    fn find(&self, slot: usize, which: &Which) -> Result<Option<u64>, HostError> {
        let Some((name, settings)) = self.settings.get(slot) else {
            return Ok(None);
        };
        let is_it = |(id, title): &&(u64, String)| match which {
            Which::Title(wanted) => title == wanted,
            Which::Number(wanted) => id == wanted,
        };
        let mut found = settings.iter().filter(is_it);
        match (found.next(), found.next()) {
            (None, _) => Err(HostError::NoSetting {
                name: name.clone(),
                setting: which.to_string(),
            }),
            (Some(_), Some(_)) => Err(HostError::ManySettings {
                name: name.clone(),
                title: which.to_string(),
            }),
            (Some((id, _)), None) => Ok(Some(*id)),
        }
    }
}

impl Held {
    fn lock(&self) -> MutexGuard<'_, Values> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Other plug-ins run from now on, which have none of the values yet. Those
    /// for settings that they do not have are lost.
    pub(crate) fn begin(&self, settings: Vec<Settings>) -> Vec<Lost> {
        let mut all = self.lock();
        all.settings = settings;
        let mut lost = Vec::new();
        for mut value in std::mem::take(&mut all.values) {
            match all.find(value.slot, &value.which) {
                Ok(id) => {
                    (value.id, value.is_given) = (id, false);
                    // Once by its title and once by its number: the newer one.
                    (all.values).retain(|other| (other.slot, other.id) != (value.slot, id));
                    all.values.push(value);
                }
                Err(error) => lost.push(Lost {
                    slot: value.slot,
                    which: value.which,
                    reason: error.to_string(),
                }),
            }
        }
        lost
    }

    /// As [`begin`](Self::begin), when nobody could ask for the settings.
    pub(crate) fn begin_again(&self) {
        for value in &mut self.lock().values {
            value.is_given = false;
        }
    }

    pub(crate) fn settings(&self) -> Vec<Settings> {
        self.lock().settings.clone()
    }

    pub(crate) fn set(&self, slot: usize, which: Which, at: f64) -> Result<(), HostError> {
        if !(0.0..=1.0).contains(&at) {
            let problem = format!("a setting goes from 0 to 1, and not to {at}");
            return Err(HostError::Plugin(problem));
        }
        let mut all = self.lock();
        let id = all.find(slot, &which)?;
        let is_same = |value: &Value| {
            value.slot == slot && (value.which == which || (id.is_some() && value.id == id))
        };
        all.values.retain(|value| !is_same(value));
        all.count += 1;
        let nth = all.count;
        all.values.push(Value {
            slot,
            which,
            id,
            at,
            nth,
            is_given: false,
        });
        Ok(())
    }

    /// How many were set up to now, for [`forget`](Self::forget).
    pub(crate) fn count(&self) -> u64 {
        self.lock().count
    }

    /// Somebody wanted to turn this setting after the first `count` were set. Done,
    /// that is the newer will. What is held for it all the same is given again, as
    /// the plug-in may have been turned after it got that.
    pub(crate) fn turned(&self, slot: usize, id: u64, count: u64, is_done: bool) {
        let is_it = |value: &Value| value.slot == slot && value.id == Some(id);
        let mut all = self.lock();
        (all.values).retain(|value| !is_it(value) || !is_done || value.nth > count);
        for value in all.values.iter_mut().filter(|value| is_it(value)) {
            value.is_given = false;
        }
    }

    /// What is held, for a process that is started elsewhere.
    pub(crate) fn values(&self) -> Vec<(usize, Which, f64)> {
        let all = self.lock();
        let values = all.values.iter();
        values
            .map(|value| (value.slot, value.which.clone(), value.at))
            .collect()
    }

    /// A process elsewhere told that it does not take `setting`.
    pub(crate) fn refused(&self, slot: usize, setting: &str) {
        let is_it = |value: &Value| value.slot == slot && value.which.to_string() == setting;
        self.lock().values.retain(|value| !is_it(value));
    }

    /// Whether the plug-ins that run lack a value.
    pub(crate) fn has_more(&self) -> bool {
        self.next().is_some()
    }

    fn next(&self) -> Option<(usize, Option<u64>, Which, f64, u64)> {
        let all = self.lock();
        let value = all.values.iter().find(|value| !value.is_given)?;
        Some((
            value.slot,
            value.id,
            value.which.clone(),
            value.at,
            value.nth,
        ))
    }

    /// Hands on by `give` what the plug-ins lack, in the order in which it was
    /// set. Nobody who sets something waits for that. The number is missing when
    /// nobody could ask the plug-in for its settings.
    pub(crate) fn give(
        &self,
        mut give: impl FnMut(usize, Option<u64>, &Which, f64) -> Given,
    ) -> Vec<Lost> {
        let mut lost = Vec::new();
        while let Some((slot, id, which, at, nth)) = self.next() {
            let given = give(slot, id, &which, at);
            if matches!(given, Given::Later) {
                break;
            }
            let mut all = self.lock();
            // A newer one may have taken its place.
            let Some(place) = all.values.iter().position(|value| value.nth == nth) else {
                continue;
            };
            all.values[place].is_given = true;
            if let Given::Never(reason) = given {
                all.values.remove(place);
                lost.push(Lost {
                    slot,
                    which,
                    reason,
                });
            }
        }
        lost
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings(titles: &[&str]) -> Vec<Settings> {
        let titles = titles.iter().zip(10..);
        vec![(
            "one".into(),
            titles.map(|(title, id)| (id, (*title).into())).collect(),
        )]
    }

    fn known() -> Held {
        let held = Held::default();
        assert_eq!(held.begin(settings(&["Gain", "Muted", "Mix", "Mix"])), []);
        held
    }

    /// What is given now, when the plug-in takes everything.
    fn given(held: &Held) -> Vec<(u64, f64)> {
        let mut given = Vec::new();
        let lost = held.give(|slot, id, _, at| {
            assert_eq!(slot, 0);
            given.push((id.expect("it is known"), at));
            Given::Yes
        });
        assert_eq!(lost, []);
        given
    }

    #[test]
    fn the_newest_value_is_given_once_and_to_each_process() {
        let held = known();
        held.set(0, "Muted".into(), 1.0).unwrap();
        held.set(0, "Gain".into(), 0.25).unwrap();
        // The same one, by its number first.
        held.set(0, 11.into(), 0.75).unwrap();
        held.set(0, "Muted".into(), 0.0).unwrap();
        assert!(held.has_more());
        assert_eq!(given(&held), [(10, 0.25), (11, 0.0)]);
        assert!(!held.has_more());
        assert_eq!(given(&held), []);
        held.set(0, "Muted".into(), 0.5).unwrap();
        assert_eq!(given(&held), [(11, 0.5)]);
        held.begin_again();
        assert_eq!(given(&held), [(10, 0.25), (11, 0.5)]);
        assert_eq!(held.begin(settings(&["Muted", "Gain"])), []);
        // By its title it is found where it is now.
        assert_eq!(given(&held), [(11, 0.25), (10, 0.5)]);
    }

    #[test]
    fn what_a_plug_in_does_not_have_is_said() {
        let held = known();
        let said = |which: Which, at| held.set(0, which, at).unwrap_err().to_string();
        assert_eq!(said("Mute".into(), 1.0), "one has no setting Mute");
        assert_eq!(said(9.into(), 1.0), "one has no setting number 9");
        let many = "one has more than one setting Mix, so it has to be meant by its number";
        assert_eq!(said("Mix".to_string().into(), 1.0), many);
        for at in [-0.1, 1.1, f64::NAN] {
            assert!(said("Gain".into(), at).contains("from 0 to 1"));
        }
        assert!(!held.has_more());
        held.set(0, 13.into(), 1.0).unwrap();
        assert_eq!(given(&held), [(13, 1.0)]);
    }

    #[test]
    fn before_the_plug_ins_are_known_everything_is_taken() {
        let held = Held::default();
        held.set(0, "Muted".into(), 0.5).unwrap();
        held.set(0, "Muted".into(), 1.0).unwrap();
        held.set(0, "Mute".into(), 1.0).unwrap();
        held.set(0, 10.into(), 0.25).unwrap();
        let _ = held.give(|_, id, _, _| {
            assert_eq!(id, None);
            Given::Later
        });
        let lost = Lost {
            slot: 0,
            which: "Mute".into(),
            reason: "one has no setting Mute".into(),
        };
        assert_eq!(held.begin(settings(&["Muted"])), [lost]);
        assert_eq!(held.settings(), settings(&["Muted"]));
        assert_eq!(given(&held), [(10, 0.25)]);
    }

    #[test]
    fn a_hand_after_it_is_the_newer_will() {
        let held = known();
        held.set(0, "Gain".into(), 0.25).unwrap();
        held.set(0, "Muted".into(), 1.0).unwrap();
        let count = held.count();
        held.set(0, "Muted".into(), 0.5).unwrap();
        held.turned(0, 10, count, true);
        assert_eq!(given(&held), [(11, 0.5)]);
        held.turned(1, 11, held.count(), true);
        assert!(!held.has_more());
        // The turn of this one was wanted before the value, and came after it.
        held.turned(0, 11, count, true);
        assert_eq!(given(&held), [(11, 0.5)]);
        // One that nobody knows the end of.
        held.turned(0, 11, held.count(), false);
        assert_eq!(given(&held), [(11, 0.5)]);
        held.turned(0, 11, held.count(), true);
        assert_eq!(held.values(), []);
    }

    #[test]
    fn what_is_refused_elsewhere_is_not_held() {
        let held = known();
        held.set(0, "Gain".into(), 0.25).unwrap();
        held.set(0, 11.into(), 1.0).unwrap();
        held.refused(1, "Gain");
        held.refused(0, "Muted");
        assert_eq!(
            held.values(),
            [(0, "Gain".into(), 0.25), (0, 11.into(), 1.0)]
        );
        held.refused(0, "number 11");
        assert_eq!(held.values(), [(0, "Gain".into(), 0.25)]);
    }

    #[test]
    fn what_nobody_takes_now_is_kept_and_what_is_refused_is_not() {
        let held = known();
        held.set(0, "Gain".into(), 0.25).unwrap();
        held.set(0, "Muted".into(), 1.0).unwrap();
        let mut asked = 0;
        let lost = held.give(|_, _, _, _| {
            asked += 1;
            Given::Later
        });
        assert_eq!((lost, asked), (vec![], 1));
        let lost = held.give(|_, id, _, _| {
            // Somebody sets the other one meanwhile.
            if id == Some(10) {
                held.set(0, "Muted".into(), 0.5).unwrap();
                return Given::Never("nobody may".into());
            }
            Given::Yes
        });
        assert_eq!(lost.len(), 1);
        assert_eq!(
            (&lost[0].which, &*lost[0].reason),
            (&"Gain".into(), "nobody may")
        );
        assert_eq!(held.begin(settings(&["Gain", "Muted"])), []);
        assert_eq!(given(&held), [(11, 0.5)]);
    }

    /// One that is set again while the plug-in takes it is given again.
    #[test]
    fn a_value_that_is_set_while_it_is_given_is_not_lost() {
        let held = known();
        held.set(0, "Gain".into(), 0.25).unwrap();
        let mut given = Vec::new();
        held.give(|_, _, _, at| {
            given.push(at);
            if at < 0.5 {
                held.set(0, "Gain".into(), 0.5).unwrap();
            }
            Given::Yes
        });
        assert_eq!(given, [0.25, 0.5]);
    }
}
