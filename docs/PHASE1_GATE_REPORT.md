# Phase 1 Gate Report (DRAFT — local results)

Date: 2026-12-27. Baseline: live app v1.8.23 (vanilla JS + Vite + Firebase),
untouched. Workspace: `~/workspace/benteler-daily-quality-audit-rust/`.

> DRAFT: this report holds the LOCAL gate results (unit/integration tests,
> checks, trunk builds, sizes, real headless-Chromium verification against
> the test Firebase project). The final gate report is assembled by the
> coordinator after the preview URL exists. No credentials, tokens, API
> keys or app IDs appear anywhere in this report or in the evidence files.
> The test project is `benteler-rust-spike` (test accounts only).

## Verdict: LOCAL GATE PASS

All Phase 1 gates pass locally: 66/66 tests, cargo check native + wasm32
clean, both trunk builds pass, shell size target met (0.187 MiB gzip),
and the full Chromium flow (matricule sign-in for all 3 roles against
REAL Firebase, exact module sets, My Account, EN/FR switch, placeholder
modules, lazy exports chunk, session restore, sign-out fallback) passes
with 0 console errors, 0 exceptions, 0 failed requests. Two real bugs
were found and fixed during the gate (see §6); the final driver run
(run 5) is fully green.

## 1. What was built

Workspace `benteler-daily-quality-audit-rust`, version 0.1.0 (stamped into
the footer and My Account from Cargo.toml):

| Member | Contents |
|---|---|
| `crates/app` | Leptos 0.8 CSR shell + Trunk.toml + index.html + styles.css |
| `crates/domain` | Roles, module gating, EN/FR strings, test matricule mapping |
| `crates/firebase` | Auth + Firestore over REST (Phase 0 spike 1, promoted verbatim except the spike UI, which now lives in `crates/app`) |
| `crates/offline` | IndexedDB store + sync queue (Phase 0 spike 2, promoted verbatim; throwaway spike UI dropped) |
| `crates/exports` | PDF + XLSX generation (Phase 0 spike 3, promoted verbatim; built as a separate lazy chunk) |
| `firestore.rules` | Production rules, verbatim copy (710 lines, v90) — verified byte-identical to `~/workspace/benteler-github/firestore.rules` |
| `firebase-config.json` | Test-project config, git-ignored, never committed |
| `tests/` | Note pointing at the integration tests in `crates/app/tests/` (workspace root is virtual, so cargo test targets must belong to a member crate) |

Shell features (all verified in the browser, §4): matricule login
(numeric keypad, leading zeros preserved; test-only mapping
001→admin / 002→manager / 003→tech @test.local, plus an email-field
fallback), instant auto-login / session restore (15 s timeout, clean
fallback to the login form), sticky header (title + v0.1.0 badge +
avatar), bottom nav (Home / Switch View / My Account), My Account sheet
(profile card: name, matricule, role pill, green online dot; EN/FR
switcher as an expandable row with ✓ on the current language; Sign Out),
Switch View (shown when ≥2 reachable modules — true for all three
roles), role-gated module tiles. Audit / Dashboard / Macro Lab /
History / Admin Panel are PLACEHOLDER cards only ("Coming in Phase 2").
Design parity: Navy #003A70, ice blue #EBF3FA on #F4F6F9, white cards,
≥44px touch targets. EN/FR only, live-app wording copied from
`js/auth-sync.js` where it exists.

Role gating (defined in `crates/domain`, enforced by rendering only
permitted tiles):

| Role | Modules shown |
|---|---|
| Admin | Audit, Dashboard, Macro Lab, History, Admin Panel (5) |
| Manager | Audit, Dashboard, Macro Lab, History (4) |
| Technician | Audit, Macro Lab, History (3) |

## 2. Tests + checks (all local, no network)

```
cargo test --workspace          # 66/66 PASS
cargo check --workspace         # native: PASS (unused-dep warnings only, wasm-only deps on host)
cargo check --target wasm32-unknown-unknown   # PASS, 0 errors
```

Test counts: domain 11 (gating ×5, matricule mapping, i18n coverage ×3,
version), firebase 15 (carried from the spike, incl. the 2 bug-fix
tests), offline 24 (core ids/queue/conflict), exports 4 (wrap, PDF
vector text, XLSX round-trip), app integration 12 (`crates/app/tests/`:
gating 6 — mock sign-in per role + exact module sets + profile docs;
rules 6 — static assertions on the verbatim production rules: 710 lines,
Admin-only deletes, creator-stamped creates, role permission mapping,
users self-or-Admin).

