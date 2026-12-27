# tests/

Integration tests for this workspace live in `crates/app/tests/`:

- `gating.rs` — sign-in as each test role against the mock backend, role
  read from `users/{uid}`, exact module sets per role.
- `rules.rs` — static assertions on the verbatim production
  `firestore.rules` (710 lines): cross-role denial shape
  (Admin-only deletes, creator-stamped creates, role permission mapping).

They live there (not here) because the workspace root is a virtual
manifest: cargo test targets must belong to a member crate. Run them with
`cargo test` from the workspace root.
