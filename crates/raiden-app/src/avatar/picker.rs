//! Native file picker for local `.glb` characters.
//!
//! The dialog runs on its own thread so the Bevy loop keeps rendering while
//! Windows shows the modal picker. No network access, no file contents logged.

use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::mpsc::{self, Receiver, TryRecvError};

use bevy::prelude::*;

/// Pending native-dialog request.
#[derive(Resource, Default)]
pub struct AvatarPicker {
    // `mpsc::Receiver` is `Send` but not `Sync`; Bevy resources must be both.
    receiver: Mutex<Option<Receiver<Option<PathBuf>>>>,
}

impl AvatarPicker {
    /// Whether a dialog is currently waiting for the user.
    pub fn is_open(&self) -> bool {
        self.receiver
            .lock()
            .map(|receiver| receiver.is_some())
            .unwrap_or(false)
    }

    /// Starts the dialog unless one is already open.
    pub fn open(&mut self) {
        let Ok(mut slot) = self.receiver.lock() else {
            return;
        };
        if slot.is_some() {
            return;
        }
        let (sender, receiver) = mpsc::channel();
        std::thread::spawn(move || {
            let selected = rfd::FileDialog::new()
                .set_title("选择本地 .glb 示范角色")
                .add_filter("glTF 2.0 模型", &["glb"])
                .pick_file();
            let _ = sender.send(selected);
        });
        *slot = Some(receiver);
    }

    /// Returns a selected path once, or `None` while still waiting.
    pub fn poll(&mut self) -> PickerEvent {
        let Ok(mut slot) = self.receiver.lock() else {
            return PickerEvent::Cancelled;
        };
        let Some(receiver) = slot.as_ref() else {
            return PickerEvent::Idle;
        };
        match receiver.try_recv() {
            Ok(Some(path)) => {
                *slot = None;
                PickerEvent::Picked(path)
            }
            Ok(None) => {
                *slot = None;
                PickerEvent::Cancelled
            }
            Err(TryRecvError::Empty) => PickerEvent::Idle,
            Err(TryRecvError::Disconnected) => {
                *slot = None;
                PickerEvent::Cancelled
            }
        }
    }
}

/// Result of polling the file dialog thread.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PickerEvent {
    Idle,
    Picked(PathBuf),
    Cancelled,
}
