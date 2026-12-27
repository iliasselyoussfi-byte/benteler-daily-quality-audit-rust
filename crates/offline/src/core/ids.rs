//! Deterministic record IDs — the upsert rule.
//!
//! Live parity (v1.8.23 vanilla JS): a re-save of the same date + shift +
//! entity updates the same Firestore document, it never creates a duplicate.
//! The Rust rebuild keeps the same rule, with the ID derived purely from
//! the record's natural key, so the ID is identical whether it is computed
//! offline, online, on a phone, or on a second device.
//!
//! Format: `{entity}__{date}__{shift}__{scope}`
//!   - `__` (double underscore) separates segments. Dates contain `-` and
//!     scopes may contain `-`, so a single `-` separator would be ambiguous.
//!   - `date` is the production date "YYYY-MM-DD" in Africa/Casablanca.
//!   - `shift` is 1, 2 or 3.
//!   - `scope` disambiguates entities that can repeat within a shift:
//!       audit    → auditor matricule, e.g. `076`
//!       macro    → `global` (reste is one global total, not per project)
//!       maturity → `{project}__{unit}` e.g. `front-bumper__u12`
//!       scrap    → `{project}` e.g. `front-bumper`
//!
//! ⚠️ OPEN QUESTION — the exact live ID strings must be confirmed against
//! the live `src/modules/` upsert code before Phase 1, so a Rust client and
//! a JS client writing the same shift converge on the same Firestore doc.
//! If the live format differs, only this module changes; the queue and the
//! conflict rules are ID-format agnostic.

/// Entities that can be stored offline.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Entity {
    Audit,
    Macro,
    Maturity,
    Scrap,
}

impl Entity {
    pub fn as_str(&self) -> &'static str {
        match self {
            Entity::Audit => "audit",
            Entity::Macro => "macro",
            Entity::Maturity => "maturity",
            Entity::Scrap => "scrap",
        }
    }
}

/// Validate a production date is `YYYY-MM-DD` with a real calendar date.
/// Deliberately dependency-free (no `chrono` in the spike) so the pure
/// core stays trivially testable; Phase 1 may swap in `time`/`chrono`.
pub fn valid_date(date: &str) -> bool {
    let b = date.as_bytes();
    if b.len() != 10 || b[4] != b'-' || b[7] != b'-' {
        return false;
    }
    let digits = |s: &str| s.bytes().all(|c| c.is_ascii_digit());
    if !digits(&date[0..4]) || !digits(&date[5..7]) || !digits(&date[8..10]) {
        return false;
    }
    let (y, m, d): (u32, u32, u32) = (
        date[0..4].parse().unwrap_or(0),
        date[5..7].parse().unwrap_or(0),
        date[8..10].parse().unwrap_or(0),
    );
    if !(1..=12).contains(&m) || d == 0 {
        return false;
    }
    let leap = (y % 4 == 0 && y % 100 != 0) || y % 400 == 0;
    let dim = [31, if leap { 29 } else { 28 }, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31][(m - 1) as usize];
    d <= dim
}

/// Derive the deterministic record ID. Pure function of the natural key —
/// same inputs always give the same ID, on any device, online or offline.
///
/// Panics on an invalid date or shift: callers must validate user input
/// before deriving an ID (a bad ID would silently split one shift's data
/// across two documents).
pub fn record_id(entity: Entity, date: &str, shift: u8, scope: &str) -> String {
    assert!(valid_date(date), "record_id: invalid date {date:?}");
    assert!((1..=3).contains(&shift), "record_id: invalid shift {shift}");
    assert!(!scope.is_empty(), "record_id: empty scope");
    // NOTE: scope MAY contain "__" — maturity scopes are
    // `{project}__{unit}` (e.g. "front-bumper__u12"). `parse_record_id`
    // re-joins everything after the third segment, so this stays
    // unambiguous. (An earlier draft asserted against "__" here and
    // contradicted its own maturity test — fixed in the spike build.)
    format!("{}__{}__{}__{}", entity.as_str(), date, shift, scope)
}

