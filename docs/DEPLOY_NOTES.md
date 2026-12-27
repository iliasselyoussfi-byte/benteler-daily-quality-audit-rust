# Phase 1 deploy notes — BENTELER Rust rebuild (`benteler-daily-quality-audit-rust`)

Prepared 2026-12-26 by the infra worker. **Investigation + prepared artifacts only:
no repo was created, nothing was pushed, nothing was deployed, no Firebase
rules were changed, no remote write of any kind was made.** The live app
(v1.8.23, repo snapshot `~/workspace/benteler-github/`, production Firebase
project `benteler-audit`) was not touched.

Staged files (this directory — note `/tmp` is a tmpfs and is wiped on VM
restart, so copy these into the workspace before relying on them):
- `ci.yml` → place at `.github/workflows/ci.yml` in the new repo
- `plan.txt` → extracted text of the rebuild plan PDF (reference only)

## 0. Auth inventory — what exists on this VM (2026-12-26 ~23:50 UTC)

| Service | Status | Evidence (exact, redacted) |
|---|---|---|
| GitHub CLI (`gh` 2.102.0) | **NOT logged in** | `gh auth status` → "You are not logged into any GitHub hosts. To log in, run: gh auth login". No `~/.config/gh/` directory. |
| GitHub token env vars | **Present but INVALID** | `GH_TOKEN` and `GITHUB_TOKEN` are set (34 chars each) but `curl api.github.com/user` with either returns **401**. `gh api user` also fails. The values are unusable (placeholder/expired/revoked). Do not rely on them. |
| Cloudflare (`wrangler`) | **NOT installed, no auth** | `wrangler: command not found`; `npx --no-install wrangler` → package not present. No `~/.wrangler`, no `~/.config/.wrangler`. |
| Cloudflare token env vars | **Present but INVALID** | `CLOUDFLARE_API_TOKEN` and `CF_API_TOKEN` are set (37 chars each) but `api.cloudflare.com/client/v4/user/tokens/verify` returns **400** for both (malformed/not a real token). `CLOUDFLARE_ACCOUNT_ID` is absent. |
| Firebase CLI | **NOT installed, no auth** | `firebase: command not found`; `npx --no-install firebase-tools` → package not present. No `~/.config/configstore/firebase-tools.json`, no `~/.cache/firebase`. |
| Firebase token env var | **Present but INVALID** | `FIREBASE_TOKEN` is set (27 chars) but `firebase.googleapis.com/v1beta1/projects/benteler-rust-spike` returns **401**. |
| Rust toolchain | **Works** | `cargo 1.101.0`, `trunk 0.22.3` (prebuilt binary at `~/workspace/benteler-rust-phase0/tools/trunk`), `wasm32-unknown-unknown` target installed. |
| Node/npm | **Works** | `node v24.22.1`, `npm 10.9.4`. `npx -y <tool>` can fetch CLIs on demand. |

**Bottom line: all three services are blocked on auth. There is no working
credential for any of them on this VM.** The env vars that look like tokens
are dead values — treat them as absent.

## 1. Blockers — exactly what Adam must do (one line each)

1. **GitHub repo creation — BLOCKED on `gh` login.** Adam (or an agent on his
   logged-in machine) runs: `gh auth login` — then choose GitHub.com → HTTPS →
   "Login with a web browser" and complete the device-code flow in his browser.
2. **Cloudflare Pages deploy — BLOCKED on a real API token + account ID.**
   Adam creates a token at Cloudflare Dashboard → My Profile → API Tokens →
   Create Token → template "Edit Cloudflare Workers", then adds the
   "Cloudflare Pages — Edit" permission; and copies his Account ID from the
   dashboard URL (`dash.cloudflare.com/<ACCOUNT_ID>/...`).
3. **Firebase rules deploy — BLOCKED on Firebase login.** Adam (or an agent on
   his logged-in machine) runs `npx -y firebase-tools login` (browser flow) or
   provides a Firebase CI token (`firebase login:ci`) / service-account key for
   the **test** project only.