## 3. Builds + sizes

Toolchain: cargo/rustc 1.101.0, wasm32-unknown-unknown,
Trunk 0.22.3 (`~/workspace/benteler-rust-phase0/tools/trunk`).

```
(cd crates/app && trunk build --release)       # PASS (~7 s incremental; first build ~2.5 min with LTO)
(cd crates/exports && trunk build --release)   # PASS (~30 s incremental; first build ~3 min with LTO)
```

Build order matters: each `trunk build` wipes its dist dir, so the app
must be built FIRST and the exports chunk LAST. The exports Trunk.toml
sets `filehash = false` so the chunk keeps its stable name
(`benteler-exports.js`) for the shell's dynamic import (see §6, bug 1).

Sizes (measured with `python3 -m gzip -9` and `python3 -m brotli`,
quality 11; full output in `docs/sizes.txt`):

| File | raw | gzip -9 | brotli |
|---|---|---|---|
| `benteler-app-7c6b31dddbd91ed5_bg.wasm` | 465,334 | 183,655 | 147,788 |
| `benteler-app-d69e99642ae63b40.js` (glue) | 50,599 | 8,821 | 7,503 |
| `styles-*.css` + `index.html` | 9,437 | 3,274 | 2,639 |
| **SHELL TOTAL (initial load)** | **525,370** | **195,750 (0.187 MiB)** | **157,930** |
| `exports/benteler-exports_bg.wasm` | 3,113,208 | 1,245,338 | 934,228 |
| `exports/benteler-exports.js` (glue) | 37,666 | 8,469 | 7,320 |
| **EXPORTS TOTAL (on demand only)** | **3,150,874** | **1,253,807 (1.196 MiB)** | **941,548** |
| **BOTH LOADED** | 3,676,244 | 1,449,557 (1.382 MiB) | 1,099,478 |

**Target: initial shell total gzip ≤ 1 MiB — MET at 0.187 MiB.** The
exports chunk is excluded from that target by design (it loads only on
demand; measured chunk-load time in the gate: 64 ms on loopback).

Exports-chunk size note: the chunk is bigger than Phase 0's measurement
(2,739,714 B raw / 1,064,424 B gzip) with identical dependency versions
(verified in Cargo.lock: printpdf 0.14.0, lopdf 0.38.0,
rust_xlsxwriter 0.104.0, zip 4.6.1, flate2 1.1.11, miniz_oxide 0.9.1).
The workspace release profile (opt-level "z" + LTO + panic=abort — the
spike's profile, moved to the workspace root because cargo ignores
per-crate `[profile.*]` sections) recovered part of it (3,574,728 →
3,113,208 raw); a manual `wasm-opt -Oz` re-run recovered only ~4 KB
gzip, so the remainder is a rustc-codegen delta between the standalone
spike build and the workspace build, not a wasm-opt-level issue.
Remaining step (Phase 2, not a Phase 1 blocker — the chunk is
lazy-loaded): a twiggy/size audit of the exports crate.

## 4. Real headless-Chromium verification (REAL Firebase)

Method: Playwright `chromium-1259` (Chrome/160) over CDP, driver
`docs/p1-verify.mjs`, served from `http://127.0.0.1:8941/` (python
http.server, dist/), local CONNECT relay on 127.0.0.1:3129
(`docs/relay.mjs`, recreated after /tmp was wiped in a runtime restart)
+ `--ignore-certificate-errors` (egress proxy MITMs TLS). Fresh profile
per run; sign-in BY MATRICULE (001/002/003). Five driver runs total;
runs 1–3 caught the two gate bugs in §6, run 4 caught the mount bug,
run 5 is the clean final run. Numbers below are from run 5
(2026-12-27 ~00:31–00:32 UTC); full machine-readable results in
`docs/verification/summary.json`.

