//! What the sound thread tells the others: numbers in atomics, so that nobody
//! waits for anybody.

use std::sync::atomic::{AtomicI64, AtomicU32, AtomicU64, Ordering::Relaxed};

/// The highest level since it was last read, for both sides.
#[derive(Debug, Default)]
pub(crate) struct Peak([AtomicU32; 2]);

impl Peak {
    pub fn add(&self, sides: [f64; 2]) {
        for (kept, new) in self.0.iter().zip(sides) {
            // For numbers that are not negative, the order of the bits is the
            // order of the values.
            kept.fetch_max((new.abs() as f32).to_bits(), Relaxed);
        }
    }

    pub fn take(&self) -> [f64; 2] {
        let take = |kept: &AtomicU32| f64::from(f32::from_bits(kept.swap(0, Relaxed)));
        self.0.each_ref().map(take)
    }
}

/// The lowest gain since it was last read.
#[derive(Debug)]
pub(crate) struct Lowest(AtomicU32);

impl Default for Lowest {
    fn default() -> Self {
        Self(AtomicU32::new(1.0_f32.to_bits()))
    }
}

impl Lowest {
    pub fn add(&self, gain: f64) {
        self.0.fetch_min((gain as f32).to_bits(), Relaxed);
    }

    pub fn take(&self) -> f64 {
        f64::from(f32::from_bits(self.0.swap(1.0_f32.to_bits(), Relaxed)))
    }
}

#[derive(Debug, Default)]
pub(crate) struct DeviceShared {
    /// Frames it adds now.
    pub latency: AtomicU64,
    pub lowest: Lowest,
    /// Blocks that came out of it broken and were silenced.
    pub broken: AtomicU64,
}

#[derive(Debug, Default)]
pub(crate) struct StripShared {
    /// At each of its places, in the order of [`Place`](crate::Place).
    pub peaks: Vec<Peak>,
    pub devices: Vec<DeviceShared>,
    /// Blocks that came in broken and were silenced.
    pub broken: AtomicU64,
    /// Of a player: frames that were not there when they were due, and frames
    /// played or passed over.
    pub dry: AtomicU64,
    pub played: AtomicU64,
}

#[derive(Debug, Default)]
pub(crate) struct OutputShared {
    pub peak: Peak,
    /// Of its limiter.
    pub lowest: Lowest,
    /// How many frames after its stamp its sound is heard.
    pub late: AtomicU64,
    /// Frames of the plan that no way needs; less than nothing when the sound is
    /// later than the plan.
    pub room: AtomicI64,
}

#[derive(Debug, Default)]
pub(crate) struct Shared {
    pub strips: Vec<StripShared>,
    pub outputs: Vec<OutputShared>,
    pub blocks: AtomicU64,
    /// Frames that a listener did not take in time.
    pub unheard: Vec<AtomicU64>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_peak_and_a_lowest_gain_are_kept_until_they_are_read() {
        let peak = Peak::default();
        peak.add([0.5, -0.25]);
        peak.add([-0.75, 0.125]);
        assert_eq!(peak.take(), [0.75, 0.25]);
        assert_eq!(peak.take(), [0.0, 0.0]);
        let lowest = Lowest::default();
        lowest.add(0.5);
        lowest.add(0.75);
        assert_eq!(lowest.take(), 0.5);
        assert_eq!(lowest.take(), 1.0);
    }
}
