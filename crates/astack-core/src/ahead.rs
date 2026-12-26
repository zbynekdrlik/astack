//! The wait that a look-ahead needs.

/// Sound that waits a fixed number of frames, so that a level can move before
/// the sound that asks for it is heard.
pub struct Ahead {
    waiting: Box<[(f64, f64)]>,
    at: usize,
}

impl Ahead {
    /// Sound that waits `frames` frames.
    #[must_use]
    pub fn new(frames: usize) -> Self {
        Self {
            waiting: vec![(0.0, 0.0); frames].into(),
            at: 0,
        }
    }

    /// How long it waits.
    #[must_use]
    pub fn frames(&self) -> usize {
        self.waiting.len()
    }

    /// Forgets the sound that waits.
    pub fn clear(&mut self) {
        self.waiting.fill((0.0, 0.0));
    }

    /// Takes a frame and gives the one it lets out.
    pub fn next(&mut self, frame: (f64, f64)) -> (f64, f64) {
        let Some(slot) = self.waiting.get_mut(self.at) else {
            return frame;
        };
        let out = core::mem::replace(slot, frame);
        self.at += 1;
        if self.at == self.waiting.len() {
            self.at = 0;
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sound_waits_as_long_as_it_should() {
        for wait in [0, 1, 5] {
            let mut ahead = Ahead::new(wait);
            assert_eq!(ahead.frames(), wait);
            for k in 0..20 {
                let due = k as f64 - wait as f64;
                let due = if due < 0.0 { 0.0 } else { due + 1.0 };
                assert_eq!(ahead.next((k as f64 + 1.0, -(k as f64) - 1.0)), (due, -due));
            }
        }
    }

    #[test]
    fn it_forgets_the_sound_that_waits() {
        let mut ahead = Ahead::new(2);
        ahead.next((1.0, 2.0));
        ahead.next((3.0, 4.0));
        ahead.clear();
        assert_eq!(ahead.next((5.0, 6.0)), (0.0, 0.0));
        assert_eq!(ahead.next((0.0, 0.0)), (0.0, 0.0));
        assert_eq!(ahead.next((0.0, 0.0)), (5.0, 6.0));
    }
}
