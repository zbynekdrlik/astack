//! When something that was late is heard again.

/// How long plug-ins that were late are left out. Once in a while costs the one
/// block; again within a second costs more each time. As [`Cover`](crate::Cover)
/// it is for whoever makes a [`Beside`](astack_core::Beside) of their own.
pub struct Patience {
    /// The blocks of a second.
    second: usize,
    /// So many blocks were left out the last time, and so many still are.
    rest: usize,
    left: usize,
    /// Blocks heard since.
    well: usize,
}

impl Patience {
    /// The first time that is more than the one block.
    const FIRST: usize = 8;

    /// `second` is how many blocks there are in one.
    #[must_use]
    pub fn new(second: usize) -> Self {
        Self {
            second,
            rest: 0,
            left: 0,
            well: second,
        }
    }

    /// The most blocks it leaves out at once.
    #[must_use]
    pub fn longest(&self) -> usize {
        self.second.max(Self::FIRST)
    }

    /// A block was not there in time.
    pub fn missed(&mut self) {
        // Still late, not late again.
        if self.left > 0 {
            self.left = self.rest;
            return;
        }
        self.rest = if self.well >= self.second {
            0
        } else {
            (2 * self.rest).clamp(Self::FIRST, self.longest())
        };
        (self.left, self.well) = (self.rest, 0);
    }

    /// A block came in time: whether it is heard.
    #[must_use]
    pub fn came(&mut self) -> bool {
        let is_heard = self.left == 0;
        if is_heard {
            self.well = self.well.saturating_add(1);
        } else {
            self.left -= 1;
        }
        is_heard
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn who_is_late_again_and_again_is_left_out_for_longer() {
        let mut patience = Patience::new(100);
        // Blocks left out after one that was late, when `heard` came before it.
        let mut left_out = |heard: usize| {
            for _ in 0..heard {
                assert!(patience.came());
            }
            patience.missed();
            (0..1000).position(|_| patience.came()).inspect(|_| {
                // That one is counted below as the first one heard.
                patience.well = 0;
            })
        };
        assert_eq!(left_out(0), Some(0), "once in a while");
        let waits = [99, 0, 5, 99, 1, 1].map(&mut left_out);
        assert_eq!(waits, [8, 16, 32, 64, 100, 100].map(Some));
        assert_eq!(left_out(100), Some(0), "a second without is well again");
        assert_eq!(left_out(3), Some(8));
        let longest = [1, 8, 9].map(|second| Patience::new(second).longest());
        assert_eq!(longest, [8, 8, 9]);
    }

    #[test]
    fn who_misses_many_in_a_row_rests_once_from_the_last_one_on() {
        let mut patience = Patience::new(100);
        for _ in 0..50 {
            patience.missed();
        }
        let heard: Vec<bool> = (0..10).map(|_| patience.came()).collect();
        assert_eq!(heard.iter().filter(|heard| !**heard).count(), 8);
        assert!(heard[8] && heard[9]);
    }
}
