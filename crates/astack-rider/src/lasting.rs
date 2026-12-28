//! The loudness of the last seconds of one kind of sound.

/// What is ten times softer (10 LU) than the mean is a gap between words.
const GAP: f64 = 0.1;
/// The loudnesses of the last `N` seconds, in LUFS. Asked only after the first.
#[derive(Clone, Copy)]
pub struct Lasting<const N: usize> {
    row: [f64; N],
    count: usize,
}

impl<const N: usize> Lasting<N> {
    pub fn new() -> Self {
        Self {
            row: [0.0; N],
            count: 0,
        }
    }

    pub fn clear(&mut self) {
        self.count = 0;
    }

    /// Forgets all but the newest, so many.
    pub fn keep(&mut self, seconds: u32) {
        self.count = self.count.min(seconds as usize);
    }

    pub fn push(&mut self, loudness: f64) {
        self.row.rotate_right(1);
        if let Some(newest) = self.row.first_mut() {
            *newest = loudness;
        }
        self.count = (self.count + 1).min(N);
    }

    /// The newest first.
    fn seconds(&self) -> impl Iterator<Item = f64> {
        self.row.iter().copied().take(self.count)
    }

    /// How loud somebody spoke in the newest seconds, so many: the gaps between
    /// the words left out, and nothing counted for more than `most` LUFS.
    pub fn speech(&self, seconds: u32, most: f64) -> f64 {
        let newest = || self.seconds().take(seconds as usize);
        let words = || newest().map(|loudness| energy(loudness.min(most)));
        let gap = GAP * mean(words());
        level(mean(words().filter(|e| *e > gap)))
    }

    /// The middle of the newest seconds, so many, each as heavy as the next: a
    /// loud one does not outweigh ten soft ones.
    pub fn middle(&self, seconds: u32) -> f64 {
        mean(self.seconds().take(seconds as usize))
    }

    /// The loudness that a fifth of the newest seconds reaches, of so many.
    pub fn full(&self, seconds: u32) -> f64 {
        self.reached(4, 5, seconds)
    }

    /// The loudness under which `part` of `parts` of the newest seconds are.
    pub fn reached(&self, part: usize, parts: usize, seconds: u32) -> f64 {
        let mut row = self.row;
        let (heard, _) = row.split_at_mut(self.count.min(seconds as usize));
        heard.sort_unstable_by(f64::total_cmp);
        let at = heard.len() * part / parts;
        heard.get(at).copied().unwrap_or(f64::NEG_INFINITY)
    }

    /// The mean of the newest seconds, so many.
    pub fn newest(&self, seconds: u32) -> f64 {
        level(mean(self.seconds().take(seconds as usize).map(energy)))
    }
}

fn mean(energies: impl Iterator<Item = f64>) -> f64 {
    let (sum, count) = energies.fold((0.0, 0.0), |(sum, count), e| (sum + e, count + 1.0));
    sum / count
}

fn energy(loudness: f64) -> f64 {
    10_f64.powf(loudness / 10.0)
}

fn level(energy: f64) -> f64 {
    10.0 * energy.log10()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with<const N: usize>(loudnesses: &[f64]) -> Lasting<N> {
        let mut it = Lasting::new();
        loudnesses.iter().for_each(|loudness| it.push(*loudness));
        it
    }

    #[track_caller]
    fn is(loudness: f64, wanted: f64) {
        assert!((loudness - wanted).abs() < 1e-9, "{loudness}, not {wanted}");
    }

    #[test]
    fn a_gap_does_not_count_and_a_soft_word_does() {
        is(with::<9>(&[-20.0]).speech(99, 0.0), -20.0);
        is(with::<9>(&[-20.0, -20.0, -34.0]).speech(99, 0.0), -20.0);
        let soft = with::<9>(&[-20.0, -20.0, -28.0]).speech(99, 0.0);
        is(soft, level((0.02 + energy(-28.0)) / 3.0));
        // A shout counts for no more than it may.
        let shout = with::<9>(&[-30.0, -30.0, -30.0, -10.0]).speech(99, -24.0);
        is(shout, level((3.0 * energy(-30.0) + energy(-24.0)) / 4.0));
        is(with::<9>(&[-9.0, -20.0, -20.0]).speech(2, 0.0), -20.0);
        is(with::<9>(&[0.0, level(1.0 / 19.0)]).speech(99, 0.0), 0.0);
        // Where nothing is heard nobody speaks.
        assert!(with::<9>(&[f64::NEG_INFINITY]).speech(99, 0.0).is_nan());
    }

    #[test]
    fn a_fifth_is_as_loud_as_the_full_passages() {
        is(with::<10>(&[-9.0]).full(99), -9.0);
        is(with::<10>(&[-9.0, -30.0]).full(99), -9.0);
        let ten: Vec<f64> = (1..=10).map(|n| -f64::from(n)).collect();
        is(with::<10>(&ten).full(99), -2.0);
        is(with::<20>(&ten).full(99), -2.0);
        // The newest five are -6 to -10.
        is(with::<20>(&ten).full(5), -6.0);
        assert_eq!(with::<10>(&[]).full(99), f64::NEG_INFINITY);
    }

    #[test]
    fn in_the_middle_each_second_weighs_the_same() {
        is(with::<9>(&[-10.0, -30.0, -30.0, -30.0]).middle(99), -25.0);
        is(with::<9>(&[-10.0, -20.0, -30.0]).middle(2), -25.0);
        is(with::<2>(&[-10.0, -30.0, -20.0]).middle(99), -25.0);
    }

    #[test]
    fn only_the_last_seconds_count() {
        is(with::<2>(&[-1.0, -20.0, -20.0]).speech(99, 0.0), -20.0);
        is(with::<2>(&[-1.0, -20.0, -20.0]).full(99), -20.0);
        is(with::<9>(&[-1.0, -20.0, -20.0]).newest(2), -20.0);
        is(with::<9>(&[-20.0]).newest(2), -20.0);
        let mut it = with::<9>(&[-1.0]);
        it.clear();
        it.push(-9.0);
        it.push(-20.0);
        it.keep(2);
        is(it.middle(99), -14.5);
        it.keep(1);
        is(it.speech(99, 0.0), -20.0);
    }
}
