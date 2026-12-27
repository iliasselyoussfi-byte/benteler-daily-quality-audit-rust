//! Integration tests: the production `firestore.rules` copied verbatim
//! into this repo root (710 lines, v90 hardened release) carries the
//! cross-role denial shape the app relies on.
//!
//! These are STATIC assertions on the rules text — they prove the copied
//! file is the production rules and that the deny patterns exist. They do
//! NOT replace a live rules evaluation: the real denial proof is the REST
//! probe in `docs/PHASE1_GATE_REPORT.md` (tech commit to `audits/` -> 403,
//! manager delete of `audits/` -> 403, against the test project), plus the
//! Phase 0 real-mode re-verification that first established those denials.

/// The copied production rules (workspace root `firestore.rules`).
const RULES: &str = include_str!("../../../firestore.rules");

fn section(rules: &str, marker: &str) -> String {
    // Return the `match /...` block starting at `marker`, up to the next
    // `match /` at the same indent (good enough for assertion scoping).
    let start = rules.find(marker).unwrap_or_else(|| panic!("marker not found: {marker}"));
    let rest = &rules[start..];
    let end = rest[marker.len()..]
        .find("\n    match /")
        .map(|i| i + marker.len())
        .unwrap_or(rest.len());
    rest[..end].to_string()
}

/// Return a single `function ... { ... }` body (up to its closing brace
/// at 4-space indent) — scoping that stays inside the function, unlike
/// `section` which runs to the next `match`.
fn function_body(rules: &str, marker: &str) -> String {
    let start = rules.find(marker).unwrap_or_else(|| panic!("marker not found: {marker}"));
    let rest = &rules[start..];
    let end = rest.find("\n    }\n").map(|i| i + 6).unwrap_or(rest.len());
    rest[..end].to_string()
}

#[test]
fn rules_file_is_the_production_v90_file() {
    assert_eq!(RULES.lines().count(), 710, "rules line count changed — re-copy verbatim from the live snapshot");
    assert!(RULES.starts_with("rules_version = '2';"));
    assert!(RULES.contains("BENTELER Daily Quality Audit — Firestore rules, v90 hardened release."));
    assert!(RULES.contains("service cloud.firestore {"));
}

#[test]
fn rules_audit_history_create_requires_writer_and_creator_stamp() {
    let s = section(RULES, "match /audit_history/{docId} {");
    // Only audit writers (audit perm or admin) may create, and the doc
    // must be stamped with the signer's own uid.
    assert!(s.contains("allow create: if canWriteAudit()"));
    assert!(s.contains("request.resource.data.createdByUid == request.auth.uid"));
    // Update is creator-or-Admin only, with frozen identity fields.
    assert!(s.contains("allow update: if canWriteAudit() && isCreatorOrAdmin()"));
    assert!(s.contains("frozenField(resource.data, request.resource.data, 'productionDate')"));
    // Delete is Admin-only: a technician or manager cannot delete history.
    assert!(s.contains("allow delete: if isAdmin();"));
}

#[test]
fn rules_macro_history_and_rooms_deny_non_admin_delete() {
    for marker in ["match /macro_history/{docId} {", "match /macro_shifts/{roomId} {"] {
        let s = section(RULES, marker);
        assert!(s.contains("allow delete: if isAdmin();"), "{marker} delete is not Admin-only");
    }
    let s = section(RULES, "match /macro_history/{docId} {");
    assert!(s.contains("allow create: if canWriteMacro()"));
}

#[test]
fn rules_role_permission_shape_denies_cross_role_access() {
    // Legacy role mapping: only 'admin' holds the 'admin' permission, so
    // only Admin reaches isAdmin() gates (delete, Admin Panel data).
    assert!(RULES.contains("(role == 'admin' && p in ['audit', 'macro', 'manager', 'admin'])"));
    // A plain technician holds only the 'audit' permission: no macro
    // write, no manager/admin permission.
    assert!(RULES.contains("(role == 'technician' && p == 'audit')"));
    assert!(RULES.contains("function isAdmin() {"));
    // Audit reads include manager/responsable (dashboard read-only);
    // audit WRITES do not.
    assert!(RULES.contains("function canWriteAudit() {"));
    let w = function_body(RULES, "function canWriteAudit() {");
    assert!(w.contains("hasPerm('audit') || hasPerm('admin')"));
    assert!(!w.contains("responsable"), "responsable must never write audits");
    assert!(!w.contains("manager"), "manager must never write audits");
}

#[test]
fn rules_users_docs_are_self_or_admin_only() {
    let s = section(RULES, "match /users/{uid} {");
    // A user can get their own profile (or an Admin any profile); listing
    // users is Admin-only; hard delete is denied outright (tombstone only).
    assert!(s.contains("allow get: if isSignedIn() && (request.auth.uid == uid || isAdmin());"));
    assert!(s.contains("allow list: if isAdmin();"));
    assert!(s.contains("allow delete: if false;"));
    // Profile update is Admin-only, except the owner updating only their
    // own signature / last-seen fields.
    assert!(s.contains("allow update: if isAdmin()"));
    assert!(s.contains("signatureStrokesJson"));
}

#[test]
fn rules_maturity_and_weekly_summaries_exist() {
    // The 710-line file includes the macro_maturity block (v1.2.0) and
    // weekly summaries (v87) the app depends on.
    assert!(RULES.contains("match /macro_maturity/{docId} {"));
    assert!(RULES.contains("match /weekly_summaries/{docId} {"));
    assert!(RULES.contains("match /audit_trail/{docId} {"));
}
