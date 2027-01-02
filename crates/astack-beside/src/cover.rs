//! What is heard of something that computes beside the sound: its sound while it
//! is there, and while it is not, the dry sound from the same place in time.

/// The squares of the samples of a piece of sound, before the device and behind
/// it: of the same moment, however long it is on its way through.
pub type Energy = [f64; 2];

/// The past of one channel, to play it later. Before it there is silence.
struct Line {
    ring: Vec<f64>,
    /// Where the next sample goes.
    end: usize,
    /// How many samples there are; those further back are older than the past.
    held: usize,
    /// So many of the next ones are not sound yet, and older than the past too.
    empty: usize,
}

impl Line {
    fn push(&mut self, sound: &[f64]) {
        for &sample in sound {
            self.ring[self.end] = sample;
            self.end = (self.end + 1) % self.ring.len();
        }
        let empty = self.empty.min(sound.len());
        self.empty -= empty;
        self.held = (self.held + sound.len() - empty).min(self.ring.len());
    }

    /// The sample that came `back` frames before the next one to come.
    fn back(&self, back: usize) -> f64 {
        if back > self.held {
            return 0.0;
        }
        let length = self.ring.len();
        self.ring[(self.end + length - back) % length]
    }
}

/// Chooses between the two sounds quantum by quantum. Every change takes one
/// quantum, so that nothing clicks. For whoever makes a
/// [`Beside`](astack_core::Beside) of their own; an [`Aside`](crate::Aside) and
/// the chains of `astack-host` have it in them.
///
/// What stands beside is called the plug-ins here. All slices of one call have
/// the same length.
pub struct Cover {
    past: [Line; 2],
    /// The last sample heard.
    last: [f64; 2],
    /// The last quantum ended with the plug-ins' sound.
    wet: bool,
    /// What the dry sound is multiplied by where it stands in for the plug-ins,
    /// and what it was at the end of the last quantum.
    level: f64,
    was: f64,
}

impl Cover {
    /// For delays up to `longest` frames. It begins with the plug-ins' sound.
    #[must_use]
    pub fn new(longest: usize) -> Self {
        let line = || Line {
            // One more than the longest delay, for the sample before the first.
            ring: vec![0.0; longest + 1],
            end: 0,
            held: 0,
            empty: 0,
        };
        Self {
            past: [line(), line()],
            last: [0.0; 2],
            wet: true,
            level: 1.0,
            was: 1.0,
        }
    }

    /// From now on the dry sound stands in for the plug-ins at this level. Where
    /// it is wanted, they being switched off, it is heard as it is.
    pub fn stand_in_at(&mut self, level: f64) {
        self.level = level;
    }

    /// Forgets the sound before now. There is silence until the next sound had
    /// its time to get through, whatever the plug-ins still have from before.
    /// `empty` frames of the next quantum come before that sound.
    pub fn restart(&mut self, empty: usize) {
        // The rings are long. What is in them stays, out of reach.
        for past in &mut self.past {
            (past.held, past.empty) = (0, empty);
        }
        self.last = [0.0; 2];
        self.wet = true;
    }

    /// Goes on where `before` was, with its past and what was heard last, but at
    /// a level of its own.
    pub(crate) fn follow(&mut self, before: &mut Self) {
        std::mem::swap(self, before);
        std::mem::swap(&mut self.level, &mut before.level);
    }

    /// Takes the sound that comes in.
    pub fn push(&mut self, coming: [&[f64]; 2]) {
        for (past, coming) in self.past.iter_mut().zip(coming) {
            past.push(coming);
        }
    }

    /// [`push`](Self::push) and [`hear`](Self::hear) in one.
    pub fn play<S: Copy + Into<f64>>(
        &mut self,
        coming: [&[f64]; 2],
        plugins: Option<[&[S]; 2]>,
        wanted: bool,
        latency: usize,
        heard: [&mut [f64]; 2],
    ) -> Option<Energy> {
        self.push(coming);
        self.hear(plugins, wanted, latency, heard)
    }

