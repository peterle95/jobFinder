//! Active native-operation exclusion and cancellation/acceptance handoff.
use crate::{jev, opencode, storage};
use std::sync::{Arc, Mutex};
use tokio::sync::watch;

#[derive(Default)]
pub(crate) struct ActiveOperations(Mutex<Option<ActiveOperation>>);

struct ActiveOperation {
    identity: Arc<()>,
    sender: watch::Sender<bool>,
    accepting: bool,
}

/// A command owns this guard until its resources, acceptance and persistence settle.
/// The guard is deliberately not cloneable; only its cancellation receiver is.
#[must_use = "Keep the operation guard until the command has settled"]
pub(crate) struct Operation<'a> {
    owner: &'a ActiveOperations,
    identity: Arc<()>,
    cancellation: watch::Receiver<bool>,
}

impl ActiveOperations {
    pub(crate) fn begin(&self) -> Result<Operation<'_>, storage::StorageError> {
        let mut active = self
            .0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if active.is_some() {
            return Err(storage::StorageError {
                code: "conflict",
                message: "Another operation is already active. Cancel it or wait for its terminal outcome before starting another.",
            });
        }
        let (sender, receiver) = watch::channel(false);
        let identity = Arc::new(());
        *active = Some(ActiveOperation {
            identity: identity.clone(),
            sender,
            accepting: false,
        });
        Ok(Operation {
            owner: self,
            identity,
            cancellation: receiver,
        })
    }

    pub(crate) fn cancel(&self) -> bool {
        self.0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .as_mut()
            .is_some_and(|active| {
                if active.accepting {
                    return false;
                }
                active.sender.send_replace(true);
                true
            })
    }
}

impl Operation<'_> {
    pub(crate) fn cancellation(&self) -> watch::Receiver<bool> {
        self.cancellation.clone()
    }

    /// Linearize cancellation against acceptance, without releasing exclusion.
    /// A cancellation acknowledged before this lock wins over even valid late output.
    pub(crate) fn begin_acceptance(&self) -> bool {
        let mut active = self
            .owner
            .0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(active) = active
            .as_mut()
            .filter(|active| Arc::ptr_eq(&active.identity, &self.identity))
        else {
            return false;
        };
        active.accepting = true;
        let accepted = !*active.sender.borrow();
        accepted
    }

    pub(crate) fn accept_output(&self, output: opencode::RunOutput) -> opencode::RunOutput {
        if self.begin_acceptance() {
            output
        } else {
            let mut cancelled = jev::output("cancelled");
            cancelled.diagnostics = output.diagnostics;
            cancelled
        }
    }

    fn release(&self) {
        let mut active = self
            .owner
            .0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if active
            .as_ref()
            .is_some_and(|active| Arc::ptr_eq(&active.identity, &self.identity))
        {
            active.take();
        }
    }
}

impl Drop for Operation<'_> {
    fn drop(&mut self) {
        self.release();
    }
}
