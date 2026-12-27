//! Sync flush — WASM boundary (built).
//!
//! Drains the outbound queue into Firestore (REST API in Phase 0; the
//! transport is a trait so the spike can be tested against a fake before
//! any Firebase project exists).
//!
//! Flow:
//! 1. Trigger: `online` event, app start, or manual retry. Never runs
//!    while `navigator.on_line == false`.
//! 2. Load all queue entries, pick the due ones in FIFO order
//!    (`core::queue::due_entries`).
//! 3. Per entry, strictly sequential (one record at a time — parallel
//!    flushes of the same record would race the conflict check):
//!      a. read the local record; if it is gone, drop the entry.
//!      b. fetch the server doc's `serverUpdatedAt` via the transport.
//!      c. `core::conflict::resolve(...)`:
//!         - `PushLocal` → write (upsert) or delete (tombstone) on the
//!           server, then remove the queue entry and mark the local record
//!           `Synced` with the new `base_server_updated_at_ms`.
//!         - `KeepServer` → mark the local record `Conflicted`, remove the
//!           queue entry (the server copy is authoritative; re-queueing
//!           would loop forever), surface the conflict in the UI.
//!      d. on transport error → `core::queue::mark_failed` (backoff),
//!         persist the entry, continue with the next one.
//! 4. Dead-lettered entries are never retried automatically; the UI shows
//!    them in the "sync pending" capsule with a manual retry button.
//!
//! Idempotency: every server write uses the deterministic record ID as the
//! Firestore document ID and a `set(..., merge)`-equivalent upsert, so a
//! flush that is interrupted mid-way (tab closed, network drop) can simply
//! be re-run — re-sending an already-applied op is a no-op, never a
//! duplicate. This is the same property the live JS app relies on.
//!
//! Wart fixed at build time (see `store::save_record`): the sketch used
//! `save_with_queue` to mark a record `Synced`/`Conflicted`, which
//! re-persisted the queue entry the flush was about to delete. The flush
//! now uses `save_record` (records store only) and `save_queue_entry`
//! (queue store only) — a flush decision never re-queues its own entry.

use crate::core::{conflict, queue};
use crate::{LocalRecord, QueueEntry, SyncState};
use idb::Database;
use std::sync::Arc;

/// Minimal Firestore transport. Phase 0 spike: implemented against the
/// Firestore REST API (no Firebase JS SDK in WASM yet — see OFFLINE_DESIGN
/// §5). The trait keeps the flush testable and swappable.
#[async_trait::async_trait(?Send)]
pub trait FirestoreTransport {
    /// Current `serverUpdatedAt` (ms) of the server doc, or `None` if the
    /// doc does not exist.
    async fn server_updated_at(
        &self,
        collection: &str,
        doc_id: &str,
    ) -> Result<Option<i64>, SyncError>;

    /// Upsert the record payload into the server doc (merge semantics).
    /// Returns the new `serverUpdatedAt` the server assigned.
    async fn upsert(
        &self,
        collection: &str,
        record: &LocalRecord,
    ) -> Result<i64, SyncError>;

    /// Delete the server doc (tombstone). Returns the deletion's server
    /// timestamp for bookkeeping.
    async fn delete(&self, collection: &str, doc_id: &str) -> Result<i64, SyncError>;
}

/// Outcome of one flush run, for the UI capsule ("3 synced, 1 conflict").
#[derive(Debug, Default, Clone, Copy)]
pub struct FlushReport {
    pub pushed: usize,
    pub conflicts: usize,
    pub failed: usize,
    pub dead_lettered: usize,
    pub skipped_not_due: usize,
}

/// Flush due queue entries. Safe to call repeatedly; concurrent calls with
/// itself are NOT guaranteed safe — the caller holds a flush lock (a
/// Leptos signal guard in the spike UI; a `std::sync::Mutex` cannot be
/// held across `.await` in single-threaded WASM without care — see §6).
pub async fn flush<T: FirestoreTransport>(
    db: &Database,
    transport: &Arc<T>,
    now_ms: i64,
    online: bool,
) -> Result<FlushReport, SyncError> {
    let mut report = FlushReport::default();
    if !online {
        return Ok(report); // nothing to do; queue stays for later
    }

    let entries = crate::store::all_queue_entries(db).await?;
    let due = queue::due_entries(&entries, now_ms);
    report.skipped_not_due = entries.len() - due.len();

    for entry in due {
        match flush_one(db, transport, entry, now_ms).await {
            Ok(FlushOne::Pushed) => report.pushed += 1,
            Ok(FlushOne::Conflict) => report.conflicts += 1,
            Ok(FlushOne::Failed) => report.failed += 1,
            Ok(FlushOne::DeadLettered) => report.dead_lettered += 1,
            Err(e) => {
                report.failed += 1;
                // The entry was already backoff-persisted inside flush_one;
                // log and continue with the next record — one bad record
                // must never block the whole queue.
                web_sys::console::error_1(
                    &format!("flush failed for {}: {e}", entry.record_id).into(),
                );
            }
        }
    }
    Ok(report)
}

