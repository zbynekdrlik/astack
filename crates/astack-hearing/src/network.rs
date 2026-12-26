//! The network, DFSMN: eight blocks, each two matrices and a filter over time
//! that sees 19 steps back and 20 ahead. A step is 10 ms.

use crate::mel::BANDS;

/// The numbers, in the order in which `Network::new` reads them.
static WEIGHTS: &[u8] = include_bytes!("../model/fireredvad_aed.bin");

const WIDE: usize = 256;
const NARROW: usize = 128;
/// The blocks after the first.
const BLOCKS: usize = 7;
/// Steps the filter knows: this one, those before it, those after it.
const TAPS: usize = 40;
/// Steps after the one it answers for.
const AHEAD: usize = 20;

pub struct Network {
    mean: Vec<f32>,
    spread: Vec<f32>,
    first: Matrix,
    second: Matrix,
    memory: Memory,
    blocks: Vec<Block>,
    last: Matrix,
    out: Matrix,
}

impl Network {
    pub fn new() -> Self {
        let mut weights = Weights(WEIGHTS);
        Self {
            mean: weights.take(BANDS),
            spread: weights.take(BANDS),
            first: Matrix::new(&mut weights, BANDS, WIDE),
            second: Matrix::new(&mut weights, WIDE, NARROW),
            memory: Memory::new(&mut weights),
            blocks: (0..BLOCKS).map(|_| Block::new(&mut weights)).collect(),
            last: Matrix::new(&mut weights, NARROW, WIDE),
            out: Matrix::new(&mut weights, WIDE, 3),
        }
    }

    /// Takes the bands of a step. Gives how much speech, singing and music there
    /// was 160 steps ago, once so many have been.
    pub fn push(&mut self, mut bands: [f32; BANDS]) -> Option<[f32; 3]> {
        for ((band, mean), spread) in bands.iter_mut().zip(&self.mean).zip(&self.spread) {
            *band = (*band - mean) * spread;
        }
        let wide: [f32; WIDE] = self.first.times(&bands).map(positive);
        let narrow = self.second.times(&wide).map(positive);
        let mut sound = self.memory.push(narrow)?;
        for block in &mut self.blocks {
            sound = block.push(sound)?;
        }
        let wide: [f32; WIDE] = self.last.times(&sound).map(positive);
        Some(self.out.times(&wide).map(|x| 1.0 / (1.0 + (-x).exp())))
    }

    pub fn clear(&mut self) {
        self.memory.clear();
        for block in &mut self.blocks {
            block.clear();
        }
    }
}

fn positive(x: f32) -> f32 {
    x.max(0.0)
}

