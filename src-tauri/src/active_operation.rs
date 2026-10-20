//! Active native-operation exclusion and cancellation/acceptance handoff.
use crate::{jev, opencode, storage};
use std::sync::Mutex;
use tokio::sync::watch;

#[derive(Default)]
pub(crate) struct ActiveRuns(Mutex<Option<ActiveRun>>);

struct ActiveRun {
    sender: watch::Sender<bool>,
    cancelled: bool,
}

pub(crate) fn finalize_output(
    output: opencode::RunOutput,
    completed_without_cancellation: bool,
) -> opencode::RunOutput {
    if completed_without_cancellation {
        output
    } else {
        let mut cancelled = jev::output("cancelled");
        cancelled.diagnostics = output.diagnostics;
        cancelled
    }
}

impl ActiveRuns {
    pub(crate) fn begin(&self) -> Result<watch::Receiver<bool>, storage::StorageError> {
        let mut active = self.0.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if active.is_some() {
            return Err(storage::StorageError {
                code: "conflict",
                message: "Another operation is already active. Cancel it or wait for its terminal outcome before starting another.",
            });
        }
        let (sender, receiver) = watch::channel(false);
        *active = Some(ActiveRun { sender, cancelled: false });
        Ok(receiver)
    }

    pub(crate) fn cancel(&self) -> bool {
        self.0.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
            .as_mut().is_some_and(|active| {
                active.cancelled = true;
                active.sender.send_replace(true);
                true
            })
    }

    pub(crate) fn complete(&self) -> bool {
        self.0.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
            .take().is_some_and(|active| !active.cancelled)
    }

    pub(crate) fn finish(&self) {
        self.0.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).take();
    }
}
