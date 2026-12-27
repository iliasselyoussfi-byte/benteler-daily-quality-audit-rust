//! IndexedDB store — WASM boundary (built, `idb` 0.6.5).
//!
//! Uses the `idb` crate (futures-based wrapper over `web_sys` IndexedDB).
//! All functions are `async` and must run on the `wasm32` target inside a
//! browser; the pure decision logic lives in `core` and is tested natively.
//!
//! Schema (DB `benteler-offline`, version [`DB_VERSION`]):
//!
//! | store     | keyPath       | indexes |
//! |-----------|---------------|---------|
//! | `records` | `id`          | `by-entity-date` on `[entity, date]`, `by-sync-state` on `sync_state` |
//! | `queue`   | `record_id`   | `by-next-retry` on `next_retry_at_ms` |
//! | `meta`    | `key`         | — (last_flush_at, schema markers) |
//!
//! Transaction discipline (the #1 IndexedDB pitfall — see OFFLINE_DESIGN.md
//! §6): a transaction auto-commits as soon as the JS microtask queue
//! empties, so every `await` inside a transaction must be an IndexedDB
//! request awaited through `idb`, never an unrelated future (no `fetch`,
//! no `setTimeout`, no Firestore call) while the transaction is open.
//! Record + queue writes for one save therefore share ONE readwrite
//! transaction and are awaited back-to-back with nothing in between.
//!
//! `idb` 0.6.5 API notes (pinned from the crate source, not the sketch):
//! * `Database::builder(name).version(v).add_object_store(...)` — the
//!   builder feature is default-on; `Factory::open` takes no upgrade
//!   callback, the builder applies stores in `onupgradeneeded`.
//! * `ObjectStore::get` awaits to `Option<JsValue>`; `get_all` to
//!   `Vec<JsValue>`; `put` to the key `JsValue`; `delete` to `()`.
//! * `Transaction` implements `IntoFuture` → `Result<TransactionResult,
//!   Error>`; awaiting it after the requests proves the commit landed
//!   (there is no `tx.done()` in 0.6.5).

use crate::{
    LocalRecord, QueueEntry, DB_NAME, DB_VERSION, STORE_META, STORE_QUEUE, STORE_RECORDS,
};
use idb::{
    builder::{IndexBuilder, ObjectStoreBuilder},
    Database, KeyPath, TransactionMode,
};
use wasm_bindgen::JsValue;

/// Open (or create) the database, running migrations in `onupgradeneeded`
/// via the `idb` builder. Called once at app start; the handle is kept in
/// app state and reused — opening per operation is slow and risks
/// `VersionChange` churn.
pub async fn open() -> Result<Database, idb::Error> {
    Database::builder(DB_NAME)
        .version(DB_VERSION)
        .add_object_store(
            ObjectStoreBuilder::new(STORE_RECORDS)
                .key_path(Some(KeyPath::new_single("id")))
                .add_index(IndexBuilder::new(
                    "by-entity-date".to_string(),
                    KeyPath::new_array(["entity", "date"]),
                ))
                .add_index(IndexBuilder::new(
                    "by-sync-state".to_string(),
                    KeyPath::new_single("sync_state"),
                )),
        )
        .add_object_store(
            ObjectStoreBuilder::new(STORE_QUEUE)
                .key_path(Some(KeyPath::new_single("record_id")))
                .add_index(IndexBuilder::new(
                    "by-next-retry".to_string(),
                    KeyPath::new_single("next_retry_at_ms"),
                )),
        )
        .add_object_store(
            ObjectStoreBuilder::new(STORE_META).key_path(Some(KeyPath::new_single("key"))),
        )
        .build()
        .await
}

/// Save a record AND its queue entry in a single transaction.
///
/// * Empty shifts never reach this function — the caller checks
///   `is_empty_shift` first (live parity: empty shifts save nothing).
/// * `put` (not `add`) on `records`: deterministic ID → re-save overwrites.
/// * The queue entry is coalesced by the caller via `core::queue::coalesce`
///   before this call; the store only persists the result.
pub async fn save_with_queue(
    db: &Database,
    record: &LocalRecord,
    entry: &QueueEntry,
) -> Result<(), StoreError> {
    let tx = db.transaction(&[STORE_RECORDS, STORE_QUEUE], TransactionMode::ReadWrite)?;
    let records = tx.object_store(STORE_RECORDS)?;
    let queue = tx.object_store(STORE_QUEUE)?;
    let record_js = serde_wasm_bindgen::to_value(record).map_err(StoreError::Serde)?;
    records.put(&record_js, None)?.await?;
    let entry_js = serde_wasm_bindgen::to_value(entry).map_err(StoreError::Serde)?;
    queue.put(&entry_js, None)?.await?;
    tx.await?;
    Ok(())
}

/// Save (upsert) a record WITHOUT touching the queue store.
///
/// This is the fix for the sketch wart: the flush used `save_with_queue`
/// to mark a record `Synced`/`Conflicted`, which re-persisted the queue
/// entry it was about to delete — a silent re-queue bug. Record-state
/// updates after a flush decision go through here; queue updates go
/// through [`save_queue_entry`]; only a fresh user save uses
/// [`save_with_queue`].
pub async fn save_record(db: &Database, record: &LocalRecord) -> Result<(), StoreError> {
    let tx = db.transaction(&[STORE_RECORDS], TransactionMode::ReadWrite)?;
    let records = tx.object_store(STORE_RECORDS)?;
    let record_js = serde_wasm_bindgen::to_value(record).map_err(StoreError::Serde)?;
    records.put(&record_js, None)?.await?;
    tx.await?;
    Ok(())
}

