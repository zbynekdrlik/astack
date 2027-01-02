//! What everybody but the sound thread knows of a device beside it.

use std::any::Any;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

/// What both threads write down.
#[derive(Default)]
pub(crate) struct Shared {
    /// The sound's half is gone.
    pub(crate) is_over: AtomicBool,
    pub(crate) blocks: AtomicU64,
    pub(crate) dry: AtomicU64,
    pub(crate) missed: AtomicU64,
    pub(crate) unusable: AtomicU64,
    /// In nanoseconds, as the next one.
    pub(crate) worked: AtomicU64,
    pub(crate) longest: AtomicU64,
    panic: OnceLock<String>,
    pub(crate) refused: OnceLock<String>,
}

impl Shared {
    /// Runs `work` and writes down the words if it panics.
    pub(crate) fn guard(&self, work: impl FnOnce()) {
        if let Err(panic) = catch_unwind(AssertUnwindSafe(work)) {
            // The first one says why, and later ones come of it.
            let _ = self.panic.set(words(&*panic));
        }
    }
}

pub(crate) fn count(word: &AtomicU64) {
    word.fetch_add(1, Ordering::Relaxed);
}

fn words(panic: &(dyn Any + Send)) -> String {
    let fixed = panic.downcast_ref::<&str>().map(|words| (*words).into());
    let words = fixed.or_else(|| panic.downcast_ref::<String>().cloned());
    words.unwrap_or_else(|| "a panic without words".into())
}

/// Tells how a device beside the sound thread does. For any thread but that one.
#[derive(Clone)]
pub struct Watch {
    pub(crate) shared: Arc<Shared>,
}

/// The counts begin with the device.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Look {
    /// Blocks of sound that came in.
    pub blocks: u64,
    /// Those heard without the device, for whatever reason.
    pub dry: u64,
    /// Those it had not finished when they were to be heard.
    pub missed: u64,
    /// Those it gave back with something that is no number. It was restarted
    /// each time.
    pub unusable: u64,
    /// How long it has worked in all.
    pub worked: Duration,
    /// The longest it worked on one block since somebody last looked.
    pub longest: Duration,
    /// It panicked, with these words, and is gone. It does not come back: a
    /// [`Relay`](crate::Relay) takes a new one while the mixer plays.
    pub panic: Option<String>,
    /// Why its thread runs like any other, and not at the
    /// [`Rank`](crate::Rank) that was wanted.
    pub refused: Option<String>,
}

impl Watch {
    #[must_use]
    pub fn look(&self) -> Look {
        let shared = &*self.shared;
        let read = |word: &AtomicU64| word.load(Ordering::Relaxed);
        Look {
            blocks: read(&shared.blocks),
            dry: read(&shared.dry),
            missed: read(&shared.missed),
            unusable: read(&shared.unusable),
            worked: Duration::from_nanos(read(&shared.worked)),
            longest: Duration::from_nanos(shared.longest.swap(0, Ordering::Relaxed)),
            panic: shared.panic.get().cloned(),
            refused: shared.refused.get().cloned(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_words_of_the_first_panic_stay() {
        let cases: [(fn(), &str); 3] = [
            (|| panic!("a plain one"), "a plain one"),
            (|| panic!("one with {}", 7), "one with 7"),
            (|| std::panic::panic_any(7), "a panic without words"),
        ];
        for (work, words) in cases {
            let watch = Watch {
                shared: Arc::default(),
            };
            watch.shared.guard(|| {});
            assert_eq!(watch.look(), Look::default());
            watch.shared.guard(work);
            watch.shared.guard(|| panic!("a later one"));
            assert_eq!(watch.look().panic.as_deref(), Some(words));
        }
    }

    #[test]
    fn the_longest_time_is_the_one_since_the_last_look() {
        let watch = Watch {
            shared: Arc::default(),
        };
        watch.shared.longest.store(1_500, Ordering::Relaxed);
        watch.shared.worked.store(2_500, Ordering::Relaxed);
        assert_eq!(watch.look().longest, Duration::from_nanos(1_500));
        let look = watch.look();
        assert_eq!(look.longest, Duration::ZERO);
        assert_eq!(look.worked, Duration::from_nanos(2_500));
    }
}
