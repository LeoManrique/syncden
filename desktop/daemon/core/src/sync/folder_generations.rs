//! Noticing that the relay emptied a folder this device still syncs, from a
//! reconcile's manifest or a sync-task poll, and asking for that folder to be
//! reset ([`crate::folder_ops::spawn_folder_resets`] runs the reset).

use std::collections::HashMap;

use tokio::sync::mpsc::UnboundedSender;

use super::SyncEngine;

/// A request to reset a folder to the relay's generation of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FolderReset {
    /// The folder to reset.
    pub(crate) folder_id: String,
    /// The relay's generation, which the reset records.
    pub(crate) generation: i64,
}

/// Where reset requests go: the task that runs them, installed at boot.
pub(crate) type ResetSink = UnboundedSender<FolderReset>;

impl SyncEngine {
    /// Install the task that runs the resets ([`Self::request_reset`]).
    pub(crate) fn set_reset_sink(&self, tx: ResetSink) {
        *self
            .reset_tx
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(tx);
    }

    /// Ask for `folder_id` to be reset to the relay's `generation`. With no
    /// reset task installed (tests), the request is only logged.
    pub(crate) fn request_reset(&self, folder_id: &str, generation: i64) {
        let sink = self
            .reset_tx
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        let request = FolderReset {
            folder_id: folder_id.to_owned(),
            generation,
        };
        match sink {
            Some(tx) if tx.send(request).is_ok() => {}
            _ => {
                tracing::warn!(
                    folder = folder_id,
                    generation,
                    "no task runs folder resets; the folder is not reset"
                );
            }
        }
    }

    /// Ask for a reset of each configured folder whose generation in a poll is
    /// newer than the one recorded. A folder with no recorded generation is left
    /// to its next reconcile; an older generation changes nothing.
    pub(crate) async fn check_generations(&self, relay_generations: &HashMap<String, i64>) {
        if relay_generations.is_empty() {
            return;
        }
        let held = match self.db.folder_generations().await {
            Ok(held) => held,
            Err(e) => {
                tracing::warn!(error = %e, "could not read the folder generations; the next poll checks again");
                return;
            }
        };
        for (folder_id, &generation) in relay_generations {
            let Some(&held) = held.get(folder_id) else {
                continue;
            };
            if generation > held && self.root_of(folder_id).is_some() {
                tracing::info!(folder = %folder_id, held, generation,
                    "the poll says the relay emptied the folder since this device recorded it; resetting it");
                self.request_reset(folder_id, generation);
            }
        }
    }
}
