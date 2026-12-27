//! benteler-app — Phase 1 shell (Leptos CSR + Trunk).
//!
//! Login (matricule, test accounts only) -> home with role-gated module
//! tiles -> My Account sheet -> sign out. Phase 2 modules (Audit entry,
//! Dashboard, Macro Lab) are PLACEHOLDER cards only ("coming in Phase 2").
//!
//! Boot: fetch `firebase-config.json` (Trunk copy-file asset). Real config
//! present -> REAL mode against the test project `benteler-rust-spike`;
//! missing / placeholder -> MOCK mode (in-memory backend, same 3 test
//! accounts). Session restore uses the fixed path from the Phase 0 spike
//! (15 s fetch timeout, no lock held across network, clean fallback to the
//! login form).
//!
//! Exports: the `benteler-exports` WASM chunk is NOT linked into this
//! shell. It is loaded on demand (dynamic `import()` of the separately
//! built `dist/exports/` chunk) only when the user taps "Generate sample
//! export". See `crates/exports/README.md`.

use benteler_domain as domain;
use benteler_domain::{AuditDraft, CheckStatus, CompletedCheck, Lang, Module, PartRef, Role, Station, Theme, ViewMode};
use benteler_firebase::{Backend, FirebaseConfig, Session};
use gloo_storage::{LocalStorage, Storage};
use leptos::ev::SubmitEvent;
use leptos::prelude::*;
use std::sync::Arc;
use wasm_bindgen::prelude::*;

type SharedBackend = Arc<Backend>;

/// Stored appearance theme (localStorage `ksp_theme`, default System).
fn read_theme() -> Theme {
    let code: Result<String, _> = LocalStorage::get(Theme::STORAGE_KEY);
    Theme::from_code(code.as_deref().unwrap_or("system"))
}

/// OS `prefers-color-scheme: dark` at call time (false when unavailable).
fn system_prefers_dark() -> bool {
    web_sys::window()
        .and_then(|w| w.match_media("(prefers-color-scheme: dark)").ok().flatten())
        .map(|m| m.matches())
        .unwrap_or(false)
}

/// Apply a theme: set `data-theme` on <html> and sync the theme-color
/// meta so the browser chrome matches (white header / graphite chrome).
/// Called at boot (before mount, no flash) and on every theme change.
fn apply_theme(theme: Theme) {
    let dark = theme.is_dark(system_prefers_dark());
    if let Some(doc) = web_sys::window().and_then(|w| w.document()) {
        if let Some(el) = doc.document_element() {
            let _ = el.set_attribute("data-theme", if dark { "dark" } else { "light" });
        }
        if let Some(meta) = doc
            .query_selector("meta[name=\"theme-color\"]")
            .ok()
            .flatten()
        {
            let _ = meta.set_attribute("content", if dark { "#111114" } else { "#FFFFFF" });
        }
    }
}

// ===========================================================================
// Audit workbench — LOCAL draft persistence (v0.2.0-preview)
// The draft + completed list live in localStorage ONLY. Nothing here
// touches Firestore (test project or production); Phase 2 swaps this
// layer for IndexedDB / Firestore sync without changing the UI.
// ===========================================================================

fn load_draft() -> AuditDraft {
    let raw: Result<String, _> = LocalStorage::get(domain::DRAFT_KEY);
    match raw {
        Ok(s) => serde_json::from_str(&s)
            .unwrap_or_else(|_| AuditDraft::fresh(Station::Op200, PartRef::Flca)),
        Err(_) => AuditDraft::fresh(Station::Op200, PartRef::Flca),
    }
}

fn save_draft(d: &AuditDraft) {
    let _ = LocalStorage::set(domain::DRAFT_KEY, serde_json::to_string(d).unwrap_or_default());
}

fn load_completed() -> Vec<CompletedCheck> {
    let raw: Result<String, _> = LocalStorage::get(domain::COMPLETED_KEY);
    match raw {
        Ok(s) => serde_json::from_str(&s).unwrap_or_default(),
        Err(_) => Vec::new(),
    }
}

fn save_completed(list: &[CompletedCheck]) {
    let _ = LocalStorage::set(domain::COMPLETED_KEY, serde_json::to_string(list).unwrap_or_default());
}

#[wasm_bindgen(start)]
pub fn start() {
    console_error_panic_hook::set_once();
    wasm_logger::init(wasm_logger::Config::default());
    // v0.2.0-preview: apply the stored appearance theme before mounting
    // (an inline script in index.html does the same for the first paint).
    apply_theme(read_theme());
    // Mount INTO #app (replacing the "Loading…" fallback), not onto <body>:
    // mount_to_body appends after the #app div, and #app's `min-height:
    // 100dvh` then pushes the whole app below the first viewport — the
    // app rendered but was invisible until scrolled (caught by the
    // Phase 1 gate's render probe: header rect y=657, viewport 657).
    let document = web_sys::window()
        .and_then(|w| w.document())
        .expect("no document");
    if let Some(el) = document.get_element_by_id("app") {
        el.set_inner_html("");
        // mount_to returns an UnmountHandle: dropping it unmounts the app
        // immediately (the blank-page bug the first mount_to attempt hit).
        // mount_to_body forgets its handle internally; do the same here.
        leptos::mount::mount_to(el.unchecked_into::<web_sys::HtmlElement>(), App)
            .forget();
    } else {
        leptos::mount::mount_to_body(App);
    }
}

/// Fetch `firebase-config.json` (Trunk copy-file asset). `None` when the
/// file is missing, unparseable, or still holds the PASTE_ placeholders —
/// in all those cases the app runs in mock mode.
async fn load_config() -> Option<FirebaseConfig> {
    let resp = gloo_net::http::Request::get("firebase-config.json")
        .send()
        .await
        .ok()?;
    if !resp.ok() {
        return None;
    }
    let cfg: FirebaseConfig = resp.json().await.ok()?;
    if cfg.api_key.contains("PASTE_") || cfg.project_id.contains("PASTE_") {
        return None;
    }
    Some(cfg)
}

fn read_lang() -> Lang {
    let code: Result<String, _> = LocalStorage::get(Lang::STORAGE_KEY);
    Lang::from_code(code.as_deref().unwrap_or("en"))
}

fn write_lang(lang: Lang) {
    let _ = LocalStorage::set(Lang::STORAGE_KEY, lang.code());
}

/// Profile read from `users/{uid}` after sign-in / restore.
#[derive(Debug, Clone, Default)]
struct Profile {
    name: String,
    matricule: String,
    role: Option<Role>,
}

// ===========================================================================
// Exports chunk — lazy-loaded, never linked into the shell.
// The chunk is built separately (crates/exports, dist/exports/) and exposed
// by the inline module script in index.html as
// `window.__bentelerLoadExports()` / `window.__bentelerExports.*`.
// ===========================================================================

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_namespace = window, js_name = __bentelerLoadExports, catch)]
    fn load_exports_chunk() -> Result<js_sys::Promise, JsValue>;

    #[wasm_bindgen(js_namespace = ["window", "__bentelerExports"], js_name = make_audit_pdf, catch)]
    fn exports_make_pdf(report: JsValue) -> Result<js_sys::Uint8Array, JsValue>;

    #[wasm_bindgen(js_namespace = ["window", "__bentelerExports"], js_name = make_audit_xlsx, catch)]
    fn exports_make_xlsx(report: JsValue) -> Result<js_sys::Uint8Array, JsValue>;

    #[wasm_bindgen(js_namespace = ["window", "__bentelerExports"], js_name = download_bytes, catch)]
    fn exports_download(filename: &str, mime: &str, bytes: &js_sys::Uint8Array)
        -> Result<(), JsValue>;
}

async fn load_exports() -> Result<(), String> {
    let promise = load_exports_chunk().map_err(|e| format!("{e:?}"))?;
    wasm_bindgen_futures::JsFuture::from(promise)
        .await
        .map_err(|e| format!("{e:?}"))?;
    Ok(())
}

/// Sample audit payload for the export placeholder. Serialised as a
/// plain Rust STRUCT (not a serde_json::Value map): serde-wasm-bindgen
/// serialises maps as JS `Map` objects, and the exports chunk's
/// `serde_wasm_bindgen::from_value::<AuditReport>` cannot read struct
/// fields off a `Map` ("missing field `project`" — caught by the Phase 1
/// gate). A struct serialises to a plain JS object with the same fields.
#[derive(serde::Serialize)]
struct SampleAuditReport {
    project: String,
    date: String,
    shift: u8,
    auditor: String,
    form_ref: String,
    rows: Vec<SampleAuditRow>,
}

