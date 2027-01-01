//! Something a path's sound runs through.

use std::time::Instant;

use crate::SettingError;

/// Something a path's sound runs through: a device of ours or a chain of
/// plug-ins. It lives in the sound thread; whoever controls it from another
/// thread does so without a lock.
pub trait Insert: Send {
    /// Frames of delay it adds now. The mixer waits that much less in front of
    /// it. When the delay changes while it runs, the path is out of its place
    /// for about the new delay and then right again: sound that is on its way
    /// already cannot be hurried.
    fn latency(&self) -> usize;

    /// Runs one block through it, in place. `key` is the sound that steers it
    /// when another path does (a ducking gate), and empty otherwise. All
    /// slices that are not empty have the same length, which may change from
    /// call to call up to the block the mixer was made for.
    fn process(&mut self, sound: [&mut [f64]; 2], key: [&[f64]; 2]);

    /// The media time at which the next block is in the stream when it has come
    /// through here, for what changes at a moment ([`Choice`](crate::Choice)).
    /// Told before every block. Who is never told changes everything at once.
    fn heard_at(&mut self, _time: u64) {}

    /// Forgets all sound it holds: what comes next does not follow on what
    /// came before (a long hole, a clock that was set). Afterwards it gives
    /// silence for as long as [`Insert::latency`] says, as at the start. The
    /// level it has come to may stay.
    fn restart(&mut self);
}

/// A device that is set by one value of settings, from another thread: a mixer
/// hands them to the sound thread together with all else that changes then.
pub trait Adjust: Insert {
    type Settings: Clone + Send + Sync + 'static;

    /// # Errors
    ///
    /// Fails for settings that the device cannot have.
    fn check(settings: &Self::Settings) -> Result<(), SettingError>;

    /// Works by `settings` from the next frame on, or, when it is not `on`, lets
    /// the sound through as it is, as late as before. They were checked;
    /// impossible ones change nothing.
    fn adjust(&mut self, settings: &Self::Settings, on: bool);

    /// The lowest gain it gave to the sound since the last call, without what it
    /// changes the level by behind that; one when it lowered nothing.
    fn take_lowest(&mut self) -> f64 {
        1.0
    }
}

/// Something that computes beside the sound thread, as plug-ins in a process of
/// their own: a block is handed over and taken later. So several of them compute
/// at once when all are handed their blocks first.
pub trait Beside: Send {
    /// Frames of delay it adds now.
    fn latency(&self) -> usize;

    /// Hands the next block over and does not wait. `key` is as with
    /// [`Insert::process`].
    fn hand(&mut self, sound: [&[f64]; 2], key: [&[f64]; 2]);

    /// Waits for that block, no longer than until the moment `until`, and gives
    /// what came of it. Something has to be heard in any case.
    fn take(&mut self, heard: [&mut [f64]; 2], until: Instant);

    /// As [`Insert::restart`].
    fn restart(&mut self);
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Wire;

    impl Insert for Wire {
        fn latency(&self) -> usize {
            0
        }
        fn process(&mut self, _: [&mut [f64]; 2], _: [&[f64]; 2]) {}
        fn restart(&mut self) {}
    }

    impl Adjust for Wire {
        type Settings = ();
        fn check((): &()) -> Result<(), SettingError> {
            Ok(())
        }
        fn adjust(&mut self, (): &(), _: bool) {}
    }

    /// A mixer calls all of these, whatever a device says of itself.
    #[test]
    fn who_says_no_more_than_it_must_lowers_nothing_and_has_no_moment() {
        assert!(Wire::check(&()).is_ok());
        let mut wire = Wire;
        wire.adjust(&(), true);
        wire.heard_at(480);
        let (mut left, mut right) = ([0.5, -0.5], [0.25, 1.0]);
        wire.process([&mut left, &mut right], [&[], &[]]);
        wire.restart();
        assert_eq!((left, right), ([0.5, -0.5], [0.25, 1.0]));
        assert_eq!((wire.latency(), wire.take_lowest()), (0, 1.0));
    }
}
