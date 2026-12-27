//! benteler-offline — Phase 0 Spike 2 skeleton.
//!
//! Offline-first persistence for the BENTELER Rust rebuild.
//! Architecture (see OFFLINE_DESIGN.md):
//!
//! ```text
//!   UI / Leptos signals
//!        │  save_audit() / save_macro() / delete_record()
//!        ▼
//!   core::ids        — deterministic record IDs (pure, native-testable)
//!   core::queue      — outbound sync queue: ops, coalescing, backoff (pure)
//!   core::conflict   — serverUpdatedAt-wins + tombstone rules (pure)
//!        │
//!        ▼
//!   store (wasm32)   — `idb` crate over IndexedDB: records / queue / meta
//!   sync  (wasm32)   — flush(): drain queue → Firestore REST, online/offline
//! ```
//!
//! Split rule: everything that can be decided without a browser lives in
//! `core` and is unit-tested with plain `cargo test` on native. Only the
//! IndexedDB I/O and the network flush touch `wasm32`.

pub mod core;

#[cfg(target_arch = "wasm32")]
pub mod store;

#[cfg(target_arch = "wasm32")]
pub mod sync;

#[cfg(target_arch = "wasm32")]
pub mod mock;

/// Re-export the pure core API so the app crate uses one path.
pub use core::{conflict, ids, queue};

/// Database / schema constants shared by store and sync.
pub const DB_NAME: &str = "benteler-offline";
/// Bump on every schema change; IndexedDB `onupgradeneeded` migrates.
pub const DB_VERSION: u32 = 1;

/// Object stores (see OFFLINE_DESIGN.md §3 for schema).
pub const STORE_RECORDS: &str = "records";
pub const STORE_QUEUE: &str = "queue";
pub const STORE_META: &str = "meta";

/// A record as stored locally. `payload` is the entity JSON (audit / macro /
/// maturity / scrap); the sync layer never interprets it, it only moves it.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, PartialEq)]
pub struct LocalRecord {
    /// Deterministic ID, see `core::ids`.
    pub id: String,
    /// "audit" | "macro" | "maturity" | "scrap" | ...
    pub entity: String,
    /// Production date, "YYYY-MM-DD" (Africa/Casablanca day boundary).
    pub date: String,
    /// Shift 1 | 2 | 3.
    pub shift: u8,
    /// Arbitrary entity payload.
    pub payload: serde_json::Value,
    /// Client-side last-write time, ms since epoch.
    pub updated_at_ms: i64,
    /// Last serverUpdatedAt we have seen for this record (0 = never synced).
    pub base_server_updated_at_ms: i64,
    /// Sync state of the local copy.
    pub sync_state: SyncState,
    /// Set when this record is a deletion marker.
    pub tombstone: Option<Tombstone>,
}

/// Sync state of a local record. Kept deliberately small: the queue, not
/// the record, owns retry timing.
#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SyncState {
    /// Written locally, not yet queued (transient; queue write follows in
    /// the same IndexedDB transaction).
    Pending,
    /// A queue entry exists for this record.
    Queued,
    /// Server confirmed the write (or the conflict rule kept the server).
    Synced,
    /// Conflict with the server — needs a human (Admin) decision.
    Conflicted,
}

/// Deletion marker. A tombstone is a record, not an absence: it syncs as a
/// delete and must never be resurrected by a stale local copy.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, PartialEq)]
pub struct Tombstone {
    /// ms since epoch when the delete was made.
    pub deleted_at_ms: i64,
    /// Matricule of who deleted it.
    pub deleted_by: String,
}

/// One outbound operation. Keyed by `record_id`: at most one entry per
/// record exists, so a later op coalesces over an earlier one
/// (see `core::queue`).
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, PartialEq)]
pub struct QueueEntry {
    /// Same as the record id — the queue's keyPath.
    pub record_id: String,
    pub op: queue::Op,
    /// ms since epoch when the entry was created.
    pub created_at_ms: i64,
    /// Consecutive failed flush attempts for this entry.
    pub attempts: u32,
    /// Earliest ms since epoch this entry may be retried (backoff).
    pub next_retry_at_ms: i64,
    /// Last flush error, if any (surfaced in UI, never dropped silently).
    pub last_error: Option<String>,
}

/// Empty-shift rule (live parity): a shift with no real work produces no
/// record, no queue entry and no IndexedDB write at all.
pub fn is_empty_shift(payload: &serde_json::Value) -> bool {
    // Sketch: the entity-specific emptiness check lives in the app crate
    // (e.g. audit = zero answered checklist rows; macro = zero cuts).
    // The store refuses to persist anything this returns true for.
    // Placeholder until the entity types land in Phase 1.
    payload
        .get("answered_count")
        .and_then(|v| v.as_u64())
        .map(|n| n == 0)
        .unwrap_or(false)
}