#[derive(serde::Serialize)]
struct SampleAuditRow {
    criterion: String,
    result: String,
    note: String,
}

fn sample_report_json(auditor: &str) -> JsValue {
    let date = benteler_firebase::now_iso();
    let date = date[..10].to_string();
    let report = SampleAuditReport {
        project: "Front Bumper".to_string(),
        date,
        shift: 1,
        auditor: auditor.to_string(),
        form_ref: "0811.QM.30".to_string(),
        rows: vec![
            SampleAuditRow { criterion: "Surface - scratches on visible areas".into(), result: "OK".into(), note: "".into() },
            SampleAuditRow { criterion: "Surface - dents and deformations".into(), result: "NOK".into(), note: "Dent LH corner".into() },
            SampleAuditRow { criterion: "Fixation - clips correctly engaged".into(), result: "OK".into(), note: "".into() },
            SampleAuditRow { criterion: "KTL coating thickness measurement".into(), result: "N/A".into(), note: "Not applicable".into() },
        ],
    };
    serde_wasm_bindgen::to_value(&report).expect("sample report serialises")
}

// ===========================================================================
// Icons (fix #7) — small inline SVGs, no icon font / CDN. Navy stroke on
// the ice-blue tile background, matching the design system.
// ===========================================================================

#[derive(Clone, Copy, PartialEq, Eq)]
enum IconKind {
    Home,
    Switch,
    Account,
    Audit,
    Dashboard,
    MacroLab,
    History,
    Admin,
    Eye,
    EyeOff,
    ArrowRight,
    ChevronRight,
    ChevronLeft,
    Check,
    X,
    Alert,
    Minus,
    Plus,
}

fn icon_for_module(m: Module) -> IconKind {
    match m {
        Module::Audit => IconKind::Audit,
        Module::Dashboard => IconKind::Dashboard,
        Module::MacroLab => IconKind::MacroLab,
        Module::History => IconKind::History,
        Module::AdminPanel => IconKind::Admin,
    }
}

#[component]
fn Icon(kind: IconKind) -> impl IntoView {
    // Each arm returns the same <svg> shell with different paths.
    let paths: &'static str = match kind {
        IconKind::Home => "M3 10.5 12 3l9 7.5|M5 9.5V21h14V9.5",
        IconKind::Switch => "M7 16V4M7 4 3 8M7 4l4 4|M17 8v12M17 20l4-4M17 20l-4-4",
        IconKind::Account => "M12 11a4 4 0 1 0 0-8 4 4 0 0 0 0 8z|M4 21c0-4 3.6-6 8-6s8 2 8 6",
        IconKind::Audit => "M9 4h6v3H9z|M9 13l2 2 4-4|M5 4h14a1 1 0 0 1 1 1v15a1 1 0 0 1-1 1H5a1 1 0 0 1-1-1V5a1 1 0 0 1 1-1z",
        IconKind::Dashboard => "M3 3h7v9H3z|M14 3h7v5h-7z|M14 12h7v9h-7z|M3 16h7v5H3z",
        IconKind::MacroLab => "M9 3h6|M10 3v6l-5.2 9.4A2 2 0 0 0 6.5 21h11a2 2 0 0 0 1.7-2.6L14 9V3|M7.5 14h9",
        IconKind::History => "M12 21a9 9 0 1 0 0-18 9 9 0 0 0 0 18z|M12 7v5l3 2",
        IconKind::Admin => "M12 3l7 3v5c0 5-3.5 8-7 10-3.5-2-7-5-7-10V6z|M9 12l2 2 4-4",
        // 2026 overhaul: Lucide-style eye / arrow / chevron, stroke 1.5.
        IconKind::Eye => "M2 12s3.5-7 10-7 10 7 10 7-3.5 7-10 7-10-7-10-7z|M12 15a3 3 0 1 0 0-6 3 3 0 0 0 0 6z",
        IconKind::EyeOff => "M9.9 4.24A9.5 9.5 0 0 1 12 4c6.5 0 10 8 10 8a17 17 0 0 1-2.16 3.19|M6.61 6.61A16.5 16.5 0 0 0 2 12s3.5 8 10 8a9.7 9.7 0 0 0 5.39-1.61|M2 2l20 20",
        IconKind::ArrowRight => "M5 12h14|M13 6l6 6-6 6",
        IconKind::ChevronRight => "m9 18 6-6-6-6",
        // v0.2.0-preview: back chevron + workbench verdict/stepper icons.
        IconKind::ChevronLeft => "m15 18-6-6 6-6",
        IconKind::Check => "M20 6 9 17l-5-5",
        IconKind::X => "M18 6 6 18|M6 6l12 12",
        IconKind::Alert => "M10.3 3.9 1.8 18a2 2 0 0 0 1.7 3h17a2 2 0 0 0 1.7-3L13.7 3.9a2 2 0 0 0-3.4 0z|M12 9v4|M12 17h.01",
        IconKind::Minus => "M5 12h14",
        IconKind::Plus => "M5 12h14|M12 5v14",
    };
    let (d1, d2) = paths.split_once('|').unwrap_or((paths, ""));
    let (d2, d3) = d2.split_once('|').unwrap_or((d2, ""));
    view! {
        <svg
            class="icon"
            viewBox="0 0 24 24"
            fill="none"
            stroke="currentColor"
            stroke-width="1.5"
            stroke-linecap="round"
            stroke-linejoin="round"
            aria-hidden="true"
        >
            <path d=d1></path>
            {move || {
                if d2.is_empty() {
                    view! { <path d=""></path> }.into_any()
                } else {
                    view! { <path d=d2></path> }.into_any()
                }
            }}
            {move || {
                if d3.is_empty() {
                    view! { <path d=""></path> }.into_any()
                } else {
                    view! { <path d=d3></path> }.into_any()
                }
            }}
        </svg>
    }
}

// ===========================================================================
// App
// ===========================================================================

