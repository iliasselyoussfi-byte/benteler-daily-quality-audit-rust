# BENTELER Daily Quality Audit — Rust rebuild (Phase 1: Foundations)

Independent Rust/WASM rebuild of the BENTELER Daily Quality Audit app
(live: vanilla JS + Vite + Firebase, v1.8.23). **The live app is untouched
by this repo.** Phase 1 was approved after the Phase 0 gate (see
`~/workspace/benteler-rust-phase0/PHASE0_GATE_REPORT.md`); Phase 2 (Daily
Audit entry + Dashboard + Macro Lab) starts only after the Phase 1 gate
passes and Adam reviews it.

## Phase 1 scope

- Clean Rust workspace (`crates/app`, `crates/domain`, `crates/firebase`,
  `crates/offline`, `crates/exports`), Leptos 0.8 CSR + Trunk, version
  from Cargo.toml (stamped into the footer and My Account).
- Parity design system: Benteler Navy `#003A70`, ice blue `#EBF3FA` on
  `#F4F6F9`, white cards, sticky header, bottom nav, ≥44px touch targets.
  EN/FR only — no Arabic in the app.
- Matricule login, instant auto-login / session restore (15 s timeout,
  clean fallback to the login form), My Account sheet (profile card, EN/FR
  switcher as an expandable row with ✓, Sign Out), Switch View (shown when
  the user has ≥2 reachable modules), role/module gating.
- Audit, Dashboard, Macro Lab, History and Admin Panel are **PLACEHOLDER
  cards only** in Phase 1 ("coming in Phase 2"). No checklists, no
  dashboards, no Macro entry yet.
- Production `firestore.rules` (710 lines, v90) copied verbatim to the repo
  root for reference; the test project `benteler-rust-spike` carries its
  own rules (see below).
- Exports (PDF + XLSX) are a **separate lazy-loaded WASM chunk**
  (`dist/exports/`), never in the initial shell bundle — see
  `crates/exports/README.md`.

## Roles and modules

| Role | Audit | Dashboard | Macro Lab | History | Admin Panel |
|---|---|---|---|---|---|
| Admin | ✓ | ✓ | ✓ | ✓ | ✓ |
| Manager | ✓ | ✓ | ✓ | ✓ | — |
| Technician | ✓ | — | ✓ | ✓ | — |

Defined in `crates/domain` (`modules_for_role`), enforced by rendering
only permitted tiles — a user never sees a module their role forbids.

## Test accounts (TEST-ONLY — test project `benteler-rust-spike`)

| Matricule | Email | Password | Role |
|---|---|---|---|
| 001 | admin@test.local | Test123456 | Admin |
| 002 | manager@test.local | Test123456 | Manager |
| 003 | tech@test.local | Test123456 | Technician |

Login takes a **matricule** and maps it to the test account email
(`crates/domain::test_email_for_matricule`) — this mapping is test-only
and must be replaced by the real matricule→account resolution before any
production use. An "Use email instead" link offers a direct email field.
Leading zeros are preserved (matricules are strings, never numbers).

`firebase-config.json` (the test project's web config) lives at the repo
root, is **git-ignored, and must never be committed**. Its apiKey/appId
and any token must never appear in any report or log. Without it the app
runs in MOCK mode (in-memory backend, same 3 test accounts).

## Build / test / serve

Prerequisites: cargo/rustc 1.101.0 (`~/.cargo/bin` on PATH),
`wasm32-unknown-unknown` target, Trunk 0.22.3
(`~/workspace/benteler-rust-phase0/tools/trunk`).

```sh
export PATH="$HOME/.cargo/bin:$PATH"
TRUNK=~/workspace/benteler-rust-phase0/tools/trunk

cargo test            # workspace: domain gating + i18n + firebase mock + offline core + exports
cargo check           # native
cargo check --target wasm32-unknown-unknown   # wasm

# Shell build (from the workspace root)
(cd crates/app && $TRUNK build --release)          # -> dist/
# Exports chunk build (separate lazy chunk)
(cd crates/exports && $TRUNK build --release)      # -> dist/exports/
# BUILD ORDER MATTERS: each `trunk build` wipes its dist dir, so build the
# app FIRST and the exports chunk LAST (otherwise the app build deletes
# dist/exports/). The exports Trunk.toml sets filehash = false so the chunk
# keeps its stable name (benteler-exports.js), which the shell's dynamic
# import relies on.

# Serve locally and open in a browser (loopback)
cd dist && python3 -m http.server 8941   # http://127.0.0.1:8941/
```

Size accounting (see `docs/PHASE1_GATE_REPORT.md`): measure with
`gzip -9` and brotli (`python3 -m brotli`). Target: initial shell total
gzip ≤ 1 MiB (exports chunk excluded — it loads only on demand).

## What Phase 2 will add

Daily Audit entry (checklist, Save/History/Report/Menu bottom nav),
Dashboard, Macro Lab entry + passations, History views, Admin Panel,
offline sync wiring (the `benteler-offline` store/queue is promoted in
Phase 1 but only probed at boot; the flush is wired in Phase 2), and the
real iPhone standalone-PWA download/share check on the preview URL.

## Layout

```
Cargo.toml            workspace (version 0.1.0, stamped into the UI)
firestore.rules       production rules, verbatim copy (710 lines, v90)
firebase-config.json  test-project config (git-ignored, never commit)
crates/app/           Leptos CSR shell + Trunk.toml + index.html + styles.css
crates/domain/        roles, gating, EN/FR strings, test matricule mapping
crates/firebase/      Auth + Firestore over REST (Phase 0 spike 1, promoted)
crates/offline/       IndexedDB store + sync queue (Phase 0 spike 2, promoted)
crates/exports/       PDF + XLSX generation (Phase 0 spike 3, promoted; lazy chunk)
docs/                 PHASE1_GATE_REPORT.md (local gate results)
tests/                (integration tests live in crates/app/tests/ — the
                       workspace root is virtual, so cargo test targets
                       must belong to a member crate)
```