/// Persist one queue entry WITHOUT touching the records store.
/// Used by the flush when an attempt fails (backoff state only).
pub async fn save_queue_entry(db: &Database, entry: &QueueEntry) -> Result<(), StoreError> {
    let tx = db.transaction(&[STORE_QUEUE], TransactionMode::ReadWrite)?;
    let queue = tx.object_store(STORE_QUEUE)?;
    let entry_js = serde_wasm_bindgen::to_value(entry).map_err(StoreError::Serde)?;
    queue.put(&entry_js, None)?.await?;
    tx.await?;
    Ok(())
}

/// Read one record by deterministic ID.
pub async fn get_record(db: &Database, id: &str) -> Result<Option<LocalRecord>, StoreError> {
    let tx = db.transaction(&[STORE_RECORDS], TransactionMode::ReadOnly)?;
    let store = tx.object_store(STORE_RECORDS)?;
    let js = store.get(JsValue::from_str(id))?.await?;
    tx.await?;
    match js {
        Some(js) => Ok(Some(
            serde_wasm_bindgen::from_value(js).map_err(StoreError::Serde)?,
        )),
        None => Ok(None),
    }
}

/// All records for one production date (drives the dashboard / history
/// views while offline). Full-store scan filtered in Rust: the spike's
/// data set is tiny, and a `by-entity-date` range query needs an entity
/// prefix (the index key is `[entity, date]`), so a date-only lookup
/// cannot use it directly. Phase 1 may add a `by-date` index if the
/// scan ever shows up in profiling.
pub async fn records_for_date(
    db: &Database,
    date: &str,
) -> Result<Vec<LocalRecord>, StoreError> {
    let tx = db.transaction(&[STORE_RECORDS], TransactionMode::ReadOnly)?;
    let store = tx.object_store(STORE_RECORDS)?;
    let js_values = store.get_all(None, None)?.await?;
    tx.await?;
    let mut out = Vec::new();
    for js in js_values {
        let rec: LocalRecord = serde_wasm_bindgen::from_value(js).map_err(StoreError::Serde)?;
        if rec.date == date {
            out.push(rec);
        }
    }
    Ok(out)
}

/// All records, regardless of date (spike UI list).
pub async fn all_records(db: &Database) -> Result<Vec<LocalRecord>, StoreError> {
    let tx = db.transaction(&[STORE_RECORDS], TransactionMode::ReadOnly)?;
    let store = tx.object_store(STORE_RECORDS)?;
    let js_values = store.get_all(None, None)?.await?;
    tx.await?;
    let mut out = Vec::new();
    for js in js_values {
        out.push(serde_wasm_bindgen::from_value(js).map_err(StoreError::Serde)?);
    }
    Ok(out)
}

/// Delete a record's local copy. Only called AFTER its tombstone has been
/// queued and the tombstone itself is what syncs — the local copy is kept
/// until the tombstone is confirmed, so a failed delete can still be
/// retried and the record is never silently lost.
pub async fn delete_local_record(db: &Database, id: &str) -> Result<(), StoreError> {
    let tx = db.transaction(&[STORE_RECORDS], TransactionMode::ReadWrite)?;
    let store = tx.object_store(STORE_RECORDS)?;
    store.delete(JsValue::from_str(id))?.await?;
    tx.await?;
    Ok(())
}

/// Read every queue entry (the flush drains in memory, ordered by
/// `core::queue::due_entries`).
pub async fn all_queue_entries(db: &Database) -> Result<Vec<QueueEntry>, StoreError> {
    let tx = db.transaction(&[STORE_QUEUE], TransactionMode::ReadOnly)?;
    let store = tx.object_store(STORE_QUEUE)?;
    let js_values = store.get_all(None, None)?.await?;
    tx.await?;
    let mut out = Vec::new();
    for js in js_values {
        out.push(serde_wasm_bindgen::from_value(js).map_err(StoreError::Serde)?);
    }
    Ok(out)
}

/// Number of queue entries (spike UI capsule, cheap `count()`).
pub async fn queue_len(db: &Database) -> Result<u32, StoreError> {
    let tx = db.transaction(&[STORE_QUEUE], TransactionMode::ReadOnly)?;
    let store = tx.object_store(STORE_QUEUE)?;
    let n = store.count(None)?.await?;
    tx.await?;
    Ok(n)
}

/// Remove a queue entry after its op was confirmed by the server.
pub async fn remove_queue_entry(db: &Database, record_id: &str) -> Result<(), StoreError> {
    let tx = db.transaction(&[STORE_QUEUE], TransactionMode::ReadWrite)?;
    let store = tx.object_store(STORE_QUEUE)?;
    store.delete(JsValue::from_str(record_id))?.await?;
    tx.await?;
    Ok(())
}

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("idb error: {0}")]
    Idb(#[from] idb::Error),
    #[error("serde error: {0}")]
    Serde(#[from] serde_wasm_bindgen::Error),
}