/// The inverse check used by the sync layer: an ID is only trusted if it
/// parses back into a well-formed natural key.
pub fn parse_record_id(id: &str) -> Option<(String, String, u8, String)> {
    let parts: Vec<&str> = id.split("__").collect();
    if parts.len() < 4 {
        return None;
    }
    let entity = parts[0].to_string();
    let date = parts[1].to_string();
    let shift: u8 = parts[2].parse().ok()?;
    let scope = parts[3..].join("__");
    if !matches!(entity.as_str(), "audit" | "macro" | "maturity" | "scrap") {
        return None;
    }
    if !valid_date(&date) || !(1..=3).contains(&shift) || scope.is_empty() {
        return None;
    }
    Some((entity, date, shift, scope))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn audit_id_is_deterministic() {
        let a = record_id(Entity::Audit, "2026-12-26", 1, "076");
        let b = record_id(Entity::Audit, "2026-12-26", 1, "076");
        assert_eq!(a, b);
        assert_eq!(a, "audit__2026-12-26__1__076");
    }

    #[test]
    fn different_shift_or_auditor_gives_different_id() {
        assert_ne!(
            record_id(Entity::Audit, "2026-12-26", 1, "076"),
            record_id(Entity::Audit, "2026-12-26", 2, "076")
        );
        assert_ne!(
            record_id(Entity::Audit, "2026-12-26", 1, "076"),
            record_id(Entity::Audit, "2026-12-26", 1, "074")
        );
    }

    #[test]
    fn macro_is_one_global_id_per_shift() {
        assert_eq!(
            record_id(Entity::Macro, "2026-12-26", 1, "global"),
            "macro__2026-12-26__1__global"
        );
    }

    #[test]
    fn maturity_scopes_by_project_and_unit() {
        assert_eq!(
            record_id(Entity::Maturity, "2026-12-26", 1, "front-bumper__u12"),
            "maturity__2026-12-26__1__front-bumper__u12"
        );
    }

    #[test]
    fn rejects_invalid_dates_and_shifts() {
        assert!(!valid_date("2026-02-30")); // Feb 30 does not exist
        assert!(!valid_date("2026-13-01"));
        assert!(!valid_date("26-12-2026"));
        assert!(valid_date("2024-02-29")); // leap year
        assert!(!valid_date("2026-02-29")); // not a leap year
    }

    #[test]
    #[should_panic(expected = "invalid date")]
    fn record_id_panics_on_bad_date() {
        record_id(Entity::Audit, "2026-02-30", 1, "076");
    }

    #[test]
    #[should_panic(expected = "invalid shift")]
    fn record_id_panics_on_shift_4() {
        record_id(Entity::Audit, "2026-12-26", 4, "076");
    }

    #[test]
    fn scope_may_contain_separator_and_round_trips() {
        // Maturity scopes embed "__" ({project}__{unit}); parse re-joins
        // the trailing segments, so the ID stays unambiguous.
        let id = record_id(Entity::Audit, "2026-12-26", 1, "a__b");
        assert_eq!(id, "audit__2026-12-26__1__a__b");
        assert_eq!(
            parse_record_id(&id),
            Some(("audit".into(), "2026-12-26".into(), 1, "a__b".into()))
        );
    }

    #[test]
    fn parse_round_trips() {
        let id = record_id(Entity::Maturity, "2026-12-26", 3, "front-bumper__u12");
        assert_eq!(
            parse_record_id(&id),
            Some((
                "maturity".into(),
                "2026-12-26".into(),
                3,
                "front-bumper__u12".into()
            ))
        );
        assert_eq!(parse_record_id("garbage"), None);
        assert_eq!(parse_record_id("audit__2026-12-26__9__076"), None);
    }
}
