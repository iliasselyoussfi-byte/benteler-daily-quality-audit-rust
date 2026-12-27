//! Outbound sync queue — pure logic, no I/O.
//!
//! One entry per record (`record_id` is the key). A later op for the same
//! record coalesces over the earlier one, so the queue can never grow
//! unboundedly from repeated saves of one shift, and a delete always wins
//! over a pending update for the same record (tombstones are never
//! resurrected by a stale local edit — see `core::conflict`).
//!
//! Retry: exponential backoff, capped, with a dead-letter state. A failed
//! entry is NEVER dropped silently: after `MAX_ATTEMPTS` it stays in the
//! queue flagged as dead-lettered and is surfaced in the UI ("sync pending"
//! capsule), exactly like the live app's pending indicator.
//!
//! The queue itself is stored in IndexedDB (`store::queue`); this module
//! only decides *what* the next state of an entry is. That split is what
//! makes it unit-testable on native.

use crate::QueueEntry;

/// Operation carried by a queue entry.
#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Op {
    /// Create or overwrite the server document (upsert by deterministic ID).
    Upsert,
    /// Delete the server document; the payload is a tombstone.
    Delete,
}

/// Backoff schedule (milliseconds). Attempt n waits `BACKOFF_MS[n]`.
/// 1s → 2s → 4s → 8s → 16s → 32s → 60s (capped), then stays at 60s.
pub const BACKOFF_MS: &[i64] = &[1_000, 2_000, 4_000, 8_000, 16_000, 32_000, 60_000];

/// Attempts after which the entry is dead-lettered (kept, flagged, never
/// auto-retried until the user taps retry or the app restarts the flush).
pub const MAX_ATTEMPTS: u32 = 10;

/// Delay before the next retry after `attempts` consecutive failures.
/// `attempts` is 1-based (1 = first failure → 1s).
pub fn backoff_delay_ms(attempts: u32) -> i64 {
    if attempts == 0 {
        return 0;
    }
    let idx = (attempts - 1) as usize;
    BACKOFF_MS[idx.min(BACKOFF_MS.len() - 1)]
}

/// Create a fresh queue entry for a record that has just been saved locally.
/// `now_ms` is ms since epoch (client clock; only used for ordering and
/// backoff, never for conflict decisions — those use serverUpdatedAt).
pub fn enqueue(record_id: &str, op: Op, now_ms: i64) -> QueueEntry {
    QueueEntry {
        record_id: record_id.to_string(),
        op,
        created_at_ms: now_ms,
        attempts: 0,
        next_retry_at_ms: now_ms, // due immediately
        last_error: None,
    }
}

/// Coalesce a new op onto an existing entry for the same record.
///
/// Rules (in priority order):
/// 1. A `Delete` always wins — the record is gone, any pending upsert for
///    it is meaningless. (Tombstone rule.)
/// 2. An `Upsert` after a `Delete` is a *re-creation*: allowed only if the
///    caller explicitly re-saved after the delete (the store layer only
///    calls this with a fresh user save). It replaces the delete.
/// 3. `Upsert` over `Upsert` keeps the original `created_at_ms` (FIFO
///    ordering is by first save) but resets the retry clock so the newest
///    payload goes out promptly.
/// 4. `Delete` over `Delete` is a no-op (idempotent).
pub fn coalesce(existing: &QueueEntry, new_op: Op, now_ms: i64) -> QueueEntry {
    let mut next = existing.clone();
    match (existing.op, new_op) {
        (Op::Upsert, Op::Delete) | (Op::Delete, Op::Delete) => {
            next.op = Op::Delete;
        }
        (Op::Delete, Op::Upsert) | (Op::Upsert, Op::Upsert) => {
            next.op = Op::Upsert;
        }
    }
    // A newer op supersedes the old retry state: it is due now, with the
    // attempt counter reset — the payload changed, so old failures (e.g. a
    // validation error on the old payload) must not block the new one.
    // `created_at_ms` is preserved for FIFO ordering.
    next.attempts = 0;
    next.next_retry_at_ms = now_ms;
    next.last_error = None;
    next
}

/// Record a failed flush attempt. Returns the updated entry; the caller
/// persists it back to the queue store.
pub fn mark_failed(entry: &QueueEntry, now_ms: i64, error: &str) -> QueueEntry {
    let mut next = entry.clone();
    next.attempts += 1;
    next.next_retry_at_ms = now_ms + backoff_delay_ms(next.attempts);
    next.last_error = Some(error.to_string());
    next
}

/// True when the entry has exhausted its retries and must be dead-lettered
/// (kept in the queue, flagged, surfaced to the user — never deleted).
pub fn is_dead_lettered(entry: &QueueEntry) -> bool {
    entry.attempts >= MAX_ATTEMPTS
}