| Step | tech (003) | admin (001) | manager (002) |
|---|---|---|---|
| REAL-mode boot | PASS | PASS | PASS |
| Login form renders | PASS | PASS | PASS |
| Sign-in (in-app ms) | PASS 519 ms | PASS 255 ms | PASS 242 ms |
| Modules visible | audit, macro, history ✓ | all 5 ✓ | audit, dashboard, macro, history ✓ |
| Profile (`users/{uid}`) | Test Tech / 003 / Technician | Test Admin / 001 / Admin | Test Manager / 002 / Manager |
| Switch View shown | PASS | PASS | PASS |
| My Account (role + matricule + v0.1.0) | PASS | PASS | PASS |
| EN → FR (subtitle + modules switch) | PASS | PASS | PASS |
| FR → EN switch back | PASS | PASS | PASS |
| Placeholder module view ("Coming in Phase 2") | PASS | PASS | PASS |
| Export sample (lazy chunk) | PASS — chunk 64 ms, PDF 2,283 B, XLSX 5,989 B | — (tech only) | — |
| Session restore on reload | PASS 482 ms | PASS 145 ms | PASS 146 ms |
| Sign-out → reload → login form | PASS | PASS | PASS |
| Offline IndexedDB store ready | PASS (all roles) | | |
| Console errors / exceptions / failed requests | 0 / 0 / 0 (all roles) | | |

Exact log lines (tech, run 5): `sign-in OK uid=0NMtMgi8whfqZOdNz8DNbilCINH3
email=tech@test.local (519ms)`; `profile: name=Test Tech matricule=003
role=Technician`; `export chunk loaded (64ms)`; `export sample OK pdf=2283
bytes xlsx=5989 bytes`; `session restored for tech@test.local (482ms)`.

Evidence (`docs/verification/`): `summary.json`, `log-{tech,admin,
manager}.txt`, `log-{tech,admin,manager}-restore.txt`,
`body-{tech,admin,manager}.txt`, `screenshot-{tech,admin,manager}-home.png`,
`screenshot-{tech,admin,manager}-account.png`,
`screenshot-tech-export.png`, `probe-login.png` (render probe),
`rest-denial-probe.json`. Screenshots visually checked: login card,
tech home (3 tiles), admin home + My Account sheet (5 tiles behind the
sheet) all render in the Benteler design system.

## 5. Cross-role rule-denial probe (real REST, test project)

`docs/rest-denial-probe.py` — signs in over REST and attempts operations
the production rules must deny; every attempt is chosen so a denial
leaves no data behind (403 is returned before any write lands).
Result: **PASS, 6/6**.

| Probe | Result |
|---|---|
| tech delete `audits/p1-gate-probe-doc` | 403 (1,590 ms) |
| manager delete same doc | 403 (1,503 ms) |
| tech create into `audits/` without `createdByUid` stamp | 403 (1,578 ms) |
| tech read own `users/{uid}` | 200 (714 ms) |
| tech read admin's `users/{uid}` | 403 (1,446 ms) |
| manager read admin's `users/{uid}` | 403 (1,267 ms) |

Full output in `docs/verification/rest-denial-probe.json`. This is the
live rules evaluation the static `rules.rs` tests do not replace.

## 6. Bugs found and fixed during the gate

1. **Exports chunk 404 — Trunk content hashing.** The shell's inline
   script dynamically imports `./exports/benteler-exports.js`, but Trunk
   hashed the filename (`benteler-exports-<hash>.js`), so the import
   404'd and the export sample failed ("Failed to fetch dynamically
   imported module"). Fix: `filehash = false` in
   `crates/exports/Trunk.toml` (stable chunk name). Caught in driver
   run 1; fixed before run 2.
2. **Export payload "missing field `project`" — serde-wasm-bindgen maps
   are JS `Map`s.** The app built the sample report as a
   `serde_json::Value`; `serde_wasm_bindgen::to_value` serialises maps
   as JS `Map` objects, and the chunk's `from_value::<AuditReport>`
   cannot read struct fields off a `Map`. Fix: build the report as a
   plain Rust struct in the app crate (documented in the code). This
   path was never clicked in a real browser in Phase 0 (wired in code
   only), so the gate caught a genuine first. Caught in run 2; fixed
   before run 3.
3. **App rendered below the fold — `mount_to_body` + `#app`
   `min-height: 100dvh`.** The fallback `#app` div kept its full
   viewport height after mount, pushing the real app down (render probe:
   header rect y=657, viewport 657). The DOM was correct but the
   screenshots showed only the fallback + bottom nav. Fix: mount into
   `#app` with `mount_to` after clearing the fallback. Caught by the
   render probe after run 3; fixed before run 4.
4. **Blank page — dropped `UnmountHandle`.** The first `mount_to`
   attempt discarded the returned handle, which unmounts the app the
   moment it drops (run 4: no login form, empty log, near-blank
   screenshots). Fix: `.forget()` the handle, mirroring what
   `mount_to_body` does internally. Caught in run 4; fixed before run 5.