enum FlushOne {
    Pushed,
    Conflict,
    Failed,
    DeadLettered,
}

async fn flush_one<T: FirestoreTransport>(
    db: &Database,
    transport: &Arc<T>,
    entry: &QueueEntry,
    now_ms: i64,
) -> Result<FlushOne, SyncError> {
    let Some(record) = crate::store::get_record(db, &entry.record_id).await? else {
        // Local copy vanished (user cleared it, or a bug) — drop the entry
        // rather than looping on a ghost forever.
        crate::store::remove_queue_entry(db, &entry.record_id).await?;
        return Ok(FlushOne::Pushed);
    };

    let collection = collection_for(&record.entity);

    // Any transport failure below is a *retryable* failure: back the entry
    // off and persist it, so the queue degrades gracefully instead of
    // hammering a dead network. Only store (IndexedDB) errors propagate.
    let server_ts = match transport.server_updated_at(collection, &record.id).await {
        Ok(ts) => ts,
        Err(e) => return fail_entry(db, entry, now_ms, &e.to_string()).await,
    };

    match conflict::resolve(
        record.base_server_updated_at_ms,
        server_ts,
        entry.op == queue::Op::Delete,
    ) {
        conflict::Resolution::KeepServer => {
            // Server is authoritative. Keep the server copy, mark local
            // Conflicted, drop the queue entry (re-queueing would loop).
            // FIXED wart: `save_record` touches only the records store —
            // the old sketch re-persisted the entry via `save_with_queue`.
            let mut conflicted = record.clone();
            conflicted.sync_state = SyncState::Conflicted;
            crate::store::save_record(db, &conflicted).await?;
            crate::store::remove_queue_entry(db, &entry.record_id).await?;
            Ok(FlushOne::Conflict)
        }
        conflict::Resolution::PushLocal => {
            let new_server_ts = match entry.op {
                queue::Op::Upsert => transport.upsert(collection, &record).await,
                queue::Op::Delete => transport.delete(collection, &record.id).await,
            };
            let new_server_ts = match new_server_ts {
                Ok(ts) => ts,
                Err(e) => return fail_entry(db, entry, now_ms, &e.to_string()).await,
            };
            if entry.op == queue::Op::Delete {
                // Tombstone confirmed on the server: the local copy can go.
                crate::store::delete_local_record(db, &record.id).await?;
            } else {
                let mut synced = record.clone();
                synced.sync_state = SyncState::Synced;
                synced.base_server_updated_at_ms = new_server_ts;
                crate::store::save_record(db, &synced).await?;
            }
            crate::store::remove_queue_entry(db, &entry.record_id).await?;
            Ok(FlushOne::Pushed)
        }
    }
}

/// Persist a failed attempt with backoff. Returns `Failed`, or
/// `DeadLettered` once `MAX_ATTEMPTS` is hit (entry kept, flagged, never
/// auto-retried — the UI surfaces it).
///
/// Only the queue entry is rewritten (`save_queue_entry`); the record
/// itself is untouched — a failed push must not rewrite local data.
async fn fail_entry(
    db: &Database,
    entry: &QueueEntry,
    now_ms: i64,
    error: &str,
) -> Result<FlushOne, SyncError> {
    let failed = queue::mark_failed(entry, now_ms, error);
    crate::store::save_queue_entry(db, &failed).await?;
    if queue::is_dead_lettered(&failed) {
        Ok(FlushOne::DeadLettered)
    } else {
        Ok(FlushOne::Failed)
    }
}

/// Firestore collection per entity. Must match the live app's collection
/// names — confirm against live `src/modules/` in Phase 1.
pub fn collection_for(entity: &str) -> &'static str {
    match entity {
        "audit" => "audits",
        "macro" => "macro_history",
        "maturity" => "macro_maturity",
        "scrap" => "scrap",
        _ => "records",
    }
}

#[derive(Debug, thiserror::Error)]
pub enum SyncError {
    #[error("store error: {0}")]
    Store(#[from] crate::store::StoreError),
    #[error("transport error: {0}")]
    Transport(String),
}

/// Browser online state via `navigator.onLine`.
pub fn is_online() -> bool {
    web_sys::window()
        .map(|w| w.navigator().on_line())
        .unwrap_or(false)
}
