//! Test observation records.
//!
//! The harness reads guest call order (cgame, UI, client
//! lifecycle, VM registry) as evidence. Those records exist
//! only in builds with the `harness` feature: the product build
//! carries a zero-sized [`Record`] whose `record` discards the
//! value without building it, so a shipped client never grows a
//! per-frame transcript nobody drains.

#[cfg(feature = "harness")]
use alloc::vec::Vec;

/// An append-only record of observed events.
#[cfg(feature = "harness")]
#[derive(Clone, Debug)]
pub struct Record<T>(Vec<T>);

/// An append-only record of observed events (absent in this
/// build: no `harness` feature).
#[cfg(not(feature = "harness"))]
#[derive(Clone, Debug)]
pub struct Record<T>(core::marker::PhantomData<T>);

impl<T> Default for Record<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T> Record<T> {
    #[cfg(feature = "harness")]
    pub const fn new() -> Self {
        Self(Vec::new())
    }

    #[cfg(not(feature = "harness"))]
    pub const fn new() -> Self {
        Self(core::marker::PhantomData)
    }

    /// Appends the event `event` builds. Without the `harness`
    /// feature the closure never runs.
    #[inline(always)]
    pub fn record(&mut self, event: impl FnOnce() -> T) {
        #[cfg(feature = "harness")]
        self.0.push(event());
        #[cfg(not(feature = "harness"))]
        let _ = event;
    }
}

#[cfg(feature = "harness")]
impl<T> Record<T> {
    /// Removes and returns everything recorded so far.
    pub fn take(&mut self) -> Vec<T> {
        core::mem::take(&mut self.0)
    }
}

#[cfg(feature = "harness")]
impl<T> core::ops::Deref for Record<T> {
    type Target = [T];
    fn deref(&self) -> &[T] {
        &self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn record_follows_feature() {
        let mut built = false;
        let mut record = Record::new();
        record.record(|| {
            built = true;
            7
        });
        #[cfg(feature = "harness")]
        {
            assert!(built);
            assert_eq!(&record[..], &[7]);
            assert_eq!(record.take(), alloc::vec![7]);
            assert!(record.is_empty());
        }
        #[cfg(not(feature = "harness"))]
        {
            assert!(!built, "product record must not build the event");
            assert_eq!(core::mem::size_of::<Record<[u8; 64]>>(), 0);
        }
    }
}
