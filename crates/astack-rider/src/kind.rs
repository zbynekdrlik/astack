//! Whether somebody speaks or there is music, believed when it lasts.

use astack_hearing::Heard;

/// Seconds that are looked at together: a second of clear speech has gaps.
const TOGETHER: usize = 5;
/// From here on, on the average, it is there.
const SURE: f32 = 0.5;
/// Another kind has to last so many seconds, and after neither so many.
const LASTS: u32 = 8;
const LASTS_AFTER_NEITHER: u32 = 3;

/// What a sound is taken for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Somebody speaks, also over music.
    Speech,
    /// Somebody sings or a band plays.
    Music,
}

pub struct Judge {
    last: [Heard; TOGETHER],
    kind: Option<Kind>,
    /// For how many seconds something else than `kind` was heard.
    other: u32,
}

impl Judge {
    pub fn new() -> Self {
        let nothing = Heard {
            speech: 0.0,
            singing: 0.0,
            music: 0.0,
        };
        Self {
            last: [nothing; TOGETHER],
            kind: None,
            other: 0,
        }
    }

    pub fn kind(&self) -> Option<Kind> {
        self.kind
    }

    /// The kind, unless the last seconds sound like something else.
    pub fn sure(&self) -> Option<Kind> {
        self.kind.filter(|_| self.other == 0)
    }

    pub fn second(&mut self, heard: Heard) {
        let [_, a, b, c, d] = self.last;
        self.last = [a, b, c, d, heard];
        let now = self.now();
        self.other = if now == self.kind { 0 } else { self.other + 1 };
        let lasts = if self.kind.is_some() {
            LASTS
        } else {
            LASTS_AFTER_NEITHER
        };
        if self.other >= lasts {
            self.kind = now;
            self.other = 0;
        }
    }

    fn now(&self) -> Option<Kind> {
        let mean = |part: fn(&Heard) -> f32| {
            self.last.iter().map(part).sum::<f32>() / self.last.len() as f32
        };
        let (speech, singing) = (mean(|heard| heard.speech), mean(|heard| heard.singing));
        if speech > SURE && speech > singing {
            Some(Kind::Speech)
        } else if singing > SURE || mean(|heard| heard.music) > SURE {
            Some(Kind::Music)
        } else {
            None
        }
    }
}
