//! What stands in the row of a strip, whichever it is.

use std::any::{Any, TypeId};
use std::sync::Arc;

use astack_core::{Adjust, Beside, Insert};

/// Settings of a device as they travel: what they are only the device knows.
pub(crate) type Settings = Arc<dyn Any + Send + Sync>;

/// An [`Adjust`] of any kind.
pub(crate) trait Set: Insert {
    /// Of what type its settings are.
    fn kind(&self) -> TypeId;
    fn adjust_to(&mut self, settings: &(dyn Any + Send + Sync), on: bool);
    fn lowest(&mut self) -> f64;
}

impl<D: Adjust> Set for D {
    fn kind(&self) -> TypeId {
        TypeId::of::<D::Settings>()
    }

    fn adjust_to(&mut self, settings: &(dyn Any + Send + Sync), on: bool) {
        // The id that they came by says which device this is.
        if let Some(settings) = settings.downcast_ref() {
            self.adjust(settings, on);
        }
    }

    fn lowest(&mut self) -> f64 {
        self.take_lowest()
    }
}

pub(crate) enum Work {
    Insert(Box<dyn Insert>),
    Set(Box<dyn Set>),
    Beside(Box<dyn Beside>),
}

impl Work {
    pub fn latency(&self) -> usize {
        match self {
            Self::Insert(insert) => insert.latency(),
            Self::Set(device) => device.latency(),
            Self::Beside(device) => device.latency(),
        }
    }

    pub fn restart(&mut self) {
        match self {
            Self::Insert(insert) => insert.restart(),
            Self::Set(device) => device.restart(),
            Self::Beside(device) => device.restart(),
        }
    }
}