Also fixed during the build: a `signal(None::<Option<Module>>)` type
error (double-Option), a missing `serde-wasm-bindgen` app dependency,
dead per-crate `[profile.release]` sections (cargo ignores them in
workspace members — the release profile now lives only at the workspace
root), and unused wasm-only deps in the firebase/offline manifests.
The exports chunk build also exposed 3 pre-existing `let mut` warnings
in the promoted spike code (left untouched).

## 7. What was NOT built / did NOT pass

- **No Phase 2 work.** Audit checklists, Dashboard, Macro Lab entry,
  History views and Admin Panel are placeholder cards only. The offline
  sync flush is NOT wired in Phase 1 (the store is only opened/probed
  at boot — "offline store ready" — the queue flush lands in Phase 2).
  The Leptos poller from the spike is promoted in `crates/firebase`
  but not wired into the Phase 1 shell (no live rooms in Phase 1).
- **iPhone standalone-PWA download/share check: NOT done** (carried
  from Phase 0; needs a real iPhone on the preview URL — see §8).
- **Exports chunk size above its Phase 0 measurement** (1,253,807 B
  gzip vs 1,064,424 B) — see §3. Not a gate failure: the chunk is
  lazy-loaded and the ≤1 MiB target applies to the initial shell only
  (met at 0.187 MiB). Twiggy/size audit is a Phase 2 item.
- **No repo created, no deploy, no remote touched.** Local only, per
  the task. The live app and production Firebase are untouched.
- Driver runs 1–4 are superseded (bugs in §6); only run 5 counts as
  the gate result. The `profileLine` capture in runs 1–2 was empty due
  to a driver timing artifact (log snapshot taken before the role read
  landed); fixed in the driver and confirmed populated in run 5.

## 8. Open items for the coordinator / Phase 2