/// True when the entry is due for a flush attempt right now.
pub fn is_due(entry: &QueueEntry, now_ms: i64) -> bool {
    !is_dead_lettered(entry) && entry.next_retry_at_ms <= now_ms
}

/// Drain order: due entries first, oldest `created_at_ms` first within the
/// due set. Dead-lettered and not-yet-due entries are left in place.
pub fn due_entries<'a>(entries: &'a [QueueEntry], now_ms: i64) -> Vec<&'a QueueEntry> {
    let mut due: Vec<&QueueEntry> = entries.iter().filter(|e| is_due(e, now_ms)).collect();
    due.sort_by_key(|e| (e.created_at_ms, e.record_id.clone()));
    due
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(op: Op) -> QueueEntry {
        enqueue("audit__2026-12-26__1__076", op, 1_000)
    }

    #[test]
    fn enqueue_is_due_immediately() {
        let e = entry(Op::Upsert);
        assert_eq!(e.attempts, 0);
        assert!(is_due(&e, 1_000));
    }

    #[test]
    fn backoff_schedule_doubles_then_caps() {
        assert_eq!(backoff_delay_ms(0), 0);
        assert_eq!(backoff_delay_ms(1), 1_000);
        assert_eq!(backoff_delay_ms(2), 2_000);
        assert_eq!(backoff_delay_ms(3), 4_000);
        assert_eq!(backoff_delay_ms(6), 32_000);
        assert_eq!(backoff_delay_ms(7), 60_000);
        assert_eq!(backoff_delay_ms(100), 60_000); // capped, never grows
    }

    #[test]
    fn delete_wins_over_pending_upsert() {
        let e = entry(Op::Upsert);
        let merged = coalesce(&e, Op::Delete, 2_000);
        assert_eq!(merged.op, Op::Delete);
        assert_eq!(merged.created_at_ms, 1_000); // FIFO order preserved
        assert_eq!(merged.next_retry_at_ms, 2_000); // but due now
    }

    #[test]
    fn upsert_after_delete_is_recreation() {
        let e = entry(Op::Delete);
        let merged = coalesce(&e, Op::Upsert, 2_000);
        assert_eq!(merged.op, Op::Upsert);
    }

    #[test]
    fn repeated_upserts_keep_one_entry() {
        let e = entry(Op::Upsert);
        let m1 = coalesce(&e, Op::Upsert, 2_000);
        let m2 = coalesce(&m1, Op::Upsert, 3_000);
        assert_eq!(m2.created_at_ms, 1_000); // still one entry, original order
        assert_eq!(m2.attempts, 0);
    }

    #[test]
    fn coalesce_resets_retry_state() {
        let mut e = entry(Op::Upsert);
        e = mark_failed(&e, 1_000, "offline");
        e = mark_failed(&e, 2_000, "offline");
        assert_eq!(e.attempts, 2);
        let merged = coalesce(&e, Op::Upsert, 5_000);
        assert_eq!(merged.attempts, 0);
        assert_eq!(merged.next_retry_at_ms, 5_000);
        assert_eq!(merged.last_error, None);
    }

    #[test]
    fn mark_failed_applies_backoff() {
        let e = entry(Op::Upsert);
        let f1 = mark_failed(&e, 10_000, "net down");
        assert_eq!(f1.attempts, 1);
        assert_eq!(f1.next_retry_at_ms, 11_000);
        assert_eq!(f1.last_error.as_deref(), Some("net down"));
        assert!(!is_due(&f1, 10_500)); // not yet
        assert!(is_due(&f1, 11_000)); // due
    }

    #[test]
    fn dead_letter_after_max_attempts_and_never_due() {
        let mut e = entry(Op::Upsert);
        for i in 0..MAX_ATTEMPTS {
            e = mark_failed(&e, 1_000 + i as i64 * 70_000, "boom");
        }
        assert!(is_dead_lettered(&e));
        assert!(!is_due(&e, i64::MAX)); // never auto-retried
    }

    #[test]
    fn due_entries_are_fifo_and_skip_not_due() {
        let a = enqueue("audit__2026-12-26__1__076", Op::Upsert, 100);
        let mut b = enqueue("audit__2026-12-26__2__076", Op::Upsert, 200);
        b = mark_failed(&b, 200, "x"); // next retry 1_200
        let dead = {
            let mut d = enqueue("audit__2026-12-26__3__076", Op::Upsert, 50);
            for i in 0..MAX_ATTEMPTS {
                d = mark_failed(&d, i as i64, "x");
            }
            d
        };
        let all = [b.clone(), dead, a.clone()];
        let due = due_entries(&all, 500);
        assert_eq!(due.len(), 1);
        assert_eq!(due[0].record_id, a.record_id);
    }
}
