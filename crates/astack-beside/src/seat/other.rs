//! Elsewhere a thread runs where and when the system likes.

pub(super) fn stay_on(_: u64) -> Result<(), String> {
    Err("not on this system".into())
}

pub(super) struct Rank;

impl Rank {
    pub(super) fn take(rank: super::Rank) -> Result<Self, String> {
        match rank {
            super::Rank::Normal => Ok(Self),
            _ => Err("not on this system".into()),
        }
    }
}
