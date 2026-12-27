//! In-memory fake Firestore — the mock [`crate::sync::FirestoreTransport`]
//! for Spike 2.
//!
//! Records every push/delete in memory so the offline → online sync flow
//! can be proven end-to-end (queue → flush → server docs, double-flush
//! no-duplicates, tombstone deletes, conflict injection) with no Firebase
//! project, no network, and no credentials.
//!
//! `wasm32`-only: it implements the WASM transport trait. Its state is
//! behind a `std::sync::Mutex` (single-threaded WASM; the lock is never
//! held across an `.await`).
//!
//! Server timestamps are simulated: a monotonically increasing counter
//! starting at `1_700_000_000_000`, +1000 per write — the same shape as
//! Firestore `serverUpdatedAt` (ms since epoch), so the conflict rule
//! (`core::conflict::resolve`) behaves identically against the mock and
//! the real server.

use crate::sync::{FirestoreTransport, SyncError};
use crate::LocalRecord;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

/// One server document in the fake.
#[derive(Debug, Clone)]
pub struct MockDoc {
    pub collection: String,
    pub doc_id: String,
    pub payload: serde_json::Value,
    pub server_updated_at_ms: i64,
}

#[derive(Debug, Default)]
struct MockState {
    docs: HashMap<(String, String), MockDoc>,
    upserts: usize,
    deletes: usize,
    /// Human-readable op log, newest last (capped at 200 entries).
    op_log: Vec<String>,
    next_server_ts: i64,
    /// When true, every transport call fails with an injected error —
    /// drives the backoff / dead-letter path without a real outage.
    fail_mode: bool,
}

impl MockState {
    fn new() -> Self {
        Self {
            next_server_ts: 1_700_000_000_000,
            ..Default::default()
        }
    }

    fn mint_ts(&mut self) -> i64 {
        self.next_server_ts += 1_000;
        self.next_server_ts
    }

    fn log(&mut self, line: String) {
        self.op_log.push(line);
        if self.op_log.len() > 200 {
            self.op_log.remove(0);
        }
    }
}

/// Cloneable handle to the fake Firestore. The UI holds one `Arc` and
/// hands the same handle to `sync::flush`; the UI reads state back
/// through the snapshot helpers.
#[derive(Debug, Clone)]
pub struct MockFirestore {
    state: Arc<Mutex<MockState>>,
}

impl Default for MockFirestore {
    fn default() -> Self {
        Self::new()
    }
}

impl MockFirestore {
    pub fn new() -> Self {
        Self {
            state: Arc::new(Mutex::new(MockState::new())),
        }
    }

    /// Simulate a teammate writing a NEWER server doc (conflict demo):
    /// the next flush of a local copy based on an older `base` must lose
    /// (`KeepServer`) and surface a conflict, never overwrite.
    pub fn inject_server_write(
        &self,
        collection: &str,
        doc_id: &str,
        payload: serde_json::Value,
        server_ts: i64,
    ) {
        let mut s = self.state.lock().unwrap();
        s.docs.insert(
            (collection.to_string(), doc_id.to_string()),
            MockDoc {
                collection: collection.to_string(),
                doc_id: doc_id.to_string(),
                payload,
                server_updated_at_ms: server_ts,
            },
        );
        if server_ts >= s.next_server_ts {
            s.next_server_ts = server_ts;
        }
        s.log(format!(
            "INJECT {collection}/{doc_id} server_ts={server_ts} (teammate write)"
        ));
    }

    /// Toggle injected transport failures (backoff / dead-letter demo).
    pub fn set_fail_mode(&self, fail: bool) {
        let mut s = self.state.lock().unwrap();
        s.fail_mode = fail;
        s.log(format!(
            "FAIL MODE {}",
            if fail { "ON (transport errors injected)" } else { "OFF" }
        ));
    }

    pub fn fail_mode(&self) -> bool {
        self.state.lock().unwrap().fail_mode
    }

    /// Wipe all fake server state (self-test isolation / UI reset).
    pub fn reset(&self) {
        *self.state.lock().unwrap() = MockState::new();
    }

    /// (doc count, total upserts, total deletes).
    pub fn counts(&self) -> (usize, usize, usize) {
        let s = self.state.lock().unwrap();
        (s.docs.len(), s.upserts, s.deletes)
    }

    pub fn op_log(&self) -> Vec<String> {
        self.state.lock().unwrap().op_log.clone()
    }

    pub fn docs(&self) -> Vec<MockDoc> {
        let mut docs: Vec<MockDoc> = self.state.lock().unwrap().docs.values().cloned().collect();
        docs.sort_by(|a, b| (a.collection.clone(), a.doc_id.clone()).cmp(&(b.collection.clone(), b.doc_id.clone())));
        docs
    }

    /// How many times the server received an upsert for this doc —
    /// the double-flush no-duplicate proof reads this.
    pub fn upsert_count_for(&self, collection: &str, doc_id: &str) -> usize {
        let s = self.state.lock().unwrap();
        s.op_log
            .iter()
            .filter(|l| l.starts_with(&format!("UPSERT {collection}/{doc_id} ")))
            .count()
    }
}

#[async_trait::async_trait(?Send)]
impl FirestoreTransport for MockFirestore {
    async fn server_updated_at(
        &self,
        collection: &str,
        doc_id: &str,
    ) -> Result<Option<i64>, SyncError> {
        let s = self.state.lock().unwrap();
        if s.fail_mode {
            return Err(SyncError::Transport(
                "mock transport failure (injected)".to_string(),
            ));
        }
        Ok(s.docs
            .get(&(collection.to_string(), doc_id.to_string()))
            .map(|d| d.server_updated_at_ms))
    }

    async fn upsert(
        &self,
        collection: &str,
        record: &LocalRecord,
    ) -> Result<i64, SyncError> {
        let mut s = self.state.lock().unwrap();
        if s.fail_mode {
            return Err(SyncError::Transport(
                "mock transport failure (injected)".to_string(),
            ));
        }
        let ts = s.mint_ts();
        s.docs.insert(
            (collection.to_string(), record.id.clone()),
            MockDoc {
                collection: collection.to_string(),
                doc_id: record.id.clone(),
                payload: record.payload.clone(),
                server_updated_at_ms: ts,
            },
        );
        s.upserts += 1;
        s.log(format!("UPSERT {collection}/{} ts={ts}", record.id));
        Ok(ts)
    }

    async fn delete(&self, collection: &str, doc_id: &str) -> Result<i64, SyncError> {
        let mut s = self.state.lock().unwrap();
        if s.fail_mode {
            return Err(SyncError::Transport(
                "mock transport failure (injected)".to_string(),
            ));
        }
        let ts = s.mint_ts();
        s.docs.remove(&(collection.to_string(), doc_id.to_string()));
        s.deletes += 1;
        s.log(format!("DELETE {collection}/{doc_id} ts={ts}"));
        Ok(ts)
    }
}
