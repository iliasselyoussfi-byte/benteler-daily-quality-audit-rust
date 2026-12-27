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
use benteler_domain::{Lang, Module, Role};
use benteler_firebase::{Backend, FirebaseConfig, Session};
use gloo_storage::{LocalStorage, Storage};
use leptos::ev::SubmitEvent;
use leptos::prelude::*;
use std::sync::Arc;
use wasm_bindgen::prelude::*;

type SharedBackend = Arc<Backend>;

#[wasm_bindgen(start)]
pub fn start() {
    console_error_panic_hook::set_once();
    wasm_logger::init(wasm_logger::Config::default());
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
    };
    let (d1, d2) = paths.split_once('|').unwrap_or((paths, ""));
    let (d2, d3) = d2.split_once('|').unwrap_or((d2, ""));
    view! {
        <svg
            class="icon"
            viewBox="0 0 24 24"
            fill="none"
            stroke="currentColor"
            stroke-width="2"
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
    let (lang_open, set_lang_open) = signal(false);
    let (matricule, set_matricule) = signal(String::new());
    let (email_input, set_email_input) = signal(String::new());
    let (use_email, set_use_email) = signal(false);
    let (password, set_password) = signal(String::new());
    let (signing_in, set_signing_in) = signal(false);
    let (auth_error, set_auth_error) = signal(String::new());
    let (export_status, set_export_status) = signal(String::new());
    let (export_busy, set_export_busy) = signal(false);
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
                set_show_account.set(false);
                set_show_switch.set(false);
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
        // Design elevation: sleek 56px header — geometric monogram badge +
        // short title "Quality Audit" (header.subtitle) on the left, ONLY
        // the avatar on the right. The v0.1.0 pill is gone from the top
        // bar (it lives in the Account sheet & footer only).
        // iPhone fix #2: the login screen has its own Benteler hero
        // header, so the top app bar is redundant there — hide it
        // (display:none, out of the flow) until a session exists.
        // Class binding only; no signal or routing change.
        <header class=move || if session.get().is_some() { "app-header".to_string() } else { "app-header app-header-hidden".to_string() }>
            <div class="header-left">
                <div class="logo">"B"</div>
                <div class="header-titles">
                    <h1>{move || domain::t(lang.get(), "header.subtitle")}</h1>
                </div>
            </div>
            <div class="header-right">
                {move || {
                    if session.get().is_some() {
                        // Fix #7: proper initials (Test Admin -> "TA"),
                        // not a single "T" for every test user.
                        let initials = domain::avatar_initials(&profile.get().name);
                        view! {
                            <button
                                class="avatar-btn"
                                aria-label="My Account"
                                on:click=move |_| set_show_account.set(true)
                            >
                                {initials}
                                <span class="online-dot" aria-label="online"></span>
                            </button>
                        }
                        .into_any()
                    } else {
                        view! { <span></span> }.into_any()
                    }
                }}
            </div>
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
                    // Design elevation: flagship login — Deep Navy hero
                    // header (emblem, title, "Kenitra Plant • Daily
                    // Quality Audit") with the white Sign-In card
                    // overlapping it by -32px. Handlers/logic unchanged.
                    let on_sign_in = on_sign_in.clone();
                    return view! {
                        <div class="login-view">
                            <div class="login-hero">
                                <div class="login-emblem">"B"</div>
                                <p class="login-hero-title">"BENTELER"</p>
                                <p class="login-hero-subtitle">"Kenitra Plant • Daily Quality Audit"</p>
                            </div>
                        <div class="card login-card">
                            <h2>{move || domain::t(lang.get(), "auth.signin")}</h2>
                            <form on:submit=on_sign_in>
                                {move || {
                                    if use_email.get() {
                                        view! {
                                            <label class="field">
                                                <span>{move || domain::t(lang.get(), "auth.email")}</span>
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
                                                <span>{move || domain::t(lang.get(), "auth.matricule")}</span>
                                                <input
                                                    type="text"
                                                    inputmode="numeric"
                                                    pattern="[0-9]*"
                                                    autocomplete="username"
                                                    placeholder="001"
                                                    prop:value=move || matricule.get()
                                                    on:input=move |ev| set_matricule.set(event_target_value(&ev))
                                                />
                                            </label>
                                        }
                                        .into_any()
                                    }
                                }}
                                <label class="field">
                                    <span>{move || domain::t(lang.get(), "auth.password")}</span>
                                    <input
                                        type="password"
                                        autocomplete="current-password"
                                        prop:value=move || password.get()
                                        on:input=move |ev| set_password.set(event_target_value(&ev))
                                    />
                                </label>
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
                                </button>
                            </form>
                            <p class="note">
                                <button
                                    class="link-btn"
                                    on:click=move |_| set_use_email.update(|v| *v = !*v)
                                >
                                    {move || {
                                        if use_email.get() {
                                            domain::t(lang.get(), "auth.useMatricule")
                                        } else {
                                            domain::t(lang.get(), "auth.useEmail")
                                        }
                                    }}
                                </button>
                            </p>
                            <p class="note">{move || domain::t(lang.get(), "auth.sessionHint")}</p>
                            // Design elevation: "Forgot Password?" is a
                            // muted footer note with a clean non-underlined
                            // navy trigger (CSS .forgot-note); the
                            // "Use email instead" control above is styled
                            // as a full-width ghost pill button (CSS
                            // .link-btn). Both handlers are unchanged.
                            <p class="note forgot-note">
                                <a href="#" on:click=move |ev| {
                                    ev.prevent_default();
                                }>
                                    {move || domain::t(lang.get(), "auth.forgot")}
                                </a>
                                " " {move || domain::t(lang.get(), "auth.forgotInfo")}
                            </p>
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
                    Some(m) => {
                        // Placeholder module view (Phase 2 builds the real module).
                        let name = domain::t(lang.get(), m.name_key());
                        let m2 = m;
                        view! {
                            <div class="card">
                                <h2>{name}</h2>
                                <p>{move || domain::t(lang.get(), "home.comingPhase2")}</p>
                                <p class="note">"Module: " {m2.dom_id()}</p>
                                <button
                                    class="primary-btn"
                                    on:click=move |_| set_current_module.set(None)
                                >
                                    {move || domain::t(lang.get(), "home.back")}
                                </button>
                            </div>
                        }
                        .into_any()
                    }
                    None => {
                        // Design elevation: Bento home — a compact Navy
                        // gradient Welcome Hero Card (greeting, role pill,
                        // plant/connection status) replaces the plain
                        // stacked "Welcome / Your modules" text; the
                        // modules label becomes a micro-label above the
                        // grid. Greeting, role and module order/logic
                        // are unchanged.
                        let hero_role = role.as_str();
                        view! {
                            <div>
                                <div class="welcome-hero">
                                    <div>
                                        <p class="welcome-hero-eyebrow">"Kenitra Plant • Daily Quality Audit"</p>
                                        <h2 class="welcome">
                                            {move || domain::tf(lang.get(), "home.welcome", &profile.get().name, "")}
                                        </h2>
                                        <p class="welcome-hero-status">
                                            <span class="status-dot" aria-hidden="true"></span>
                                            {move || domain::t(lang.get(), "account.online")}
                                        </p>
                                    </div>
                                    // iPhone fix #3: the environment
                                    // indicator lives in the welcome hero
                                    // now — a tiny pill under the role
                                    // pill. Short form only here; the
                                    // full mode text is in My Account.
                                    <div class="hero-side">
                                        <span class="role-pill hero-role">{hero_role}</span>
                                        <span class="hero-mode">
                                            <span class="status-dot" aria-hidden="true"></span>
                                            {move || if mode.get().starts_with("REAL") { "REAL MODE" } else { "MOCK MODE" }}
                                        </span>
                                    </div>
                                </div>
                                <h3 class="modules-label">{move || domain::t(lang.get(), "home.title")}</h3>
                                <div class="tiles">
                                    <For
                                        each=move || modules.to_vec()
                                        key=|m| m.dom_id()
                                        let:m
                                    >
                                        <button
                                            class="tile"
                                            data-module=m.dom_id()
                                            on:click=move |_| set_current_module.set(Some(m))
                                        >
                                            <span class="tile-icon">
                                                <Icon kind=icon_for_module(m) />
                                            </span>
                                            <span class="tile-name">
                                                {move || domain::t(lang.get(), m.name_key())}
                                            </span>
                                            // Design elevation: the repetitive "Coming in Phase 2"
                                            // text is now a delicate micro-pill "Phase 2" in the
                                            // top-right corner of the card (CSS .tile-sub).
                                            <span class="tile-sub">
                                                {move || domain::t(lang.get(), "home.phase2")}
                                            </span>
                                        </button>
                                    </For>
                                </div>
                                <div class="card export-card">
                                    <h3>{move || domain::t(lang.get(), "home.exportSample")}</h3>
                                    <p class="note">
                                        {move || domain::t(lang.get(), "home.exportSampleDesc")}
                                    </p>
                                    <button
                                        class="primary-btn"
                                        disabled=move || export_busy.get()
                                        on:click=on_export_sample.clone()
                                    >
                                        {move || domain::t(lang.get(), "home.exportLoad")}
                                    </button>
                                    {move || {
                                        let s = export_status.get();
                                        if s.is_empty() {
                                            view! { <p></p> }.into_any()
                                        } else {
                                            view! { <p class="note">{s}</p> }.into_any()
                                        }
                                    }}
                                </div>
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

        // iPhone fix #2: the login footer has no dock to clear.
        // Class binding only.
        <footer class=move || if session.get().is_some() { "app-footer".to_string() } else { "app-footer login-footer".to_string() }>
            {move || domain::tf(lang.get(), "footer.version", "", domain::APP_VERSION)}
        </footer>

        {move || {
            if session.get().is_some() {
                let role = profile.get().role.unwrap_or(Role::Technician);
                let show_sw = domain::show_switch_view(role);
                view! {
                    // Design elevation: floating Liquid Glass dock. The
                    // Home tab carries the Ice-Blue active pill when no
                    // module is open (class only — no routing change).
                    <nav class="bottom-nav">
                        <button
                            class=move || if current_module.get().is_none() { "nav-btn active".to_string() } else { "nav-btn".to_string() }
                            on:click=move |_| set_current_module.set(None)
                        >
                            <Icon kind=IconKind::Home />
                            <span>{move || domain::t(lang.get(), "nav.home")}</span>
                        </button>
                        {move || {
                            if show_sw {
                                view! {
                                    <button
                                        class="nav-btn"
                                        on:click=move |_| set_show_switch.set(true)
                                    >
                                        <Icon kind=IconKind::Switch />
                                        <span>{move || domain::t(lang.get(), "menu.switch")}</span>
                                    </button>
                                }
                                .into_any()
                            } else {
                                view! { <span></span> }.into_any()
                            }
                        }}
                        <button
                            class=move || if show_account.get() { "nav-btn active".to_string() } else { "nav-btn".to_string() }
                            on:click=move |_| set_show_account.set(true)
                        >
                            <Icon kind=IconKind::Account />
                            <span>{move || domain::t(lang.get(), "account.title")}</span>
                        </button>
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
                                    <span class="online-dot" aria-label="online"></span>
                                </div>
                                <div>
                                    <p class="profile-name">{prof.name.clone()}</p>
                                    <p class="profile-line">
                                        {move || domain::tf(lang.get(), "account.matriculeLine", "", &profile.get().matricule)}
                                    </p>
                                    <p class="profile-line">
                                        <span class="role-pill">{role.as_str()}</span>
                                        " " {move || domain::t(lang.get(), "account.online")}
                                    </p>
                                </div>
                            </div>
                            // Design elevation: Language & Version are
                            // clean iOS-style grouped settings rows in one
                            // .settings-group (handlers unchanged).
                            <div class="settings-group">
                            <button
                                class="lang-row"
                                aria-expanded=move || lang_open.get()
                                on:click=move |_| set_lang_open.update(|v| *v = !*v)
                            >
                                <span>{move || domain::t(lang.get(), "menu.language")}</span>
                                <span>
                                    {move || {
                                        if lang.get() == Lang::Fr { "Français" } else { "English" }
                                    }}
                                    " " {move || if lang_open.get() { "▴" } else { "▾" }}
                                </span>
                            </button>
                            <div class="settings-row">
                                <span>{move || domain::t(lang.get(), "account.version")}</span>
                                <span class="settings-value">{"v"}{domain::APP_VERSION}</span>
                            </div>
                            </div>
                            {move || {
                                if lang_open.get() {
                                    view! {
                                        <div class="lang-options">
                                            <button
                                                class="lang-option"
                                                on:click=move |_| { on_set_lang(Lang::En); set_lang_open.set(false); }
                                            >
                                                "English"
                                                {move || if lang.get() == Lang::En { " ✓" } else { "" }}
                                            </button>
                                            <button
                                                class="lang-option"
                                                on:click=move |_| { on_set_lang(Lang::Fr); set_lang_open.set(false); }
                                            >
                                                "Français"
                                                {move || if lang.get() == Lang::Fr { " ✓" } else { "" }}
                                            </button>
                                        </div>
                                    }
                                    .into_any()
                                } else {
                                    view! { <span></span> }.into_any()
                                }
                            }}
                            // iPhone fix #3: the full environment text
                            // ("REAL MODE — test project …") is findable
                            // here in My Account, now that the standalone
                            // strip is gone from the top flow.
                            <p class="note">{move || mode.get()}</p>
                            <button class="signout-btn" on:click=on_sign_out.clone()>
                                {move || domain::t(lang.get(), "account.signOut")}
                            </button>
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
                let role = profile.get().role.unwrap_or(Role::Technician);
                let modules = domain::modules_for_role(role);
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
                                <For
                                    each=move || modules.to_vec()
                                    key=|m| m.dom_id()
                                    let:m
                                >
                                    <button
                                        class="switch-option"
                                        data-module=m.dom_id()
                                        on:click=move |_| {
                                            set_current_module.set(Some(m));
                                            set_show_switch.set(false);
                                        }
                                    >
                                        <Icon kind=icon_for_module(m) />
                                        <span>{move || domain::t(lang.get(), m.name_key())}</span>
                                    </button>
                                </For>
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