Nothing else is missing: the repo name, the test project, the rules source
file and the CI workflow are all ready.

## 2. Create the GitHub repo (after blocker 1 is fixed)

Owner is **not discoverable from the local snapshot**: `~/workspace/benteler-github/`
is a plain file snapshot, not a git repository (`git remote -v` → "fatal: not a
git repository"), so it has no remote/owner. The account known from memory to
hold the live app repo is `iliasselyoussfi-byte` — confirm with Adam that the
new repo goes under the same account.

From the workspace root (once the sibling builder finishes it), with `gh`
logged in:

```bash
cd ~/workspace/benteler-daily-quality-audit-rust
gh repo create benteler-daily-quality-audit-rust --public --source=. --remote=origin --push
```

`--source=. --remote=origin --push` initialises git, adds the remote and
pushes `main` in one step. It touches ONLY the new repo — the live repo is a
separate snapshot with no git remote and is never a push target.

Without `gh` (web-UI fallback): GitHub → New repository → name
`benteler-daily-quality-audit-rust` → Public → Create, then:

```bash
cd ~/workspace/benteler-daily-quality-audit-rust
git init -b main
git add -A && git commit -m "Phase 1: foundations scaffold"
git remote add origin https://github.com/<OWNER>/benteler-daily-quality-audit-rust.git
git push -u origin main
```

Replace `<OWNER>` with the confirmed account name. Do NOT point any remote at
the live app's repository.

## 3. Cloudflare Pages project

- **Project name:** `benteler-rust-preview` (used in `ci.yml`).
- **Create it first** in the Cloudflare dashboard (Workers & Pages → Create →
  Pages → Upload assets) with production branch `main` — or let the first CI
  deploy create it automatically (`wrangler pages deploy` creates a missing
  project; in CI it uses defaults, production branch `main`).
- **Deploy model:** every push builds and deploys. Pushes to `main` → the
  production deployment; pushes to any other branch → a preview deployment at
  `https://<branch>.benteler-rust-preview.pages.dev`. Pull requests only run
  tests/build (no deploy — fork PRs cannot read the secrets).
- The rebuild plan (§1, §5) says only "separate Worker / preview URL" — it does
  not name Pages vs Worker. **Pages is the implementation chosen for Phase 1**
  (static Trunk `dist/`, no server code). If Adam later wants a Worker instead,
  the CI deploy step is the only thing that changes.
- `cloudflare/pages-action` is **deprecated** (last release v1.5.0). The
  workflow uses `cloudflare/wrangler-action@v4`, the supported replacement.
  Manual equivalent (needs a logged-in wrangler or the two env vars):
  `CLOUDFLARE_ACCOUNT_ID=<id> npx -y wrangler pages deploy dist --project-name benteler-rust-preview --branch <branch>`

### SPA files the repo needs (builder/coordinator to add)

Trunk copies everything in `public/` into `dist/`, so these live in the repo:

- `public/_redirects` — one line, the SPA fallback:
  ```
  /*  /index.html  200
  ```
- `public/_headers` — copy the live app's `_headers` (security headers + CSP
  allowing `*.googleapis.com`, `identitytoolkit.googleapis.com`,
  `securetoken.googleapis.com`, `*.firebaseio.com`; `Cache-Control: no-cache`
  for the service worker) and drop the `/sw.js` rule until the PWA shell lands
  in Phase 5. Cloudflare Pages serves brotli/gzip automatically for text
  assets; no extra config needed. Note: Pages `_headers` uses the same format
  as Workers static assets, so the live file ports almost verbatim.

### CI secrets (repo Settings → Secrets and variables → Actions)