    /// Says what is heard after the sound that came in last. `latency`
    /// is the way through the chain in frames, which the dry sound takes too.
    /// `plugins` is their sound for the quantum to be heard, or `None` when
    /// there is none; `wanted` is false when the dry sound is heard all the
    /// same. What comes back is how strong the dry sound and theirs are, when
    /// only theirs is heard.
    pub fn hear<S: Copy + Into<f64>>(
        &mut self,
        plugins: Option<[&[S]; 2]>,
        wanted: bool,
        latency: usize,
        heard: [&mut [f64]; 2],
    ) -> Option<Energy> {
        let wet = wanted && plugins.is_some();
        let level = if wanted { self.level } else { 1.0 };
        let was = std::mem::replace(&mut self.was, level);
        let mut energy = [0.0; 2];
        for (channel, heard) in heard.into_iter().enumerate() {
            let past = &self.past[channel];
            // How far the last sample was from the dry sound. Without the
            // plug-ins' sound to fade from, this is what fades.
            let step = self.last[channel] - past.back(latency + 1) * level;
            let step = if step.is_finite() { step } else { 0.0 };
            let frames = heard.len();
            for (frame, heard) in heard.iter_mut().enumerate() {
                let back = latency.saturating_sub(frame);
                if back > past.held {
                    *heard = 0.0;
                    continue;
                }
                let dry = past.back(back);
                let share = (frame + 1) as f64 / frames as f64;
                *heard = match plugins {
                    Some(sound) => {
                        let sound: f64 = sound[channel][frame].into();
                        match (self.wet, wet) {
                            (true, true) => {
                                for (sum, sample) in energy.iter_mut().zip([dry, sound]) {
                                    *sum += sample * sample;
                                }
                                sound
                            }
                            // Here they are not wanted, so the level is 1.
                            (true, false) => sound + (dry - sound) * share,
                            (false, true) => dry * was + (sound - dry * was) * share,
                            (false, false) => dry * (was + (1.0 - was) * share),
                        }
                    }
                    None => dry * level + step * (1.0 - share),
                };
            }
            self.last[channel] = heard.last().copied().unwrap_or_default();
        }
        let only_wet = self.wet && wet;
        self.wet = wet;
        only_wet.then_some(energy)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn halves([left, right]: &[Vec<f64>; 2]) -> [&[f64]; 2] {
        [left, right]
    }

    fn halves_mut([left, right]: &mut [Vec<f64>; 2]) -> [&mut [f64]; 2] {
        [left, right]
    }

    const QUANTUM: usize = 4;

    /// A chain that halves the sound, with one frame counted up as the sound.
    struct Rig {
        cover: Cover,
        frame: usize,
        /// What was said of the last quantum.
        energy: Option<Energy>,
    }

    impl Rig {
        fn new() -> Self {
            Self {
                cover: Cover::new(100),
                frame: 0,
                energy: None,
            }
        }

        /// The dry sound at `frame`: a count, so that every sample tells its
        /// place.
        fn dry(frame: usize, latency: usize) -> f64 {
            (frame as f64 - latency as f64).max(0.0)
        }

        /// What is heard in the quantum after the one that comes in now, with
        /// the dry sound beside it.
        fn next(
            &mut self,
            there: bool,
            wanted: bool,
            latency: usize,
        ) -> ([f64; QUANTUM], [f64; QUANTUM]) {
            let coming: Vec<f64> = (self.frame..self.frame + QUANTUM)
                .map(|frame| frame as f64)
                .collect();
            self.frame += QUANTUM;
            let dry: [f64; QUANTUM] =
                std::array::from_fn(|frame| Self::dry(self.frame + frame, latency));
            let halved: Vec<f32> = dry.iter().map(|sample| *sample as f32 / 2.0).collect();
            let mut heard = [vec![0.0; QUANTUM], vec![0.0; QUANTUM]];
            self.energy = self.cover.play(
                [&coming, &coming],
                there.then_some([&halved, &halved]),
                wanted,
                latency,
                halves_mut(&mut heard),
            );
            assert_eq!(heard[0], heard[1]);
            (std::array::from_fn(|frame| heard[0][frame]), dry)
        }
    }

    fn half(dry: [f64; QUANTUM]) -> [f64; QUANTUM] {
        dry.map(|sample| sample / 2.0)
    }

    #[test]
    fn the_plug_ins_are_heard_as_they_are_while_they_are_there() {
        let mut rig = Rig::new();
        for _ in 0..5 {
            let (heard, dry) = rig.next(true, true, 6);
            assert_eq!(heard, half(dry));
            // Of both sides, and of the same moment.
            let dry: f64 = dry.iter().map(|sample| 2.0 * sample * sample).sum();
            assert_eq!(rig.energy, Some([dry, dry / 4.0]));
        }
    }

    /// The way back from a dry sound that stood in softer begins where that was.
    #[test]
    fn the_plug_ins_come_back_from_the_level_of_who_stood_in() {
        let mut rig = Rig::new();
        rig.cover.stand_in_at(0.25);
        for _ in 0..3 {
            rig.next(false, true, 6);
        }
        let (heard, dry) = rig.next(true, true, 6);
        let way = [0.25, 0.5, 0.75, 1.0];
        let due = std::array::from_fn(|at| dry[at] * (0.25 + 0.25 * way[at]));
        assert_eq!(heard, due);
    }

    #[test]
    fn without_the_plug_ins_the_last_sample_leads_over_to_the_dry_sound() {
        let mut rig = Rig::new();
        for _ in 0..3 {
            rig.next(true, true, 6);
        }
        // Heard last: frame 15, half of 9, so 4.5 below the dry sound.
        let (heard, dry) = rig.next(false, true, 6);
        assert_eq!(rig.energy, None);
        assert_eq!(dry, [10.0, 11.0, 12.0, 13.0]);
        assert_eq!(
            heard,
            [10.0 - 4.5 * 0.75, 11.0 - 4.5 * 0.5, 12.0 - 4.5 * 0.25, 13.0]
        );
        let (heard, dry) = rig.next(false, true, 6);
        assert_eq!(heard, dry);
        // Back again: from the dry sound to the plug-ins'.
        let (heard, dry) = rig.next(true, true, 6);
        assert_eq!(
            heard,
            [dry[0] * 0.875, dry[1] * 0.75, dry[2] * 0.625, dry[3] * 0.5]
        );
        assert_eq!(rig.energy, None, "both are heard");
        let (heard, dry) = rig.next(true, true, 6);
        assert_eq!(heard, half(dry));
    }

    #[test]
    fn switched_off_the_dry_sound_is_heard_from_the_same_place() {
        let mut rig = Rig::new();
        for _ in 0..3 {
            rig.next(true, true, 6);
        }
        let (heard, dry) = rig.next(true, false, 6);
        assert_eq!(
            heard,
            [dry[0] * 0.625, dry[1] * 0.75, dry[2] * 0.875, dry[3]]
        );
        // Whether the plug-ins are there makes no difference now.
        for there in [true, false, true] {
            let (heard, dry) = rig.next(there, false, 6);
            assert_eq!(heard, dry);
        }
    }

    /// The plug-ins are switched off: that is the dry sound as it is. They are
    /// missing: that is how loud the application wants it then.
    #[test]
    fn where_the_dry_sound_stands_in_it_has_a_level_of_its_own() {
        let mut rig = Rig::new();
        rig.cover.stand_in_at(0.25);
        for _ in 0..3 {
            rig.next(true, true, 6);
        }
        // Heard last: 4.5, where the dry sound would be 9 * 0.25.
        let (heard, dry) = rig.next(false, true, 6);
        let over = [0.75, 0.5, 0.25, 0.0].map(|share| share * (4.5 - 2.25));
        assert_eq!(heard, std::array::from_fn(|i| dry[i] / 4.0 + over[i]));
        let (heard, dry) = rig.next(false, true, 6);
        assert_eq!(heard, dry.map(|sample| sample / 4.0));
        // Back again, from there.
        let (heard, dry) = rig.next(true, true, 6);
        let shares = [0.3125, 0.375, 0.4375, 0.5];
        assert_eq!(heard, std::array::from_fn(|i| dry[i] * shares[i]));
        // Switched off it comes up to what it is, whether they are there or not.
        let (heard, dry) = rig.next(true, false, 6);
        let shares = [0.625, 0.75, 0.875, 1.0];
        assert_eq!(heard, std::array::from_fn(|i| dry[i] * shares[i]));
        rig.next(false, true, 6);
        let (heard, dry) = rig.next(true, false, 6);
        let shares = [0.4375, 0.625, 0.8125, 1.0];
        assert_eq!(heard, std::array::from_fn(|i| dry[i] * shares[i]));
    }

    #[test]
    fn a_longer_way_moves_the_dry_sound_without_a_step() {
        let mut rig = Rig::new();
        for _ in 0..4 {
            rig.next(false, true, 6);
        }
        let (heard, dry) = rig.next(false, true, 10);
        assert_eq!(dry, [10.0, 11.0, 12.0, 13.0]);
        // Heard last: 13, which is now 4 ahead of its place.
        assert_eq!(heard, [13.0, 13.0, 13.0, 13.0]);
        let (heard, dry) = rig.next(false, true, 10);
        assert_eq!(heard, dry);
    }

    #[test]
    fn after_a_restart_only_what_came_since_is_heard() {
        let mut cover = Cover::new(8);
        let quantum = |sample: f64| [vec![sample; QUANTUM], vec![sample; QUANTUM]];
        let plugins = [vec![7.0_f32; QUANTUM], vec![7.0_f32; QUANTUM]];
        // The way through takes six frames, a quantum and a half.
        let play = |cover: &mut Cover, sample: f64, there: bool| {
            let mut heard = quantum(9.0);
            let plugins = there.then_some([&plugins[0][..], &plugins[1][..]]);
            let coming = quantum(sample);
            cover.play(halves(&coming), plugins, true, 6, halves_mut(&mut heard));
            assert_eq!(heard[0], heard[1]);
            heard[0].clone()
        };
        for there in [true, false] {
            for _ in 0..4 {
                play(&mut cover, 1.0, there);
            }
            cover.restart(0);
            // The plug-ins' own sound from before is not heard either.
            let sound = if there { 7.0 } else { 2.0 };
            assert_eq!(play(&mut cover, 2.0, there), [0.0, 0.0, sound, sound]);
            assert_eq!(play(&mut cover, 2.0, there), [sound; QUANTUM]);
            // A chain that takes its turn has three frames of nothing in its
            // first quantum, and they let nothing out.
            cover.restart(3);
            assert_eq!(play(&mut cover, 2.0, there), [0.0; QUANTUM]);
            assert_eq!(play(&mut cover, 2.0, there), [0.0, sound, sound, sound]);
            assert_eq!(play(&mut cover, 2.0, there), [sound; QUANTUM]);
        }
    }

    #[test]
    fn a_sample_that_is_no_number_is_gone_with_its_quantum() {
        let mut cover = Cover::new(8);
        let mut heard = [vec![0.0; 2], vec![0.0; 2]];
        let mut play = |sample: f64| {
            let coming = [vec![sample; 2], vec![sample; 2]];
            cover.play(
                halves(&coming),
                None::<[&[f32]; 2]>,
                true,
                2,
                halves_mut(&mut heard),
            );
            heard[0].clone()
        };
        assert!(play(f64::NAN).iter().all(|sample| sample.is_nan()));
        assert_eq!(play(1.0), [1.0, 1.0]);
    }
}
