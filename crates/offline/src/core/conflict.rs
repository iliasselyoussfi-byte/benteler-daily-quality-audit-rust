//! Conflict resolution — pure rules, no I/O.
//!
//! Live parity (v1.8.17 Phase 1 sync hardening): the server's
//! `serverUpdatedAt` is the authority. The local copy carries
//! `base_server_updated_at_ms` — the server timestamp it was last known to
//! match. The flush compares that against the server's current
//! `serverUpdatedAt`:
//!
//! ```text
//!   server doc missing            → push local (upsert), set base = new serverUpdatedAt
//!   server.serverUpdatedAt == base → no one else touched it → push local
//!   server.serverUpdatedAt >  base → someone else changed it → CONFLICT,
//!                                     keep server, mark local Conflicted,
//!                                     surface to Admin — never overwrite silently
//!   server.serverUpdatedAt <  base → impossible if clocks are sane; treat as
//!                                     conflict (clock skew) and surface it
//! ```
//!
//! Tombstones (deletes) follow the same comparison, with one extra guard:
//! a tombstone must never resurrect a record. That is enforced in two
//! places — here (a delete whose base is stale loses to a newer server
//! write and becomes a conflict instead of deleting it) and in the queue
//! (a `Delete` op coalesces over any pending `Upsert` for the same record).
//!
//! Note on clocks: only `serverUpdatedAt` (Firestore server timestamp)
//! decides conflicts. The client clock (`updated_at_ms`) is used for
//! display ordering and backoff only, never for conflict decisions —
//! phone clocks drift and must not be able to overwrite a teammate's work.

/// Outcome of comparing a local record against the server copy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Resolution {
    /// Safe to push the local copy (upsert or delete).
    PushLocal,
    /// Server changed since we last saw it — keep server, flag conflict.
    KeepServer,
}

/// Decide what a flush should do for one record.
///
/// * `base_server_updated_at_ms` — serverUpdatedAt the local copy was
///   based on (0 = the record has never been synced).
/// * `server_updated_at_ms` — the server's current serverUpdatedAt, or
///   `None` if the server document does not exist.
/// * `is_tombstone` — true when the local op is a delete.
pub fn resolve(
    base_server_updated_at_ms: i64,
    server_updated_at_ms: Option<i64>,
    is_tombstone: bool,
) -> Resolution {
    match server_updated_at_ms {
        // No server doc: nothing to conflict with. An upsert creates it;
        // a delete of a non-existent doc is a no-op success.
        None => Resolution::PushLocal,
        Some(server_ts) => {
            if server_ts == base_server_updated_at_ms {
                // Nobody changed it since we last synced (or we are the
                // only writer). Safe to push — including a tombstone.
                Resolution::PushLocal
            } else {
                // server_ts > base: someone else wrote after our base. For
                // an upsert this is a plain conflict. For a tombstone it is
                // the anti-resurrection guard: deleting would destroy their
                // newer work, so we keep the server and surface it.
                // server_ts < base: impossible if clocks are sane — clock
                // skew or a corrupt base. Fail safe: keep the server and
                // flag the conflict rather than push blindly.
                let _ = is_tombstone; // same outcome for both ops
                Resolution::KeepServer
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_server_doc_pushes_local() {
        assert_eq!(resolve(0, None, false), Resolution::PushLocal);
        assert_eq!(resolve(5_000, None, true), Resolution::PushLocal); // delete of nothing = ok
    }

    #[test]
    fn unchanged_server_pushes_local() {
        assert_eq!(resolve(5_000, Some(5_000), false), Resolution::PushLocal);
        assert_eq!(resolve(5_000, Some(5_000), true), Resolution::PushLocal);
    }

    #[test]
    fn newer_server_wins_for_upsert() {
        assert_eq!(resolve(5_000, Some(6_000), false), Resolution::KeepServer);
    }

    #[test]
    fn newer_server_blocks_tombstone_no_resurrection_either_way() {
        // The delete must NOT destroy the teammate's newer write, and the
        // local record must NOT come back from a stale copy afterwards.
        assert_eq!(resolve(5_000, Some(6_000), true), Resolution::KeepServer);
    }

    #[test]
    fn never_synced_local_loses_to_any_server_doc() {
        // base == 0, server has anything → the server is newer.
        assert_eq!(resolve(0, Some(1), false), Resolution::KeepServer);
    }

    #[test]
    fn server_older_than_base_is_clock_skew_conflict() {
        // Should not happen; fail safe by keeping the server and flagging it.
        assert_eq!(resolve(6_000, Some(5_000), false), Resolution::KeepServer);
    }
}