| Secret | Value source |
|---|---|
| `CLOUDFLARE_API_TOKEN` | Token from blocker 2 ("Edit Cloudflare Workers" template + "Cloudflare Pages — Edit" permission) |
| `CLOUDFLARE_ACCOUNT_ID` | Account ID from the dashboard URL |

`GITHUB_TOKEN` is automatic — do not add it. The workflow file is
`ci.yml` in this directory; place it at `.github/workflows/ci.yml`.

**Preview URL:** after the first push, the workflow run log prints the Pages
deployment URL; the dashboard (Workers & Pages → `benteler-rust-preview` →
Deployments) lists every preview/production URL. Branch previews follow
`https://<branch>.benteler-rust-preview.pages.dev`.

## 4. Firebase rules deploy — TEST project only

- **Source file:** copy `~/workspace/benteler-github/firestore.rules`
  (710 lines, verified) into the new repo as `firestore.rules`. **Copy, never
  edit the live file.** This copy replaces the temporary test-only `spike/`
  allow line currently published on the test project (`match /spike/{docId}
  { allow read, write: if request.auth != null; }`).
- **Repo also needs `firebase.json`** at the root (does not exist in the Phase 0
  spike — the spike used console-published rules):
  ```json
  { "firestore": { "rules": "firestore.rules" } }
  ```
- **Exact command** (after blocker 3 is fixed, from the repo root):
  ```bash
  npx -y firebase-tools deploy --only firestore:rules --project benteler-rust-spike
  ```
  The `--project benteler-rust-spike` flag is the guard: it targets the TEST
  project. Production is `benteler-audit` — that name must never appear in a
  deploy command for this track. Double-check the `--project` value in the
  terminal before pressing Enter; `firebase deploy --only firestore:rules`
  without `--project` would use whatever project `firebase.json`/`.firebaserc`
  defaults to, so always pass it explicitly.
- **Do NOT run a deploy from this VM until Firebase login works** — there is
  no valid credential here today.
- After deploying, verify in the Firebase console (test project → Firestore →
  Rules) that the published rules show the production shape and the `spike/`
  test-only line is gone.

## 5. Test-project reachability check (done 2026-12-26, read-only)

- `GET https://firestore.googleapis.com/v1/projects/benteler-rust-spike/databases/(default)/documents/spike`
  with no auth → **HTTP 403** (expected: unauthenticated). Same 403 for
  `benteler-audit` with no auth.
- `POST https://identitytoolkit.googleapis.com/v1/accounts:lookup` with no key
  → **HTTP 411** (endpoint reachable, needs a request body).
- Conclusion: Google's Firebase endpoints are reachable from this VM; no
  credentials were used and no writes were attempted. Project existence and
  real-mode Auth/Firestore behaviour were already proven by the Phase 0
  real-mode re-verification (2026-12-26 ~23:41 UTC, all three test roles
  signed in, UI write + read-back passed, 0 console errors) — that stands as
  the project proof, not this 403.

## 6. Phase 1 gate checklist (for the coordinator)

- [ ] Repo `benteler-daily-quality-audit-rust` exists, public, `main` pushed.
- [ ] `CLOUDFLARE_API_TOKEN` + `CLOUDFLARE_ACCOUNT_ID` set as repo secrets.
- [ ] First CI run green: `cargo test`, `cargo check` (native + wasm32),
      `trunk build --release`, Pages deploy; preview URL opens.
- [ ] `public/_redirects` + `public/_headers` present; deep link (e.g. preview
      URL + `/audit`) loads the app instead of a 404.
- [ ] Copied `firestore.rules` deployed to `benteler-rust-spike` only;
      temporary `spike/` rule line gone (console check).
- [ ] All three test roles sign in on the preview URL and see only their
      permitted modules; rules reject cross-role writes (emulator/unit tests
      per the plan's Phase 1 gate).
- [ ] Still open (not gate blockers): iPhone download/share check on the
      preview URL; exports WASM gzip ≤ 1 MiB (Phase 0 measured ~1.02 MiB).