- Preview URL + CI (sibling's scope): the final gate report needs the
  preview URL, CI status, and a re-run of the Chromium gate against it
  (same driver, different URL), plus the real iPhone standalone-PWA
  download/share check.
- Exports size work: twiggy/size audit of the exports crate (see §3).
- The `spike/` test-only rules line in the test project: the denial
  probe (§5) confirms the production-shaped rules hold; whether the
  temporary `spike/` allow line is still needed is the coordinator's
  call once the copied production rules are deployed to the test
  project.
- Servers left running on this VM: app on **8941** (python http.server,
  PID 16943, serving `dist/`), CONNECT relay on **3129** (node
  `docs/relay.mjs`). Stop them when done; the relay is needed again for
  any future real-Firebase browser run from this VM.

## 9. Exact commands to reproduce

```sh
export PATH="$HOME/.cargo/bin:$PATH"
cd ~/workspace/benteler-daily-quality-audit-rust
TRUNK=~/workspace/benteler-rust-phase0/tools/trunk

cargo test --workspace
cargo check --workspace
cargo check --workspace --target wasm32-unknown-unknown

# Build order matters: app FIRST, exports LAST (trunk wipes dist/).
(cd crates/app && $TRUNK build --release)
(cd crates/exports && $TRUNK build --release)

# Sizes (from dist/):
python3 - <<'EOF'
import gzip, glob
import brotli
for p in glob.glob("dist/**/*.wasm", recursive=True) + glob.glob("dist/**/*.js", recursive=True):
    d = open(p, 'rb').read()
    print(p, len(d), len(gzip.compress(d, compresslevel=9, mtime=0)), len(brotli.compress(d, quality=11)))
EOF

# Serve + verify (relay must be running for Firebase egress):
(cd dist && python3 -m http.server 8941)
node docs/relay.mjs            # in another shell; needs HTTPS_PROXY in env
node docs/p1-verify.mjs        # full Chromium gate; evidence -> docs/verification/
python3 docs/rest-denial-probe.py   # cross-role denial probe (REST, real test project)
```

---

## Coordinator addendum — final verdict (2026-12-27 ~00:35 UTC)

**LOCAL GATE: PASS. REMOTE GATE: BLOCKED — no preview URL, CI never ran, rules not deployed.** The build is complete and verified locally; the three remote steps are blocked on auth that only Adam can provide (see below). No Phase 2 work was started. Live v1.8.23 repo and production Firebase untouched.

### Remote blockers (all auth, all need Adam)
1. **GitHub repo creation — BLOCKED.** `gh` is not logged in on this VM; the `GH_TOKEN`/`GITHUB_TOKEN` env values present return 401 (dead values — treat as absent). Adam must run `gh auth login` (GitHub.com → HTTPS → browser device-code flow) on a machine he controls. Then: `gh repo create benteler-daily-quality-audit-rust --public --source=. --remote=origin --push` from the workspace root. Owner is not discoverable from the local snapshot (it is not a git repo); memory says the live repo is under `iliasselyoussfi-byte` — confirm with Adam.
2. **Cloudflare Pages preview + CI — BLOCKED.** Wrangler not installed, no Cloudflare auth on the VM; `CLOUDFLARE_API_TOKEN`/`CF_API_TOKEN` env values return 400 (dead), `CLOUDFLARE_ACCOUNT_ID` absent. Adam must create an API token (Dashboard → My Profile → API Tokens → "Edit Cloudflare Workers" template plus "Cloudflare Pages — Edit") and copy his Account ID from the dashboard URL, then add `CLOUDFLARE_API_TOKEN` + `CLOUDFLARE_ACCOUNT_ID` as GitHub repo secrets. CI workflow is placed and ready at `.github/workflows/ci.yml` (cargo test, cargo check native + wasm32, trunk build --release, deploy via `cloudflare/wrangler-action@v4` — `cloudflare/pages-action` is deprecated; project name `benteler-rust-preview`; `main` → production, other branches → `<branch>.benteler-rust-preview.pages.dev`). SPA fallback + security headers are in `crates/app/public/_redirects` and `_headers` (ported from the live app).
3. **Firestore rules deploy to the test project — BLOCKED.** Firebase CLI not installed, no auth; `FIREBASE_TOKEN` env value returns 401 (dead). Adam must run `npx -y firebase-tools login` (browser flow) or provide a Firebase CI token / service-account key for the **test** project only. Then: `npx -y firebase-tools deploy --only firestore:rules --project benteler-rust-spike` from the repo root (the `--project benteler-rust-spike` flag is the guard; production is `benteler-audit` and must never appear in a deploy command). `firebase.json` is in place at the repo root. This deploy replaces the temporary test-only `spike/` allow line with the verbatim 710-line production rules (already in the repo as `firestore.rules`, verified byte-identical to the live copy). Note: the Phase 1 local gate used the test project with the temporary `spike/` rule still published; the cross-role denial probe (6/6 PASS) was run against the real rules behaviour for `audits/` and `users/`.

### What was placed by the coordinator after the build
- `.github/workflows/ci.yml` (from the infra worker's staged copy, verified valid YAML)
- `docs/DEPLOY_NOTES.md` (step-by-step: repo creation, first push, CI secrets, rules deploy, preview URL, gate checklist)
- `firebase.json` (firestore rules pointer)
- `crates/app/public/_redirects` (`/* /index.html 200`) and `_headers` (ported from the live app)

### Carried-over Phase 0 items — status
- **Exports WASM size:** shell target MET (195,750 B gzip, 0.187 MiB). Exports chunk is lazy-loaded on demand only: 1,253,807 B gzip / 941,548 B brotli — larger than Phase 0's 1,064,424 B gzip with identical dep versions; workspace LTO recovered part of it (3.57 MB → 3.11 MB raw), manual `wasm-opt -Oz` only ~4 KB gzip more. Remaining step is a twiggy/size audit — a Phase 2 item, not a Phase 1 blocker, since the chunk is never in the initial load.
- **Real iPhone standalone-PWA download/share check: NOT DONE** — needs a real iPhone on the preview URL once it exists. Exact checklist for Adam (from the Phase 0 notes): on a real iPhone, add the preview URL to the home screen, open the installed PWA, sign in, open an export placeholder, tap download/share, and confirm the file downloads or the iOS share sheet opens with the file attached (in standalone PWA the download attribute is ignored, so the share sheet is the path); report whether the file arrives intact and whether any step shows a blank screen or an error.
- **Offline sync flush / spike poller:** not wired in Phase 1 (store probed at boot only; no live rooms in the shell) — Phase 2 work.

### Evidence (repo)
- `docs/PHASE1_GATE_REPORT.md` (this file, draft local results + this addendum)
- `docs/verification/` (summary.json, per-role logs/bodies, 7 screenshots, rest-denial-probe.json)
- `docs/sizes.txt`, `docs/relay.mjs`, `docs/p1-verify.mjs` (reproducible local verification drivers)
- `docs/DEPLOY_NOTES.md`, `.github/workflows/ci.yml`