struct Weights(&'static [u8]);

impl Weights {
    fn take(&mut self, count: usize) -> Vec<f32> {
        let (these, rest) = self.0.split_at(4 * count);
        self.0 = rest;
        let (numbers, _) = these.as_chunks::<4>();
        numbers
            .iter()
            .map(|bytes| f32::from_le_bytes(*bytes))
            .collect()
    }
}

/// `x * matrix + bias`.
struct Matrix {
    /// A row for each number that comes in.
    rows: Vec<f32>,
    bias: Vec<f32>,
}

impl Matrix {
    /// Reads one that makes `out` numbers of `x`, and what it adds to them.
    fn new(weights: &mut Weights, x: usize, out: usize) -> Self {
        Self {
            rows: weights.take(x * out),
            bias: weights.take(out),
        }
    }

    fn without_bias(weights: &mut Weights, x: usize, out: usize) -> Self {
        Self {
            rows: weights.take(x * out),
            bias: vec![0.0; out],
        }
    }

    fn times<const OUT: usize>(&self, x: &[f32]) -> [f32; OUT] {
        let mut sums = [0.0; OUT];
        sums.copy_from_slice(&self.bias);
        let (rows, _) = self.rows.as_chunks::<OUT>();
        for (x, row) in x.iter().zip(rows) {
            for (sum, weight) in sums.iter_mut().zip(row) {
                *sum += x * weight;
            }
        }
        sums
    }
}

/// The filter over time, for each number by itself.
struct Memory {
    /// A row for each tap, the oldest first.
    taps: Vec<[f32; NARROW]>,
    /// The last steps, a ring.
    steps: [[f32; NARROW]; TAPS],
    /// The place of the next step in it, and how many are missing until the
    /// first answer.
    next: usize,
    missing: usize,
}

impl Memory {
    fn new(weights: &mut Weights) -> Self {
        // The file has them for each number, first those back, then those ahead.
        let halves = [
            weights.take(NARROW * TAPS / 2),
            weights.take(NARROW * TAPS / 2),
        ];
        let half = TAPS / 2;
        let tap = |tap: usize| {
            std::array::from_fn(|number| halves[tap / half][number * half + tap % half])
        };
        let mut taps: Vec<[f32; NARROW]> = (0..TAPS).map(tap).collect();
        // What is heard now goes through as it is, too.
        for now in &mut taps[TAPS - 1 - AHEAD] {
            *now += 1.0;
        }
        Self {
            taps,
            steps: [[0.0; NARROW]; TAPS],
            next: 0,
            missing: AHEAD,
        }
    }

    fn push(&mut self, step: [f32; NARROW]) -> Option<[f32; NARROW]> {
        self.steps[self.next] = step;
        self.next = (self.next + 1) % TAPS;
        if self.missing > 0 {
            self.missing -= 1;
            return None;
        }
        let (newer, older) = self.steps.split_at(self.next);
        let mut sums = [0.0; NARROW];
        for (step, taps) in older.iter().chain(newer).zip(&self.taps) {
            for ((sum, x), tap) in sums.iter_mut().zip(step).zip(taps) {
                *sum += x * tap;
            }
        }
        Some(sums)
    }

    fn clear(&mut self) {
        self.steps = [[0.0; NARROW]; TAPS];
        self.missing = AHEAD;
    }
}

struct Block {
    wide: Matrix,
    narrow: Matrix,
    memory: Memory,
    /// What came in, a ring, to be added to what is told of the same step.
    came: [[f32; NARROW]; AHEAD + 1],
    next: usize,
}

impl Block {
    fn new(weights: &mut Weights) -> Self {
        Self {
            wide: Matrix::new(weights, NARROW, WIDE),
            narrow: Matrix::without_bias(weights, WIDE, NARROW),
            memory: Memory::new(weights),
            came: [[0.0; NARROW]; AHEAD + 1],
            next: 0,
        }
    }

    fn push(&mut self, step: [f32; NARROW]) -> Option<[f32; NARROW]> {
        let wide: [f32; WIDE] = self.wide.times(&step).map(positive);
        self.came[self.next] = step;
        self.next = (self.next + 1) % self.came.len();
        let mut told = self.memory.push(self.narrow.times(&wide))?;
        for (told, came) in told.iter_mut().zip(&self.came[self.next]) {
            *told += came;
        }
        Some(told)
    }

    fn clear(&mut self) {
        self.memory.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_number_of_the_file_is_used() {
        let matrices = (BANDS + 1) * WIDE + (WIDE + 1) * NARROW;
        let block = (NARROW + 1) * WIDE + WIDE * NARROW;
        let filters = (1 + BLOCKS) * TAPS * NARROW;
        let end = (NARROW + 1) * WIDE + (WIDE + 1) * 3;
        let all = 2 * BANDS + matrices + BLOCKS * block + filters + end;
        assert_eq!(WEIGHTS.len(), 4 * all);
    }

    /// The bands of a sound and what the original makes of them, step by step:
    /// `tests/data/README.md`.
    #[test]
    fn it_says_what_the_original_says() {
        let mut bands = Weights(include_bytes!("../tests/data/bands.f32"));
        let mut said = Weights(include_bytes!("../tests/data/said.f32"));
        let mut network = Network::new();
        for _ in 0..2 {
            let steps = bands.0.len() / 4 / BANDS;
            let (from_bands, from_said) = (bands.0, said.0);
            let mut told = 0;
            for step in 0..steps {
                let these = bands.take(BANDS).try_into().unwrap();
                let Some(answer) = network.push(these) else {
                    assert!(step < 160, "nothing at step {step}");
                    continue;
                };
                assert!(step >= 160);
                told += 1;
                for (is, wanted) in answer.iter().zip(said.take(3)) {
                    assert!((is - wanted).abs() < 2e-5, "{is}, not {wanted}, at {step}");
                }
            }
            assert_eq!(told, steps - 160);
            // Once more, as if nothing had been.
            network.clear();
            (bands.0, said.0) = (from_bands, from_said);
        }
    }
}
