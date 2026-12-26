//! Brings what the network hears to the level it knows. It was taught with
//! finished recordings; 40 dB softer it misses every second word.

/// The gain is decided each 10 ms, by the energy of the last 400.
const STEP: usize = 160;
const STEPS: usize = 40;
/// What is softer is a pause and changes nothing, in dB of full scale.
const PAUSE: f32 = -70.0;
/// The level it goes for, and the most it lifts or lowers, in dB.
const LEVEL: f32 = -20.0;
const MOST: f32 = 50.0;
/// Steps for two thirds of the way to a louder and to a softer sound: half a
/// second and ten, so that it does not follow the words.
const LOUDER: f32 = 50.0;
const SOFTER: f32 = 1_000.0;

pub struct Level {
    /// The energy of the last steps, a ring, and how many there were.
    steps: [f32; STEPS],
    count: usize,
    /// The energy of this step so far, and its samples.
    energy: f32,
    samples: usize,
    /// How loud the sound is, in dB; nothing before the first.
    level: Option<f32>,
    gain: f32,
}

impl Level {
    pub fn new() -> Self {
        Self {
            steps: [0.0; STEPS],
            count: 0,
            energy: 0.0,
            samples: 0,
            level: None,
            gain: 1.0,
        }
    }

    /// Takes a sample at 16 kHz and gives it as the network is to hear it.
    pub fn push(&mut self, sample: f32) -> f32 {
        self.energy += sample * sample;
        self.samples += 1;
        if self.samples == STEP {
            self.decide();
        }
        (sample * self.gain).clamp(-1.0, 1.0)
    }

    pub fn clear(&mut self) {
        *self = Self::new();
    }

    fn decide(&mut self) {
        self.steps[self.count % STEPS] = self.energy;
        self.count += 1;
        (self.energy, self.samples) = (0.0, 0);
        let heard = STEP * self.count.min(STEPS);
        let now = 10.0 * (self.steps.iter().sum::<f32>() / heard as f32).log10();
        if now < PAUSE {
            return;
        }
        let level = self.level.map_or(now, |level| {
            let slow = if now > level { LOUDER } else { SOFTER };
            level + (now - level) / slow
        });
        self.level = Some(level);
        let gain = (LEVEL - level).clamp(-MOST, MOST);
        self.gain = 10_f32.powf(gain / 20.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The gain in dB after so many seconds of a sound that is `level` dB loud.
    fn after(it: &mut Level, seconds: f32, level: f32) -> f32 {
        let sample = 10_f32.powf(level / 20.0);
        for _ in 0..(seconds * 16_000.0) as usize {
            it.push(sample);
        }
        20.0 * it.gain.log10()
    }

    #[track_caller]
    fn is(gain: f32, wanted: f32) {
        assert!((gain - wanted).abs() < 0.1, "{gain} dB, not {wanted}");
    }

    #[test]
    fn it_begins_at_the_level_of_the_first_sound() {
        for (level, gain) in [(-60.0, 40.0), (-20.0, 0.0), (6.0, -26.0)] {
            is(after(&mut Level::new(), 0.01, level), gain);
            is(after(&mut Level::new(), 5.0, level), gain);
        }
    }

    #[test]
    fn it_goes_down_fast_and_up_slowly() {
        let mut it = Level::new();
        after(&mut it, 5.0, -40.0);
        // Two thirds of 20 dB, a little later as it hears 400 ms.
        let fast = after(&mut it, 0.6, -20.0);
        assert!((4.0..9.0).contains(&fast), "{fast}");
        is(after(&mut it, 5.0, -20.0), 0.0);
        let slow = after(&mut it, 10.4, -40.0);
        is(slow, 20.0 * (1.0 - (-1.0_f32).exp()));
    }

    #[test]
    fn a_pause_changes_nothing() {
        let mut it = Level::new();
        is(after(&mut it, 1.0, -90.0), 0.0);
        after(&mut it, 1.0, -40.0);
        // What is left of the sound in the 400 ms goes down a little way.
        let gain = after(&mut it, 1.0, -90.0);
        assert!((20.0..23.0).contains(&gain), "{gain}");
        assert_eq!(after(&mut it, 60.0, -90.0), gain);
        let edge = after(&mut it, 60.0, -69.9);
        assert!(edge > gain + 20.0, "{edge}");
    }

    #[test]
    fn it_has_an_end_both_ways() {
        // Nothing is as loud as this, but the end is there.
        is(after(&mut Level::new(), 1.0, 40.0), -50.0);
        is(after(&mut Level::new(), 1.0, -69.9), 49.9);
        let mut it = Level::new();
        after(&mut it, 1.0, -20.0);
        assert_eq!(
            (it.push(0.5), it.push(3.0), it.push(-3.0)),
            (0.5 * it.gain, 1.0, -1.0)
        );
    }

    #[test]
    fn it_forgets() {
        let mut it = Level::new();
        after(&mut it, 1.005, -50.0);
        it.clear();
        is(after(&mut it, 0.01, -30.0), 10.0);
    }
}
