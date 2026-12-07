//! A single-slot hand-off for producer/consumer data where only the newest
//! value matters.
//!
//! The camera worker publishes frames and pose snapshots faster than the Bevy
//! main thread needs them. A one-element slot is a bounded queue: publishing
//! replaces (and returns) the old value instead of growing or blocking, so a
//! slow consumer can never accumulate latency.

use std::sync::Mutex;

/// A thread-safe slot holding at most one value. Later values replace earlier
/// ones.
#[derive(Debug)]
pub struct LatestSlot<T> {
    value: Mutex<Option<T>>,
}

impl<T> Default for LatestSlot<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T> LatestSlot<T> {
    pub const fn new() -> Self {
        Self {
            value: Mutex::new(None),
        }
    }

    /// Stores `value`, returning the value it replaced (if any).
    pub fn publish(&self, value: T) -> Option<T> {
        let mut slot = self
            .value
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        slot.replace(value)
    }

    /// Takes the current value. The consumer sees each published value at most
    /// once, and never a backlog.
    pub fn take(&self) -> Option<T> {
        self.value
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .take()
    }

    /// Whether a value is waiting.
    pub fn has_value(&self) -> bool {
        self.value
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn publishing_keeps_only_the_newest_value() {
        let slot = LatestSlot::new();
        assert_eq!(slot.publish(1), None);
        assert_eq!(slot.publish(2), Some(1));
        assert_eq!(slot.publish(3), Some(2));
        assert_eq!(slot.take(), Some(3));
        assert_eq!(slot.take(), None);
    }
}
