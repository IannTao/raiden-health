//! Cancellation token shared between the UI/controller and extraction worker.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use crossbeam_channel::{Receiver, Sender, bounded};

#[derive(Debug)]
struct Inner {
    cancelled: AtomicBool,
    wake_tx: Sender<()>,
}

/// Cheap-to-clone cancellation handle.
///
/// `cancel()` flips an atomic flag and sends a wake signal over a
/// `crossbeam_channel` so a worker blocked waiting for the decoder can react
/// immediately. The flag is checked between every decoded/inferred frame.
#[derive(Debug, Clone)]
pub struct CancellationToken {
    inner: Arc<Inner>,
    wake_rx: Receiver<()>,
}

impl Default for CancellationToken {
    fn default() -> Self {
        Self::new()
    }
}

impl CancellationToken {
    pub fn new() -> Self {
        let (wake_tx, wake_rx) = bounded(1);
        Self {
            inner: Arc::new(Inner {
                cancelled: AtomicBool::new(false),
                wake_tx,
            }),
            wake_rx,
        }
    }

    /// Requests cancellation and wakes any waiting worker.
    pub fn cancel(&self) {
        self.inner.cancelled.store(true, Ordering::SeqCst);
        let _ = self.inner.wake_tx.try_send(());
    }

    /// Whether cancellation has been requested.
    pub fn is_cancelled(&self) -> bool {
        self.inner.cancelled.load(Ordering::SeqCst)
    }

    /// Wake receiver used with `crossbeam_channel::select!`.
    pub fn wake_receiver(&self) -> Receiver<()> {
        self.wake_rx.clone()
    }
}
