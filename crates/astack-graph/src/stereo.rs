//! A stereo buffer, and what is done with a whole one.

pub(crate) struct Stereo {
    left: Box<[f64]>,
    right: Box<[f64]>,
}

impl Stereo {
    pub fn new(frames: usize) -> Self {
        Self {
            left: vec![0.0; frames].into(),
            right: vec![0.0; frames].into(),
        }
    }

    pub fn first(&self, frames: usize) -> [&[f64]; 2] {
        [&self.left, &self.right].map(|side| side.get(..frames).unwrap_or_default())
    }

    pub fn first_mut(&mut self, frames: usize) -> [&mut [f64]; 2] {
        [&mut self.left, &mut self.right].map(|side| side.get_mut(..frames).unwrap_or_default())
    }

    pub fn silence(&mut self, frames: usize) {
        for side in self.first_mut(frames) {
            side.fill(0.0);
        }
    }

    pub fn take(&mut self, from: &Self, frames: usize) {
        for (to, from) in self.first_mut(frames).into_iter().zip(from.first(frames)) {
            to.copy_from_slice(from);
        }
    }
}

/// The highest level of each side.
pub(crate) fn highest(sides: [&[f64]; 2]) -> [f64; 2] {
    sides.map(|side| side.iter().fold(0.0, |peak: f64, x| peak.max(x.abs())))
}

/// The last frames of a sound, as many as a block may have. Of it a block is
/// taken before the one that is computed now goes in, so that it is always as
/// many frames late as that one is long.
pub(crate) struct Past {
    sound: Stereo,
    length: usize,
}

impl Past {
    pub fn new(block: usize) -> Self {
        Self {
            sound: Stereo::new(block),
            length: block,
        }
    }

    /// The last `frames` frames.
    pub fn last(&self, frames: usize) -> [&[f64]; 2] {
        let from = self.length.saturating_sub(frames);
        (self.sound.first(self.length)).map(|side| side.get(from..).unwrap_or_default())
    }

    pub fn silence(&mut self) {
        self.sound.silence(self.length);
    }

    pub fn push(&mut self, new: [&[f64]; 2]) {
        for (side, new) in self.sound.first_mut(self.length).into_iter().zip(new) {
            let new = new.get(..side.len().min(new.len())).unwrap_or_default();
            side.rotate_left(new.len());
            let from = side.len() - new.len();
            if let Some(end) = side.get_mut(from..) {
                end.copy_from_slice(new);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_past_gives_its_last_frames() {
        let mut past = Past::new(4);
        past.push([&[1.0, 2.0, 3.0], &[-1.0, -2.0, -3.0]]);
        assert_eq!(
            past.last(4),
            [&[0.0, 1.0, 2.0, 3.0], &[0.0, -1.0, -2.0, -3.0]]
        );
        past.push([&[4.0, 5.0], &[-4.0, -5.0]]);
        assert_eq!(past.last(2), [&[4.0, 5.0], &[-4.0, -5.0]]);
        assert_eq!(past.last(4)[0], [2.0, 3.0, 4.0, 5.0]);
    }

    #[test]
    fn the_highest_level_is_of_either_sign() {
        assert_eq!(highest([&[0.1, -0.5, 0.2], &[0.3]]), [0.5, 0.3]);
        assert_eq!(highest([&[], &[]]), [0.0, 0.0]);
    }
}