#[component]
pub fn App() -> impl IntoView {
    // --- state -------------------------------------------------------------
    let (lang, set_lang) = signal(read_lang());
    let (mode, set_mode) = signal("booting…".to_string());
    let (booted, set_booted) = signal(false);
    let (session, set_session) = signal(None::<Session>);
    let (profile, set_profile) = signal(Profile::default());
    let (log, set_log) = signal(Vec::<String>::new());
    let (current_module, set_current_module) = signal(None::<Module>);
    let (show_account, set_show_account) = signal(false);
    let (show_switch, set_show_switch) = signal(false);
    let (matricule, set_matricule) = signal(String::new());
    let (email_input, set_email_input) = signal(String::new());
    let (use_email, set_use_email) = signal(false);
    let (password, set_password) = signal(String::new());
    // 2026 overhaul — presentational signals ONLY (no auth logic):
    // password-visibility toggle and the Forgot-password hint toggle.
    let (show_password, set_show_password) = signal(false);
    let (forgot_hint, set_forgot_hint) = signal(false);
    let (signing_in, set_signing_in) = signal(false);
    let (auth_error, set_auth_error) = signal(String::new());
    let (export_status, set_export_status) = signal(String::new());
    let (export_busy, set_export_busy) = signal(false);
    // v0.2.0-preview — presentational + LOCAL-draft signals only (no
    // auth/Firestore logic): appearance theme, Audit/Macro view mode,
    // the local audit draft + completed list (localStorage), the
    // expanded Rework/NG check row, and the completion toast.
    let (theme, set_theme) = signal(read_theme());
    let (view_mode, set_view_mode) = signal(ViewMode::Audit);
    let (draft, set_draft) = signal(load_draft());
    let (completed, set_completed) = signal(load_completed());
    let (expanded_check, set_expanded_check) = signal(None::<String>);
    let (audit_toast, set_audit_toast) = signal(String::new());
    // Re-apply the theme whenever it changes (boot application happens
    // in start(); this keeps the <html> attribute in sync with the
    // Appearance control in My Account).
    Effect::new(move |_| {
        apply_theme(theme.get());
    });
    // Fix #2: the diagnostic Log panel is OFF by default and only shown
    // when the URL carries ?debug=1 (domain::debug_mode_enabled).
    let (debug_mode, _set_debug_mode) = signal(
        web_sys::window()
            .and_then(|w| w.location().search().ok())
            .map(|q| domain::debug_mode_enabled(&q))
            .unwrap_or(false),
    );
    let backend: SharedBackend = Arc::new(Backend::mock());

    let push_log = move |line: String| {
        // Diagnostics still go to the browser console (as before); the
        // on-screen Log panel is only rendered when ?debug=1.
        web_sys::console::log_1(&JsValue::from_str(&line));
        let ts = benteler_firebase::now_iso();
        set_log.update(|l| {
            l.push(format!("[{ts}] {line}"));
            if l.len() > 200 {
                l.drain(..l.len() - 200);
            }
        });
    };

    // --- helpers -----------------------------------------------------------
    // After a session exists (sign-in or restore): read role + profile
    // from users/{uid}, then return them for the caller to set.
    // ONE read only: role, name and matricule all come from the same
    // users/{uid} doc. The previous code did two separate reads
    // (role_for_uid, then read_doc for name/matricule); the first could
    // fail transiently while the second succeeded, leaving role=None —
    // and the home view defaults a missing role to Technician, so a
    // Manager briefly saw only 3 modules (caught in the fixes re-run:
    // "profile: ... role=?" right after a Manager sign-in, fixed by the
    // reload that re-read the role). One read = role and name can never
    // disagree.
    let apply_session = {
        let backend = backend.clone();
        move |sess: Session, push_log: Box<dyn Fn(String) + 'static>| {
            let backend = backend.clone();
            async move {
                let mut prof = Profile::default();
                if let Ok(doc) = backend.read_doc(&format!("users/{}", sess.uid)).await {
                    prof.role = doc
                        .get_str("role")
                        .and_then(Role::from_str);
                    prof.name = doc.get_str("name").unwrap_or("").to_string();
                    prof.matricule = doc.get_str("matricule").unwrap_or("").to_string();
                    if prof.name.is_empty() {
                        prof.name = sess.email.clone();
                    }
                }
                let role = prof.role;
                push_log(format!(
                    "profile: name={} matricule={} role={}",
                    prof.name,
                    prof.matricule,
                    role.map(|r| r.as_str()).unwrap_or("?")
                ));
                (sess, prof)
            }
        }
    };

    // --- boot: config -> real or mock, then session restore ----------------
    {
        let backend = backend.clone();
        let apply_session = apply_session.clone();
        leptos::task::spawn_local(async move {
            push_log("boot: fetching firebase-config.json…".to_string());
            match load_config().await {
                Some(cfg) => {
                    let pid = cfg.project_id.clone();
                    backend.switch_to_real(cfg).await;
                    set_mode.set(format!("REAL MODE — test project {pid}"));
                    push_log(format!(
                        "real mode: project {pid}; trying session restore…"
                    ));
                    let t0 = benteler_firebase::now_ms();
                    match backend.restore().await {
                        Ok(sess) => {
                            let dt = benteler_firebase::now_ms() - t0;
                            let email = sess.email.clone();
                            let (sess, prof) =
                                apply_session(sess, Box::new(push_log)).await;
                            set_profile.set(prof);
                            set_session.set(Some(sess));
                            push_log(format!(
                                "session restored for {email} ({dt}ms)"
                            ));
                        }
                        Err(e) => {
                            push_log(format!(
                                "no restored session ({e}) — sign in below"
                            ));
                        }
                    }
                }
                None => {
                    set_mode.set("MOCK MODE — no real Firebase config".to_string());
                    push_log(
                        "mock mode: firebase-config.json missing/placeholder; using in-memory backend"
                            .to_string(),
                    );
                }
            }
            set_booted.set(true);
            // Offline store probe (promoted Phase 0 spike 2): open IndexedDB
            // once at boot; failure is logged, never blocks login.
            let push_log2 = push_log;
            leptos::task::spawn_local(async move {
                match benteler_offline::store::open().await {
                    Ok(_) => push_log2("offline store ready (benteler-offline v1)".to_string()),
                    Err(e) => push_log2(format!("offline store unavailable: {e}")),
                }
            });
        });
    }

    // --- sign-in ------------------------------------------------------------
    let on_sign_in = {
        let backend = backend.clone();
        let apply_session = apply_session.clone();
        move |ev: SubmitEvent| {
            ev.prevent_default();
            if signing_in.get_untracked() {
                return;
            }
            let email = if use_email.get_untracked() {
                email_input.get_untracked().trim().to_string()
            } else {
                let m = domain::normalize_matricule(&matricule.get_untracked());
                match domain::test_email_for_matricule(&m) {
                    Some(e) => e.to_string(),
                    None => {
                        set_auth_error.set(domain::t(lang.get_untracked(), "auth.errMatricule").to_string());
                        push_log(format!("sign-in rejected: unknown matricule {m:?}"));
                        return;
                    }
                }
            };
            let pw = password.get_untracked();
            set_signing_in.set(true);
            set_auth_error.set(String::new());
            let backend = backend.clone();
            let apply_session = apply_session.clone();
            leptos::task::spawn_local(async move {
                let t0 = benteler_firebase::now_ms();
                let res = backend.sign_in(&email, &pw).await;
                let dt = benteler_firebase::now_ms() - t0;
                match res {
                    Ok(sess) => {
                        push_log(format!(
                            "sign-in OK uid={} email={} ({}ms)",
                            sess.uid, sess.email, dt
                        ));
                        let (sess, prof) = apply_session(sess, Box::new(push_log)).await;
                        set_profile.set(prof);
                        set_session.set(Some(sess));
                        set_current_module.set(None);
                        // v0.2.0-preview: a fresh sign-in always starts in
                        // the default Audit view (presentational only).
                        set_view_mode.set(ViewMode::Audit);
                        // Fix #1: never keep the password in state once the
                        // sign-in has succeeded — sign-out must not be able
                        // to surface it again.
                        set_password.set(String::new());
                        set_signing_in.set(false);
                    }
                    Err(e) => {
                        push_log(format!("sign-in FAILED ({e}) in {dt}ms"));
                        set_auth_error.set(
                            domain::t(lang.get_untracked(), "auth.errBadCreds").to_string(),
                        );
                        // Fix #1: a failed sign-in must not leave the typed
                        // password sitting in the form either.
                        set_password.set(String::new());
                        set_signing_in.set(false);
                    }
                }
            });
        }
    };

    // --- sign-out -----------------------------------------------------------
    let on_sign_out = {
        let backend = backend.clone();
        move |_| {
            let backend = backend.clone();
            leptos::task::spawn_local(async move {
                backend.sign_out().await;
                set_session.set(None);
                set_profile.set(Profile::default());
                set_current_module.set(None);
                set_view_mode.set(ViewMode::Audit);
                set_show_account.set(false);
                set_show_switch.set(false);
                set_audit_toast.set(String::new());
                set_export_status.set(String::new());
                set_auth_error.set(String::new());
                // Fix #1 (most important): sign-out MUST clear the password
                // field/state completely. The matricule is deliberately left
                // as-is (harmless, and convenient for the next sign-in);
                // the password must never persist into the next login form.
                set_password.set(String::new());
                push_log("signed out".to_string());
            });
        }
    };

    // --- language -----------------------------------------------------------
    let on_set_lang = move |l: Lang| {
        set_lang.set(l);
        write_lang(l);
        push_log(format!("language: {}", l.code()));
    };

    // --- appearance theme (v0.2.0-preview) ----------------------------------
    // Persisted in localStorage (`ksp_theme`); the Effect in App()
    // re-applies it to <html> + the theme-color meta on change.
    let on_set_theme = move |t: Theme| {
        set_theme.set(t);
        let _ = LocalStorage::set(Theme::STORAGE_KEY, t.code());
        push_log(format!("theme: {}", t.code()));
    };

    // --- export (lazy chunk) ------------------------------------------------
    let on_export_sample = {
        move |_| {
            if export_busy.get_untracked() {
                return;
            }
            set_export_busy.set(true);
            set_export_status.set(
                domain::t(lang.get_untracked(), "home.exportLoading").to_string(),
            );
            let auditor = profile.get_untracked().name.clone();
            leptos::task::spawn_local(async move {
                let t0 = benteler_firebase::now_ms();
                match load_exports().await {
                    Ok(()) => {
                        let load_ms = benteler_firebase::now_ms() - t0;
                        push_log(format!("export chunk loaded ({load_ms}ms)"));
                        let report = sample_report_json(&auditor);
                        let pdf = exports_make_pdf(report.clone());
                        let xlsx = exports_make_xlsx(report);
                        match (pdf, xlsx) {
                            (Ok(pdf_bytes), Ok(xlsx_bytes)) => {
                                let pn = pdf_bytes.length();
                                let xn = xlsx_bytes.length();
                                let dl = exports_download(
                                    "daily-audit-0811.QM.30.pdf",
                                    "application/pdf",
                                    &pdf_bytes,
                                )
                                .and_then(|_| {
                                    exports_download(
                                        "daily-audit.xlsx",
                                        "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
                                        &xlsx_bytes,
                                    )
                                });
                                match dl {
                                    Ok(()) => {
                                        push_log(format!(
                                            "export sample OK pdf={pn} bytes xlsx={xn} bytes"
                                        ));
                                        set_export_status.set(domain::t(
                                            lang.get_untracked(),
                                            "home.exportDone",
                                        )
                                        .to_string());
                                    }
                                    Err(e) => {
                                        push_log(format!("export download FAILED: {e:?}"));
                                        set_export_status.set(domain::t(
                                            lang.get_untracked(),
                                            "home.exportFail",
                                        )
                                        .to_string());
                                    }
                                }
                            }
                            (Err(e), _) | (_, Err(e)) => {
                                push_log(format!("export generation FAILED: {e:?}"));
                                set_export_status.set(domain::t(
                                    lang.get_untracked(),
                                    "home.exportFail",
                                )
                                .to_string());
                            }
                        }
                    }
                    Err(e) => {
                        push_log(format!("export chunk load FAILED: {e}"));
                        set_export_status.set(
                            domain::t(lang.get_untracked(), "home.exportFail").to_string(),
                        );
                    }
                }
                set_export_busy.set(false);
            });
        }
    };

    // --- view ---------------------------------------------------------------
    view! {
        // v0.2.0-preview — real app-stack header (56px, hairline):
        // Home: Kenitra Smart Plant + hairline + BENTELER triangle
        // (primary brand, refined endorser mark), right = subtle role
        // chip (only when Switch View is available) + initials avatar
        // (NO green online dot). Inner module screens: crisp < Back
        // chevron (44px hit target) + bold module title inline, right =
        // Audit progress pill (2/4, .mono) on Audit + avatar. The
        // header is hidden entirely on the login screen.
        <header class=move || if session.get().is_some() { "app-header".to_string() } else { "app-header app-header-hidden".to_string() }>
            {move || {
                if session.get().is_none() {
                    return view! { <span></span> }.into_any();
                }
                let role = profile.get().role.unwrap_or(Role::Technician);
                let initials = domain::avatar_initials(&profile.get().name);
                match current_module.get() {
                    Some(m) => {
                        let title = domain::t(lang.get(), m.name_key());
                        let is_audit = m == Module::Audit;
                        let progress = draft.get().summary();
                        view! {
                            <div class="header-left">
                                <button
                                    class="back-btn"
                                    aria-label=move || domain::t(lang.get(), "common.back")
                                    on:click=move |_| set_current_module.set(None)
                                >
                                    <Icon kind=IconKind::ChevronLeft />
                                </button>
                                <span class="header-title">{title}</span>
                            </div>
                            <div class="header-right">
                                {move || {
                                    if is_audit {
                                        view! {
                                            <span class="progress-pill mono">
                                                {progress.done}"/"{progress.total}
                                            </span>
                                        }
                                        .into_any()
                                    } else {
                                        view! { <span></span> }.into_any()
                                    }
                                }}
                                <button
                                    class="avatar-btn"
                                    aria-label="My Account"
                                    on:click=move |_| set_show_account.set(true)
                                >
                                    {initials.clone()}
                                </button>
                            </div>
                        }
                        .into_any()
                    }
                    None => {
                        let can_switch = domain::show_switch_view(role);
                        let role_name = role.as_str();
                        view! {
                            <div class="header-left">
                                <span class="brand-name">{move || domain::t(lang.get(), "header.brand")}</span>
                                <span class="brand-sep" aria-hidden="true"></span>
                                <img class="brand-triangle" src="benteler-triangle.svg" alt="BENTELER" />
                            </div>
                            <div class="header-right">
                                {move || {
                                    if can_switch {
                                        view! {
                                            <button
                                                class="view-chip"
                                                aria-label=move || domain::t(lang.get(), "menu.switch")
                                                on:click=move |_| set_show_switch.set(true)
                                            >
                                                {role_name}
                                            </button>
                                        }
                                        .into_any()
                                    } else {
                                        view! { <span></span> }.into_any()
                                    }
                                }}
                                <button
                                    class="avatar-btn"
                                    aria-label="My Account"
                                    on:click=move |_| set_show_account.set(true)
                                >
                                    {initials}
                                </button>
                            </div>
                        }
                        .into_any()
                    }
                }
            }}
        </header>

        // iPhone fix #2: the login screen has no bottom dock, so it
        // uses .login-main (16px bottom clearance instead of 110px).
        // Class binding only.
        <main class=move || if session.get().is_some() { "app-main".to_string() } else { "app-main login-main".to_string() }>
            // iPhone fix #3: no standalone REAL MODE strip in the top
            // flow — the indicator is a tiny pill in the welcome hero
            // and the full text is in My Account.

            {move || {
                if !booted.get() {
                    return view! {
                        <div class="card"><p>{move || domain::t(lang.get(), "app.loading")}</p></div>
                    }
                    .into_any();
                }
                if session.get().is_none() {
                    // ---- login view ----
                    // 2026 overhaul: strictly LEFT-ALIGNED white card —
                    // official logo flush-left, orange-slash kicker,
                    // "Kenitra Smart Plant" title, "Sign in to continue"
                    // subtitle. The password field has an eye toggle and
                    // an inline "Forgot password?" hint toggle; the old
                    // session-hint filler sentence is deleted. The top
                    // app bar stays hidden on this screen (see header
                    // above), so the card is the only header. Handlers
                    // and auth logic unchanged.
                    let on_sign_in = on_sign_in.clone();
                    return view! {
                        <div class="login-view">
                        <div class="card login-card">
                            <img class="login-logo" src="benteler-logo.svg" alt="BENTELER" />
                            <p class="kicker">{move || domain::t(lang.get(), "auth.kicker")}</p>
                            <h2 class="login-title">{move || domain::t(lang.get(), "header.brand")}</h2>
                            <form on:submit=on_sign_in>
                                // v0.2.0-preview: sliding segmented control
                                // (Matricule | Email) in a --subtle track
                                // with a smooth sliding white thumb —
                                // replaces the competing full-width
                                // "Use email instead" ghost button. The
                                // underlying use_email toggle logic is
                                // unchanged.
                                <div class="segmented" role="tablist" aria-label="Sign-in method">
                                    <span class=move || if use_email.get() { "segmented-thumb thumb-right".to_string() } else { "segmented-thumb thumb-left".to_string() }></span>
                                    <button
                                        type="button"
                                        role="tab"
                                        class=move || if use_email.get() { "segmented-option".to_string() } else { "segmented-option active".to_string() }
                                        on:click=move |_| set_use_email.set(false)
                                    >
                                        {move || domain::t(lang.get(), "auth.segmentMatricule")}
                                    </button>
                                    <button
                                        type="button"
                                        role="tab"
                                        class=move || if use_email.get() { "segmented-option active".to_string() } else { "segmented-option".to_string() }
                                        on:click=move |_| set_use_email.set(true)
                                    >
                                        {move || domain::t(lang.get(), "auth.segmentEmail")}
                                    </button>
                                </div>
                                {move || {
                                    if use_email.get() {
                                        view! {
                                            <label class="field">
                                                <span class="field-label">{move || domain::t(lang.get(), "auth.email")}</span>
                                                <input
                                                    type="email"
                                                    autocomplete="email"
                                                    prop:value=move || email_input.get()
                                                    on:input=move |ev| set_email_input.set(event_target_value(&ev))
                                                />
                                            </label>
                                        }
                                        .into_any()
                                    } else {
                                        view! {
                                            <label class="field">
                                                <span class="field-label">{move || domain::t(lang.get(), "auth.matricule")}</span>
                                                <input
                                                    type="text"
                                                    class="mono"
                                                    inputmode="numeric"
                                                    pattern="[0-9]*"
                                                    autocomplete="username"
                                                    placeholder=move || domain::t(lang.get(), "auth.matriculePlaceholder")
                                                    prop:value=move || matricule.get()
                                                    on:input=move |ev| set_matricule.set(event_target_value(&ev))
                                                />
                                            </label>
                                        }
                                        .into_any()
                                    }
                                }}
                                <label class="field">
                                    <span class="field-label-row">
                                        <span class="field-label">{move || domain::t(lang.get(), "auth.password")}</span>
                                        <button
                                            type="button"
                                            class="forgot-link"
                                            on:click=move |_| set_forgot_hint.update(|v| *v = !*v)
                                        >
                                            {move || domain::t(lang.get(), "auth.forgot")}
                                        </button>
                                    </span>
                                    <span class="password-wrap">
                                        <input
                                            type=move || if show_password.get() { "text" } else { "password" }
                                            autocomplete="current-password"
                                            prop:value=move || password.get()
                                            on:input=move |ev| set_password.set(event_target_value(&ev))
                                        />
                                        <button
                                            type="button"
                                            class="password-toggle"
                                            aria-label=move || domain::t(lang.get(), if show_password.get() { "auth.hidePassword" } else { "auth.showPassword" })
                                            on:click=move |_| set_show_password.update(|v| *v = !*v)
                                        >
                                            {move || {
                                                if show_password.get() {
                                                    view! { <Icon kind=IconKind::EyeOff /> }.into_any()
                                                } else {
                                                    view! { <Icon kind=IconKind::Eye /> }.into_any()
                                                }
                                            }}
                                        </button>
                                    </span>
                                </label>
                                {move || {
                                    if forgot_hint.get() {
                                        view! { <p class="forgot-hint">{move || domain::t(lang.get(), "auth.forgotInfo")}</p> }.into_any()
                                    } else {
                                        view! { <p></p> }.into_any()
                                    }
                                }}
                                {move || {
                                    let err = auth_error.get();
                                    if err.is_empty() {
                                        view! { <p></p> }.into_any()
                                    } else {
                                        view! { <p class="error">{err}</p> }.into_any()
                                    }
                                }}
                                <button
                                    type="submit"
                                    class="primary-btn"
                                    disabled=move || signing_in.get()
                                >
                                    {move || {
                                        if signing_in.get() {
                                            domain::t(lang.get(), "auth.signingIn")
                                        } else {
                                            domain::t(lang.get(), "auth.signin")
                                        }
                                    }}
                                    {move || {
                                        if signing_in.get() {
                                            view! { <span></span> }.into_any()
                                        } else {
                                            view! { <Icon kind=IconKind::ArrowRight /> }.into_any()
                                        }
                                    }}
                                </button>
                            </form>
                        </div>
                        </div>
                    }
                    .into_any();
                }

                // ---- signed-in home ----
                let prof = profile.get();
                let role = prof.role.unwrap_or(Role::Technician);
                let modules = domain::modules_for_role(role);
                let cur = current_module.get();
                match cur {
                    Some(Module::Audit) => {
                        // v0.2.0-preview — INTERACTIVE AUDIT WORKBENCH
                        // (first real shop-floor taste of Phase 2):
                        // station + part context chips, a 4-check
                        // quick-inspection list with glove-friendly
                        // OK / Rework / NG verdicts, inline note + qty
                        // for Rework/NG, and a sticky action strip.
                        // LOCAL DRAFT ONLY: every change is saved to
                        // localStorage (never Firestore); completing a
                        // check archives it into the local History list.
                        let d = draft.get();
                        let station = d.station;
                        let part_ref = d.part_ref;
                        let sum = d.summary();
                        let saved_at = d.updated_at.clone();
                        let saved_time = if saved_at.len() >= 16 {
                            saved_at[11..16].to_string()
                        } else {
                            String::new()
                        };
                        view! {
                            <div class="workbench">
                                <p class="draft-banner">
                                    <span class="draft-dot" aria-hidden="true"></span>
                                    {move || domain::t(lang.get(), "audit.localDraft")}
                                </p>
                                <div class="wb-section">
                                    <p class="wb-label">{move || domain::t(lang.get(), "audit.station")}</p>
                                    <div class="chips">
                                        <For
                                            each=move || Station::all().to_vec()
                                            key=|s| s.label()
                                            let:st
                                        >
                                            <button
                                                class=if station == st { "chip mono active" } else { "chip mono" }
                                                on:click=move |_| {
                                                    set_draft.update(|dd| {
                                                        dd.set_station(st);
                                                        dd.updated_at = benteler_firebase::now_iso();
                                                    });
                                                    save_draft(&draft.get_untracked());
                                                    set_expanded_check.set(None);
                                                }
                                            >
                                                {st.label()}
                                            </button>
                                        </For>
                                    </div>
                                </div>
                                <div class="wb-section">
                                    <p class="wb-label">{move || domain::t(lang.get(), "audit.part")}</p>
                                    <div class="chips">
                                        <For
                                            each=move || PartRef::all().to_vec()
                                            key=|p| p.label()
                                            let:pr
                                        >
                                            <button
                                                class=if part_ref == pr { "chip mono active" } else { "chip mono" }
                                                on:click=move |_| {
                                                    set_draft.update(|dd| {
                                                        dd.part_ref = pr;
                                                        dd.updated_at = benteler_firebase::now_iso();
                                                    });
                                                    save_draft(&draft.get_untracked());
                                                }
                                            >
                                                {pr.label()}
                                            </button>
                                        </For>
                                    </div>
                                </div>
                                <div class="checks">
                                    <For
                                        each=move || draft.get().checks.clone()
                                        key=|c| c.check_id.clone()
                                        let:check
                                    >
                                        {
                                            let cid = check.check_id.clone();
                                            let cstatus = check.status;
                                            let cnote = check.note.clone();
                                            let cqty = check.qty;
                                            let clabel = domain::check_label(&cid, station, lang.get());
                                            view! {
                                                <div class="check-row">
                                                    <p class="check-label">{clabel}</p>
                                                    <div class="verdicts">
                                                        <button
                                                            class=if cstatus == Some(CheckStatus::Ok) { "verdict-btn verdict-ok active" } else { "verdict-btn verdict-ok" }
                                                            aria-label=move || domain::t(lang.get(), "audit.ok")
                                                            on:click={
                                                                let cid = cid.clone();
                                                                move |_| {
                                                                    set_draft.update(|dd| {
                                                                        dd.set_status(&cid, CheckStatus::Ok);
                                                                        dd.updated_at = benteler_firebase::now_iso();
                                                                    });
                                                                    save_draft(&draft.get_untracked());
                                                                    set_expanded_check.set(None);
                                                                }
                                                            }
                                                        >
                                                            <Icon kind=IconKind::Check />
                                                            {move || domain::t(lang.get(), "audit.ok")}
                                                        </button>
                                                        <button
                                                            class=if cstatus == Some(CheckStatus::Rework) { "verdict-btn verdict-rework active" } else { "verdict-btn verdict-rework" }
                                                            aria-label=move || domain::t(lang.get(), "audit.rework")
                                                            on:click={
                                                                let cid = cid.clone();
                                                                move |_| {
                                                                    set_draft.update(|dd| {
                                                                        dd.set_status(&cid, CheckStatus::Rework);
                                                                        dd.updated_at = benteler_firebase::now_iso();
                                                                    });
                                                                    save_draft(&draft.get_untracked());
                                                                    set_expanded_check.set(Some(cid.clone()));
                                                                }
                                                            }
                                                        >
                                                            <Icon kind=IconKind::Alert />
                                                            {move || domain::t(lang.get(), "audit.rework")}
                                                        </button>
                                                        <button
                                                            class=if cstatus == Some(CheckStatus::Ng) { "verdict-btn verdict-ng active" } else { "verdict-btn verdict-ng" }
                                                            aria-label=move || domain::t(lang.get(), "audit.ng")
                                                            on:click={
                                                                let cid = cid.clone();
                                                                move |_| {
                                                                    set_draft.update(|dd| {
                                                                        dd.set_status(&cid, CheckStatus::Ng);
                                                                        dd.updated_at = benteler_firebase::now_iso();
                                                                    });
                                                                    save_draft(&draft.get_untracked());
                                                                    set_expanded_check.set(Some(cid.clone()));
                                                                }
                                                            }
                                                        >
                                                            <Icon kind=IconKind::X />
                                                            {move || domain::t(lang.get(), "audit.ng")}
                                                        </button>
                                                    </div>
                                                    {move || {
                                                        let expanded = expanded_check.get() == Some(cid.clone());
                                                        if expanded && matches!(cstatus, Some(CheckStatus::Rework) | Some(CheckStatus::Ng)) {
                                                            let cid_n = cid.clone();
                                                            let cid_q = cid.clone();
                                                            // Clone per call: moving `cnote` into
                                                            // the input's value closure would make
                                                            // this whole child closure FnOnce
                                                            // (it must stay FnMut).
                                                            let cnote_v = cnote.clone();
                                                            view! {
                                                                <div class="check-detail">
                                                                    <label class="field">
                                                                        <span class="field-label">{move || domain::t(lang.get(), "audit.note")}</span>
                                                                        <input
                                                                            type="text"
                                                                            placeholder=move || domain::t(lang.get(), "audit.notePlaceholder")
                                                                            prop:value=move || cnote_v.clone()
                                                                            on:input=move |ev| {
                                                                                let v = event_target_value(&ev);
                                                                                set_draft.update(|dd| {
                                                                                    dd.set_note(&cid_n, v);
                                                                                    dd.updated_at = benteler_firebase::now_iso();
                                                                                });
                                                                                save_draft(&draft.get_untracked());
                                                                            }
                                                                        />
                                                                    </label>
                                                                    <div class="qty-row">
                                                                        <span class="qty-label">{move || domain::t(lang.get(), "audit.qty")}</span>
                                                                        <button
                                                                            class="stepper-btn"
                                                                            aria-label="Decrease quantity"
                                                                            on:click=move |_| {
                                                                                set_draft.update(|dd| {
                                                                                    let q = dd.checks.iter().find(|c| c.check_id == cid_q).map(|c| c.qty).unwrap_or(1);
                                                                                    dd.set_qty(&cid_q, q.saturating_sub(1));
                                                                                    dd.updated_at = benteler_firebase::now_iso();
                                                                                });
                                                                                save_draft(&draft.get_untracked());
                                                                            }
                                                                        >
                                                                            <Icon kind=IconKind::Minus />
                                                                        </button>
                                                                        <span class="qty-value mono">{cqty}</span>
                                                                        <button
                                                                            class="stepper-btn"
                                                                            aria-label="Increase quantity"
                                                                            on:click={
                                                                                let cid_q2 = cid.clone();
                                                                                move |_| {
                                                                                    set_draft.update(|dd| {
                                                                                        let q = dd.checks.iter().find(|c| c.check_id == cid_q2).map(|c| c.qty).unwrap_or(1);
                                                                                        dd.set_qty(&cid_q2, q + 1);
                                                                                        dd.updated_at = benteler_firebase::now_iso();
                                                                                    });
                                                                                    save_draft(&draft.get_untracked());
                                                                                }
                                                                            }
                                                                        >
                                                                            <Icon kind=IconKind::Plus />
                                                                        </button>
                                                                    </div>
                                                                </div>
                                                            }
                                                            .into_any()
                                                        } else {
                                                            view! { <span></span> }.into_any()
                                                        }
                                                    }}
                                                </div>
                                            }
                                        }
                                    </For>
                                </div>
                                <div class="sticky-strip">
                                    <div class="progress-row">
                                        <div class="progress-bar">
                                            <div
                                                class="progress-fill"
                                                style=move || format!("width: {}%", draft.get().summary().pct)
                                            ></div>
                                        </div>
                                        <span class="progress-text mono">{sum.done}"/"{sum.total}</span>
                                    </div>
                                    <p class="saved-line">
                                        {move || domain::t(lang.get(), "audit.savedLocally")}
                                        {move || if saved_time.is_empty() { String::new() } else { format!(" · {saved_time}") }}
                                    </p>
                                    <div class="strip-actions">
                                        <button
                                            class="ghost-btn strip-reset"
                                            on:click=move |_| {
                                                let st = draft.get_untracked().station;
                                                let pr = draft.get_untracked().part_ref;
                                                set_draft.set(AuditDraft::fresh(st, pr));
                                                save_draft(&draft.get_untracked());
                                                set_expanded_check.set(None);
                                            }
                                        >
                                            {move || domain::t(lang.get(), "audit.resetDraft")}
                                        </button>
                                        <button
                                            class="primary-btn strip-complete"
                                            disabled=move || !draft.get().is_complete()
                                            on:click=move |_| {
                                                let d = draft.get_untracked();
                                                if !d.is_complete() {
                                                    return;
                                                }
                                                let entry = CompletedCheck::from_draft(
                                                    format!("local-{}", benteler_firebase::now_iso()),
                                                    &d,
                                                    benteler_firebase::now_iso(),
                                                );
                                                set_completed.update(|list| {
                                                    list.insert(0, entry);
                                                });
                                                save_completed(&completed.get_untracked());
                                                let st = d.station;
                                                let pr = d.part_ref;
                                                set_draft.set(AuditDraft::fresh(st, pr));
                                                save_draft(&draft.get_untracked());
                                                set_expanded_check.set(None);
                                                set_audit_toast.set(domain::t(lang.get_untracked(), "audit.completeToast").to_string());
                                                leptos::task::spawn_local(async move {
                                                    gloo_timers::future::TimeoutFuture::new(4000).await;
                                                    set_audit_toast.set(String::new());
                                                });
                                            }
                                        >
                                            {move || domain::t(lang.get(), "audit.complete")}
                                        </button>
                                    </div>
                                </div>
                                {move || {
                                    let msg = audit_toast.get();
                                    if msg.is_empty() {
                                        view! { <span></span> }.into_any()
                                    } else {
                                        view! { <div class="toast">{msg}</div> }.into_any()
                                    }
                                }}
                            </div>
                        }
                        .into_any()
                    }
                    Some(Module::History) => {
                        // v0.2.0-preview: honest History — locally
                        // completed preview checks (Local preview tag) or
                        // a clean empty state. No Firestore reads here.
                        view! {
                            <div>
                                <div class="history-list">
                                    <For
                                        each=move || completed.get()
                                        key=|c| c.id.clone()
                                        let:entry
                                    >
                                        <div class="card history-item">
                                            <div class="history-top">
                                                <span class="mono history-refs">
                                                    {entry.station.label()} " · " {entry.part_ref.label()}
                                                </span>
                                                <span class="local-tag">{move || domain::t(lang.get(), "history.localTag")}</span>
                                            </div>
                                            <p class="history-meta mono">
                                                {entry.completed_at.clone()}
                                                " — " {entry.ok} " OK · " {entry.rework} " Rework · " {entry.ng} " NG"
                                            </p>
                                        </div>
                                    </For>
                                </div>
                                {move || {
                                    if completed.get().is_empty() {
                                        view! {
                                            <div class="card empty-state">
                                                <span class="empty-icon"><Icon kind=IconKind::History /></span>
                                                <h2>{move || domain::t(lang.get(), "modules.history")}</h2>
                                                <p>{move || domain::t(lang.get(), "history.empty")}</p>
                                            </div>
                                        }
                                        .into_any()
                                    } else {
                                        view! { <span></span> }.into_any()
                                    }
                                }}
                            </div>
                        }
                        .into_any()
                    }
                    Some(m) => {
                        // v0.2.0-preview: clean empty-state cards for the
                        // modules not built yet (Dashboard, Macro Lab,
                        // Admin Panel) — icon + one honest line + status
                        // badge. NO raw "Module: ..." debug leak.
                        let name = domain::t(lang.get(), m.name_key());
                        let purpose = match m {
                            Module::Dashboard => domain::t(lang.get(), "empty.dashboard"),
                            Module::MacroLab => domain::t(lang.get(), "empty.macro"),
                            Module::AdminPanel => domain::t(lang.get(), "empty.admin"),
                            _ => "",
                        };
                        view! {
                            <div class="card empty-state">
                                <span class="empty-icon"><Icon kind=icon_for_module(m) /></span>
                                <h2>{name}</h2>
                                <p>{purpose}</p>
                                <span class="status-badge">{move || domain::t(lang.get(), "home.comingPhase2")}</span>
                            </div>
                        }
                        .into_any()
                    }
                    None => {
                        // v0.2.0-preview Home: live plant & shift header
                        // (orange-slash kicker + current Shift mono chip
                        // left, ONE quiet sync pill right), editorial
                        // greeting with the unified neutral role badge
                        // inline, a Primary Action Card (real local
                        // draft status + Start/Resume Audit trigger —
                        // the dead "--" strip is gone, zero fake KPIs),
                        // then the Operations grid (identical geometry
                        // per card) and, Admin only, a separated
                        // Administration section for Admin Panel.
                        let hero_role = role.as_str();
                        let hour = js_sys::Date::new(&JsValue::UNDEFINED).get_hours() as u8;
                        let shift = domain::current_shift(hour);
                        let shift_label = shift.label();
                        let shift_window = shift.window();
                        let done = draft.get().summary().done;
                        let is_real = mode.get().contains("REAL MODE");
                        let sync_text = if done > 0 {
                            domain::tf(lang.get(), "home.localCount", "", &done.to_string())
                        } else if is_real {
                            domain::t(lang.get(), "home.synced").to_string()
                        } else {
                            domain::t(lang.get(), "home.offline").to_string()
                        };
                        let sync_online = is_real && done == 0;
                        let ops: Vec<Module> = modules
                            .iter()
                            .copied()
                            .filter(|m| *m != Module::AdminPanel)
                            .collect();
                        view! {
                            <div>
                                <div class="home-meta">
                                    <p class="kicker home-kicker">
                                        {move || domain::t(lang.get(), "home.kicker")}
                                        <span class="shift-chip mono">{shift_label.clone()}</span>
                                    </p>
                                    <span class=move || if sync_online { "sync-pill sync-online".to_string() } else { "sync-pill".to_string() }>
                                        <span class="sync-dot" aria-hidden="true"></span>
                                        {sync_text}
                                    </span>
                                </div>
                                <div class="home-greeting">
                                    <div class="greeting-row">
                                        <h2 class="greeting-title">
                                            {move || domain::tf(lang.get(), "home.welcome", &profile.get().name, "")}
                                        </h2>
                                        <span class="role-badge">{hero_role}</span>
                                    </div>
                                </div>
                                <div class="action-card">
                                    <div class="action-info">
                                        <p class="action-shift mono">{shift_label} " · " {shift_window}</p>
                                        <p class="action-status">
                                            {move || {
                                                if done > 0 {
                                                    domain::tf(lang.get(), "home.actionDraft", "", &done.to_string())
                                                } else {
                                                    domain::t(lang.get(), "home.actionReady").to_string()
                                                }
                                            }}
                                        </p>
                                    </div>
                                    <button
                                        class="primary-btn action-btn"
                                        on:click=move |_| set_current_module.set(Some(Module::Audit))
                                    >
                                        {move || {
                                            if done > 0 {
                                                domain::t(lang.get(), "home.resumeAudit")
                                            } else {
                                                domain::t(lang.get(), "home.startAudit")
                                            }
                                        }}
                                        <Icon kind=IconKind::ArrowRight />
                                    </button>
                                </div>
                                <div class="modules-head">
                                    <h3 class="modules-title">{move || domain::t(lang.get(), "home.operations")}</h3>
                                    <span class="modules-note">{move || domain::t(lang.get(), "home.modulesPreview")}</span>
                                </div>
                                <div class="tiles">
                                    <For
                                        each=move || ops.clone()
                                        key=|m| m.dom_id()
                                        let:m
                                    >
                                        <button
                                            class=if m == Module::Audit { "tile tile-featured" } else { "tile" }
                                            data-module=m.dom_id()
                                            on:click=move |_| set_current_module.set(Some(m))
                                        >
                                            <span class="tile-icon">
                                                <Icon kind=icon_for_module(m) />
                                            </span>
                                            <span class="tile-body">
                                                <span class="tile-name">
                                                    {move || domain::t(lang.get(), m.name_key())}
                                                </span>
                                                <span class="tile-sub2">
                                                    {move || domain::t(lang.get(), m.subtitle_key())}
                                                </span>
                                            </span>
                                            <span class="tile-chevron">
                                                <Icon kind=IconKind::ChevronRight />
                                            </span>
                                        </button>
                                    </For>
                                </div>
                                {move || {
                                    if role == Role::Admin {
                                        view! {
                                            <div>
                                                <div class="modules-head">
                                                    <h3 class="modules-title">{move || domain::t(lang.get(), "home.administration")}</h3>
                                                </div>
                                                <div class="tiles admin-tiles">
                                                    <button
                                                        class="tile tile-admin"
                                                        data-module="admin"
                                                        on:click=move |_| set_current_module.set(Some(Module::AdminPanel))
                                                    >
                                                        <span class="tile-icon">
                                                            <Icon kind=IconKind::Admin />
                                                        </span>
                                                        <span class="tile-body">
                                                            <span class="tile-name">
                                                                {move || domain::t(lang.get(), Module::AdminPanel.name_key())}
                                                            </span>
                                                            <span class="tile-sub2">
                                                                {move || domain::t(lang.get(), Module::AdminPanel.subtitle_key())}
                                                            </span>
                                                        </span>
                                                        <span class="tile-chevron">
                                                            <Icon kind=IconKind::ChevronRight />
                                                        </span>
                                                    </button>
                                                </div>
                                            </div>
                                        }
                                        .into_any()
                                    } else {
                                        view! { <span></span> }.into_any()
                                    }
                                }}
                            </div>
                        }
                        .into_any()
                    }
                }
            }}

            {move || {
                // Fix #2: the diagnostic Log panel only exists in the DOM
                // when ?debug=1 is in the URL. Normal users never see it
                // (and the Chromium gate reads it via the console instead).
                if debug_mode.get() {
                    view! {
                        <div class="card log-card">
                            <h2>"Log"</h2>
                            <pre class="log">{move || log.get().join("\n")}</pre>
                        </div>
                    }
                    .into_any()
                } else {
                    view! { <span></span> }.into_any()
                }
            }}
        </main>

        // v0.2.0-preview: the version footer shows on Home and Login
        // only — inner module pages have the app-stack header instead
        // (no centered floating footer on inner screens).
        <footer class=move || {
            if session.get().is_none() {
                "app-footer login-footer".to_string()
            } else if current_module.get().is_some() {
                "app-footer app-footer-hidden".to_string()
            } else {
                "app-footer".to_string()
            }
        }>
            {move || domain::tf(lang.get(), "footer.version", "", domain::APP_VERSION)}
        </footer>

        {move || {
            if session.get().is_some() {
                let role = profile.get().role.unwrap_or(Role::Technician);
                // v0.2.0-preview — logical bottom tab bar: REAL daily
                // destinations only (max 4: Home + 3 module tabs),
                // role-aware and view-aware (see
                // domain::bottom_nav_tabs). Switch View is GONE from
                // the bar — it lives in My Account now. My Account
                // opens from the header avatar. The active tab is
                // highlighted on every screen, including sub-views:
                // entering Audit activates the Audit tab.
                let tabs = domain::bottom_nav_tabs(role, view_mode.get());
                let cur = current_module.get();
                view! {
                    <nav class="bottom-nav">
                        <button
                            class=move || if cur.is_none() { "nav-btn active".to_string() } else { "nav-btn".to_string() }
                            data-tab="home"
                            on:click=move |_| set_current_module.set(None)
                        >
                            <Icon kind=IconKind::Home />
                            <span>{move || domain::t(lang.get(), "nav.home")}</span>
                        </button>
                        <For
                            each=move || tabs.to_vec()
                            key=|m| m.dom_id()
                            let:tab
                        >
                            <button
                                class=if cur == Some(tab) { "nav-btn active" } else { "nav-btn" }
                                data-tab=tab.dom_id()
                                on:click=move |_| set_current_module.set(Some(tab))
                            >
                                <Icon kind=icon_for_module(tab) />
                                <span>{move || domain::t(lang.get(), tab.name_key())}</span>
                            </button>
                        </For>
                    </nav>
                }
                .into_any()
            } else {
                view! { <span></span> }.into_any()
            }
        }}

        {move || {
            if show_account.get() {
                let prof = profile.get();
                let role = prof.role.unwrap_or(Role::Technician);
                view! {
                    <div class="sheet-backdrop" on:click=move |_| set_show_account.set(false)>
                        <div
                            class="sheet"
                            on:click=move |ev| ev.stop_propagation()
                        >
                            // Design elevation: centred iOS grabber handle
                            // at the top of the sheet (presentational only).
                            <div class="sheet-grabber" aria-hidden="true"></div>
                            <div class="sheet-head">
                                <h2>{move || domain::t(lang.get(), "account.title")}</h2>
                                <button
                                    class="close-btn"
                                    aria-label="Close"
                                    on:click=move |_| set_show_account.set(false)
                                >
                                    "✕"
                                </button>
                            </div>
                            <div class="profile-card">
                                <div class="profile-avatar">
                                    {domain::avatar_initials(&prof.name)}
                                </div>
                                <div>
                                    <p class="profile-name">{prof.name.clone()}</p>
                                    <p class="profile-line">
                                        {move || domain::tf(lang.get(), "account.matriculeLine", "", &profile.get().matricule)}
                                    </p>
                                    <p class="profile-line">
                                        <span class="role-pill">{role.as_str()}</span>
                                    </p>
                                </div>
                            </div>
                            // v0.2.0-preview: grouped settings rows with
                            // IDENTICAL label styling (Language /
                            // Appearance / Switch view / Version).
                            // Language is a styled neutral <select>;
                            // Appearance is a System / Light / Dark
                            // segmented control (persisted in
                            // localStorage); Switch view opens the role
                            // view picker (moved out of the bottom bar);
                            // Version is .mono. Environment +
                            // Diagnostics live inside a collapsed
                            // Developer tools disclosure, visible only
                            // with ?debug=1 or as Admin — normal
                            // Technicians never see spike/debug strings.
                            <div class="settings-group">
                            <div class="settings-row">
                                <span class="settings-label">{move || domain::t(lang.get(), "menu.language")}</span>
                                <select
                                    class="lang-select"
                                    aria-label=move || domain::t(lang.get(), "menu.language")
                                    prop:value=move || lang.get().code()
                                    on:change=move |ev| {
                                        let v = event_target_value(&ev);
                                        on_set_lang(Lang::from_code(&v));
                                    }
                                >
                                    <option value="en">"English"</option>
                                    <option value="fr">"Français"</option>
                                </select>
                            </div>
                            <div class="settings-row">
                                <span class="settings-label">{move || domain::t(lang.get(), "account.appearance")}</span>
                                <div class="segmented segmented-sm" role="tablist" aria-label="Appearance">
                                    <span class=move || match theme.get() {
                                        Theme::System => "segmented-thumb thumb-0".to_string(),
                                        Theme::Light => "segmented-thumb thumb-1".to_string(),
                                        Theme::Dark => "segmented-thumb thumb-2".to_string(),
                                    }></span>
                                    <button
                                        type="button"
                                        role="tab"
                                        class=move || if theme.get() == Theme::System { "segmented-option active".to_string() } else { "segmented-option".to_string() }
                                        on:click=move |_| on_set_theme(Theme::System)
                                    >
                                        {move || domain::t(lang.get(), "account.themeSystem")}
                                    </button>
                                    <button
                                        type="button"
                                        role="tab"
                                        class=move || if theme.get() == Theme::Light { "segmented-option active".to_string() } else { "segmented-option".to_string() }
                                        on:click=move |_| on_set_theme(Theme::Light)
                                    >
                                        {move || domain::t(lang.get(), "account.themeLight")}
                                    </button>
                                    <button
                                        type="button"
                                        role="tab"
                                        class=move || if theme.get() == Theme::Dark { "segmented-option active".to_string() } else { "segmented-option".to_string() }
                                        on:click=move |_| on_set_theme(Theme::Dark)
                                    >
                                        {move || domain::t(lang.get(), "account.themeDark")}
                                    </button>
                                </div>
                            </div>
                            {move || {
                                if domain::show_switch_view(role) {
                                    view! {
                                        <button
                                            class="settings-row settings-row-action"
                                            on:click=move |_| {
                                                set_show_account.set(false);
                                                set_show_switch.set(true);
                                            }
                                        >
                                            <span class="settings-label">{move || domain::t(lang.get(), "account.switchView")}</span>
                                            <span class="settings-value"><Icon kind=IconKind::ChevronRight /></span>
                                        </button>
                                    }
                                    .into_any()
                                } else {
                                    view! { <span></span> }.into_any()
                                }
                            }}
                            <div class="settings-row">
                                <span class="settings-label">{move || domain::t(lang.get(), "account.version")}</span>
                                <span class="settings-value mono">{"v"}{domain::APP_VERSION}</span>
                            </div>
                            </div>
                            {move || {
                                if debug_mode.get() || role == Role::Admin {
                                    view! {
                                        <details class="dev-tools">
                                            <summary class="dev-tools-summary">
                                                {move || domain::t(lang.get(), "account.devTools")}
                                            </summary>
                                            <div class="settings-group">
                                                <div class="settings-row">
                                                    <span class="settings-label">{move || domain::t(lang.get(), "account.environment")}</span>
                                                    <span
                                                        class="env-pill"
                                                        title=move || mode.get()
                                                    >
                                                        <span class="env-dot" aria-hidden="true"></span>
                                                        {move || {
                                                            let m = mode.get();
                                                            if m.contains("benteler-rust-spike") {
                                                                domain::t(lang.get(), "account.environmentShort").to_string()
                                                            } else {
                                                                "Mock mode".to_string()
                                                            }
                                                        }}
                                                    </span>
                                                </div>
                                                <div class="settings-row">
                                                    <span class="settings-label">{move || domain::t(lang.get(), "account.diagnostics")}</span>
                                                    <button
                                                        class="diag-btn"
                                                        disabled=move || export_busy.get()
                                                        on:click=on_export_sample.clone()
                                                    >
                                                        {move || domain::t(lang.get(), "account.exportSample")}
                                                    </button>
                                                </div>
                                            </div>
                                            {move || {
                                                let s = export_status.get();
                                                if s.is_empty() {
                                                    view! { <p></p> }.into_any()
                                                } else {
                                                    view! { <p class="export-status">{s}</p> }.into_any()
                                                }
                                            }}
                                        </details>
                                    }
                                    .into_any()
                                } else {
                                    view! { <span></span> }.into_any()
                                }
                            }}
                            <button class="signout-btn" on:click=on_sign_out.clone()>
                                {move || domain::t(lang.get(), "account.signOut")}
                            </button>
                            <img class="sheet-logo" src="benteler-logo.svg" alt="BENTELER" />
                        </div>
                    </div>
                }
                .into_any()
            } else {
                view! { <span></span> }.into_any()
            }
        }}

        {move || {
            if show_switch.get() {
                // v0.2.0-preview: Switch View is now a clean ROLE VIEW
                // picker (moved out of the bottom tab bar into My
                // Account): Audit view (default tab set) or Macro Lab
                // view (Macro Tech tab set: Macro Lab | History |
                // Audit). Picking a view re-derives the bottom tabs
                // from domain::bottom_nav_tabs — no routing change.
                view! {
                    <div class="sheet-backdrop" on:click=move |_| set_show_switch.set(false)>
                        <div
                            class="sheet"
                            on:click=move |ev| ev.stop_propagation()
                        >
                            <div class="sheet-grabber" aria-hidden="true"></div>
                            <div class="sheet-head">
                                <h2>{move || domain::t(lang.get(), "menu.switch")}</h2>
                                <button
                                    class="close-btn"
                                    aria-label="Close"
                                    on:click=move |_| set_show_switch.set(false)
                                >
                                    "✕"
                                </button>
                            </div>
                            <div class="switch-list">
                                <button
                                    class="switch-option"
                                    data-view="audit"
                                    on:click=move |_| {
                                        set_view_mode.set(ViewMode::Audit);
                                        set_current_module.set(None);
                                        set_show_switch.set(false);
                                    }
                                >
                                    <Icon kind=IconKind::Audit />
                                    <span>{move || domain::t(lang.get(), "menu.switchToAudit")}</span>
                                </button>
                                <button
                                    class="switch-option"
                                    data-view="macro"
                                    on:click=move |_| {
                                        set_view_mode.set(ViewMode::Macro);
                                        set_current_module.set(Some(Module::MacroLab));
                                        set_show_switch.set(false);
                                    }
                                >
                                    <Icon kind=IconKind::MacroLab />
                                    <span>{move || domain::t(lang.get(), "menu.switchToMacro")}</span>
                                </button>
                            </div>
                        </div>
                    </div>
                }
                .into_any()
            } else {
                view! { <span></span> }.into_any()
            }
        }}
    }
}
