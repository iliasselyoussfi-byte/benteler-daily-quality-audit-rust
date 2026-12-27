//! benteler-domain — Phase 1.
//!
//! Pure-Rust domain rules for the BENTELER Daily Quality Audit Rust rebuild:
//! roles, module gating, EN/FR strings, and the Phase 1 test-account
//! matricule mapping. No WASM dependency: everything here is unit-tested
//! on native with plain `cargo test`.
//!
//! # Role / module gating (live-app parity)
//! - Admin: Audit, Dashboard, Macro Lab, History, Admin Panel (all five)
//! - Manager: Audit, Dashboard, Macro Lab, History (no Admin Panel)
//! - Technician: Audit, Macro Lab, History (no Dashboard, no Admin Panel)
//! A user only ever SEES the modules their role permits — the UI renders
//! tiles / nav entries from `modules_for_role`, never from a hardcoded list.

use serde::{Deserialize, Serialize};

/// App version, stamped from the workspace Cargo.toml version.
/// Shown in the footer and in My Account.
pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");

// ===========================================================================
// Roles
// ===========================================================================

/// User role, stored as the `role` field of the `users/{uid}` Firestore doc.
/// The live app uses exactly these three strings ("Admin" / "Manager" /
/// "Technician") — keep them identical so the same Firestore data works.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Role {
    Admin,
    Manager,
    Technician,
}

impl Role {
    /// Parse the Firestore `role` string. Unknown / missing -> None
    /// (caller treats it as "no modules", never as a default role).
    pub fn from_str(s: &str) -> Option<Self> {
        match s {
            "Admin" => Some(Role::Admin),
            "Manager" => Some(Role::Manager),
            "Technician" => Some(Role::Technician),
            _ => None,
        }
    }

    /// The Firestore `role` string.
    pub fn as_str(&self) -> &'static str {
        match self {
            Role::Admin => "Admin",
            Role::Manager => "Manager",
            Role::Technician => "Technician",
        }
    }
}

// ===========================================================================
// Modules
// ===========================================================================

/// The five live-app modules. Phase 1 builds the shell only: Audit,
/// Dashboard and Macro Lab are PLACEHOLDER cards ("coming in Phase 2").
/// History and Admin Panel are placeholders too in Phase 1.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Module {
    Audit,
    Dashboard,
    MacroLab,
    History,
    AdminPanel,
}

impl Module {
    /// i18n key for the module name (live-app wording, see strings module).
    pub fn name_key(&self) -> &'static str {
        match self {
            Module::Audit => "modules.audit",
            Module::Dashboard => "modules.dashboard",
            Module::MacroLab => "modules.macro",
            Module::History => "modules.history",
            Module::AdminPanel => "menu.admin",
        }
    }

    /// i18n key for the honest one-line module subtitle shown under the
    /// module name on the home grid (2026 overhaul — no fake content).
    pub fn subtitle_key(&self) -> &'static str {
        match self {
            Module::Audit => "modules.auditSub",
            Module::Dashboard => "modules.dashboardSub",
            Module::MacroLab => "modules.macroSub",
            Module::History => "modules.historySub",
            Module::AdminPanel => "modules.adminSub",
        }
    }

    /// Stable id used in the DOM (data-module) so the Chromium gate can
    /// assert exactly which modules each role sees.
    pub fn dom_id(&self) -> &'static str {
        match self {
            Module::Audit => "audit",
            Module::Dashboard => "dashboard",
            Module::MacroLab => "macro",
            Module::History => "history",
            Module::AdminPanel => "admin",
        }
    }
}

/// Modules a role may see, in home-screen order.
pub fn modules_for_role(role: Role) -> &'static [Module] {
    match role {
        Role::Admin => &[
            Module::Audit,
            Module::Dashboard,
            Module::MacroLab,
            Module::History,
            Module::AdminPanel,
        ],
        Role::Manager => &[
            Module::Audit,
            Module::Dashboard,
            Module::MacroLab,
            Module::History,
        ],
        Role::Technician => &[Module::Audit, Module::MacroLab, Module::History],
    }
}

/// Whether `role` may see `module`.
pub fn can_see(role: Role, module: Module) -> bool {
    modules_for_role(role).contains(&module)
}

/// Switch View (live parity): shown when the user has >= 2 reachable
/// modules. It lets them switch between their permitted module views.
pub fn show_switch_view(role: Role) -> bool {
    modules_for_role(role).len() >= 2
}

// ===========================================================================
// View mode + role-aware bottom navigation (v0.2.0-preview)
// ===========================================================================

/// Which daily view the user is working in. Audit view is the default;
/// Macro view puts Macro Lab first (the live app's "Macro Tech" view).
/// The bottom tab bar is derived from this + the role — never hardcoded
/// in the UI.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ViewMode {
    Audit,
    Macro,
}

/// Module tabs for the bottom bar, in order, EXCLUDING Home (the UI
/// always prepends the Home tab, so the bar is Home + these three).
/// - Admin / Manager, Audit view: Audit | Dashboard | History
/// - Technician, Audit view: Audit | Macro Lab | History
/// - Any role, Macro view: Macro Lab | History | Audit
/// Admin Panel is deliberately NOT a tab: it lives in its own
/// Administration section on Home (Admin only).
pub fn bottom_nav_tabs(role: Role, view: ViewMode) -> &'static [Module] {
    match view {
        ViewMode::Macro => &[Module::MacroLab, Module::History, Module::Audit],
        ViewMode::Audit => match role {
            Role::Admin | Role::Manager => {
                &[Module::Audit, Module::Dashboard, Module::History]
            }
            Role::Technician => &[Module::Audit, Module::MacroLab, Module::History],
        },
    }
}

// ===========================================================================
// Shift (v0.2.0-preview) — pure domain helper, unit-tested
// ===========================================================================

/// Plant shift, from the hour of day (local time):
/// Shift 1 · 06:00–14:00, Shift 2 · 14:00–22:00, Shift 3 · 22:00–06:00.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Shift {
    Shift1,
    Shift2,
    Shift3,
}

impl Shift {
    /// `hour` is 0–23 (local). Out-of-range hours fall through to Shift 3
    /// (night), never panic.
    pub fn from_hour(hour: u8) -> Self {
        match hour {
            6..=13 => Shift::Shift1,
            14..=21 => Shift::Shift2,
            _ => Shift::Shift3,
        }
    }

    pub fn number(&self) -> u8 {
        match self {
            Shift::Shift1 => 1,
            Shift::Shift2 => 2,
            Shift::Shift3 => 3,
        }
    }

    /// "Shift 1" — same wording EN and FR, as in the live app.
    pub fn label(&self) -> String {
        format!("Shift {}", self.number())
    }

    /// "06:00–14:00" etc. (mono, in the UI).
    pub fn window(&self) -> &'static str {
        match self {
            Shift::Shift1 => "06:00–14:00",
            Shift::Shift2 => "14:00–22:00",
            Shift::Shift3 => "22:00–06:00",
        }
    }
}

/// Current shift from an hour of day. Thin wrapper so call sites read
/// `current_shift(hour)` instead of the enum constructor.
pub fn current_shift(hour: u8) -> Shift {
    Shift::from_hour(hour)
}

// ===========================================================================
// Appearance theme (v0.2.0-preview)
// ===========================================================================

/// Light / dark appearance. `System` follows the OS
/// (`prefers-color-scheme`). Persisted in localStorage under
/// `Theme::STORAGE_KEY`; the UI resolves it to a concrete theme at boot
/// (and on change) via `is_dark(system_dark)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Theme {
    System,
    Light,
    Dark,
}

impl Theme {
    pub const STORAGE_KEY: &'static str = "ksp_theme";

    pub fn from_code(code: &str) -> Self {
        match code {
            "light" => Theme::Light,
            "dark" => Theme::Dark,
            _ => Theme::System,
        }
    }

    pub fn code(&self) -> &'static str {
        match self {
            Theme::System => "system",
            Theme::Light => "light",
            Theme::Dark => "dark",
        }
    }

    /// Resolve to a concrete dark/light choice. `system_dark` is the
    /// OS `prefers-color-scheme: dark` value at call time.
    pub fn is_dark(&self, system_dark: bool) -> bool {
        match self {
            Theme::Dark => true,
            Theme::Light => false,
            Theme::System => system_dark,
        }
    }
}

// ===========================================================================
// Audit workbench — local draft only (v0.2.0-preview)
// ===========================================================================
//
// Phase 2 taste, client-side ONLY: the draft lives in localStorage and
// nothing is written to Firestore (neither the test project nor
// production). The structs are typed + serde so the next phase can swap
// the localStorage persistence for IndexedDB / Firestore sync without
// changing the UI. localStorage keys live here so the app and the tests
// agree on them.

/// localStorage key for the in-progress audit draft.
pub const DRAFT_KEY: &str = "ksp_audit_draft_v1";
/// localStorage key for locally completed preview checks (shown in History).
pub const COMPLETED_KEY: &str = "ksp_audit_history_v1";

/// Inspection station (context selector on the Audit workbench).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Station {
    Op200,
    Inline3d,
    Gp12,
    Macrocut,
}

impl Station {
    pub fn all() -> [Station; 4] {
        [Station::Op200, Station::Inline3d, Station::Gp12, Station::Macrocut]
    }

    pub fn label(&self) -> &'static str {
        match self {
            Station::Op200 => "OP 200",
            Station::Inline3d => "Inline 3D",
            Station::Gp12 => "GP12",
            Station::Macrocut => "Macrocut",
        }
    }
}

/// Part reference (context selector on the Audit workbench). Labels are
/// the live app's project short names; the UI renders them in .mono.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PartRef {
    Flca,
    Fsf,
    CExt,
    Rtb,
    FrontBumper,
    RearBumper,
}

impl PartRef {
    pub fn all() -> [PartRef; 6] {
        [
            PartRef::Flca,
            PartRef::Fsf,
            PartRef::CExt,
            PartRef::Rtb,
            PartRef::FrontBumper,
            PartRef::RearBumper,
        ]
    }

    pub fn label(&self) -> &'static str {
        match self {
            PartRef::Flca => "FLCA",
            PartRef::Fsf => "FSF",
            PartRef::CExt => "CExt",
            PartRef::Rtb => "RTB",
            PartRef::FrontBumper => "Front Bumper",
            PartRef::RearBumper => "Rear Bumper",
        }
    }
}

/// Verdict for one inspection check.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CheckStatus {
    Ok,
    Rework,
    Ng,
}

impl CheckStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            CheckStatus::Ok => "OK",
            CheckStatus::Rework => "Rework",
            CheckStatus::Ng => "NG",
        }
    }
}

/// One default inspection check for a station, in both languages.
pub struct CheckDef {
    pub id: &'static str,
    pub en: &'static str,
    pub fr: &'static str,
}

const CHECKS_OP200: &[CheckDef] = &[
    CheckDef { id: "weld-seam", en: "Weld seam", fr: "Cordon de soudure" },
    CheckDef { id: "dimensions", en: "Dimensions", fr: "Dimensions" },
    CheckDef { id: "surface", en: "Surface", fr: "Surface" },
    CheckDef { id: "marking", en: "Marking", fr: "Marquage" },
];
const CHECKS_INLINE3D: &[CheckDef] = &[
    CheckDef { id: "dimensions", en: "Dimensions", fr: "Dimensions" },
    CheckDef { id: "surface", en: "Surface", fr: "Surface" },
    CheckDef { id: "fixation", en: "Fixation", fr: "Fixation" },
    CheckDef { id: "marking", en: "Marking", fr: "Marquage" },
];
const CHECKS_GP12: &[CheckDef] = &[
    CheckDef { id: "containment", en: "Containment", fr: "Confinement" },
    CheckDef { id: "dimensions", en: "Dimensions", fr: "Dimensions" },
    CheckDef { id: "surface", en: "Surface", fr: "Surface" },
    CheckDef { id: "marking", en: "Marking", fr: "Marquage" },
];
const CHECKS_MACROCUT: &[CheckDef] = &[
    CheckDef { id: "weld-seam", en: "Weld seam", fr: "Cordon de soudure" },
    CheckDef { id: "macro-etch", en: "Macro etch", fr: "Attaque macro" },
    CheckDef { id: "dimensions", en: "Dimensions", fr: "Dimensions" },
    CheckDef { id: "surface", en: "Surface", fr: "Surface" },
];

/// The 4 default checks for a station.
pub fn default_checks(station: Station) -> &'static [CheckDef] {
    match station {
        Station::Op200 => CHECKS_OP200,
        Station::Inline3d => CHECKS_INLINE3D,
        Station::Gp12 => CHECKS_GP12,
        Station::Macrocut => CHECKS_MACROCUT,
    }
}

/// Label for a check id in a language (falls back to the id itself so a
/// stale draft never shows a blank row).
pub fn check_label(check_id: &str, station: Station, lang: Lang) -> String {
    for def in default_checks(station) {
        if def.id == check_id {
            return match lang {
                Lang::En => def.en.to_string(),
                Lang::Fr => def.fr.to_string(),
            };
        }
    }
    check_id.to_string()
}

/// State of one check inside a draft.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuditCheckState {
    pub check_id: String,
    pub status: Option<CheckStatus>,
    pub note: String,
    pub qty: u32,
}

impl AuditCheckState {
    pub fn fresh(check_id: &str) -> Self {
        AuditCheckState { check_id: check_id.to_string(), status: None, note: String::new(), qty: 1 }
    }
}

/// Summary counts for a draft / completed check.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct DraftSummary {
    pub ok: usize,
    pub rework: usize,
    pub ng: usize,
    pub done: usize,
    pub total: usize,
    /// Whole-percent completion (0–100).
    pub pct: u8,
}

/// In-progress audit draft (localStorage only — see module docs).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuditDraft {
    pub station: Station,
    pub part_ref: PartRef,
    pub checks: Vec<AuditCheckState>,
    /// ISO timestamp of the last local save (display only).
    pub updated_at: String,
}

impl AuditDraft {
    pub fn fresh(station: Station, part_ref: PartRef) -> Self {
        AuditDraft {
            station,
            part_ref,
            checks: default_checks(station)
                .iter()
                .map(|d| AuditCheckState::fresh(d.id))
                .collect(),
            updated_at: String::new(),
        }
    }

    /// Switch station: the check list is rebuilt for the new station
    /// (checks are per-station), the part is kept.
    pub fn set_station(&mut self, station: Station) {
        if self.station != station {
            self.station = station;
            self.checks = default_checks(station)
                .iter()
                .map(|d| AuditCheckState::fresh(d.id))
                .collect();
        }
    }

    pub fn set_status(&mut self, check_id: &str, status: CheckStatus) {
        if let Some(c) = self.checks.iter_mut().find(|c| c.check_id == check_id) {
            c.status = Some(status);
        }
    }

    pub fn set_note(&mut self, check_id: &str, note: String) {
        if let Some(c) = self.checks.iter_mut().find(|c| c.check_id == check_id) {
            c.note = note;
        }
    }

    pub fn set_qty(&mut self, check_id: &str, qty: u32) {
        if let Some(c) = self.checks.iter_mut().find(|c| c.check_id == check_id) {
            c.qty = qty.clamp(1, 99);
        }
    }

    pub fn summary(&self) -> DraftSummary {
        let mut s = DraftSummary { ok: 0, rework: 0, ng: 0, done: 0, total: self.checks.len(), pct: 0 };
        for c in &self.checks {
            match c.status {
                Some(CheckStatus::Ok) => s.ok += 1,
                Some(CheckStatus::Rework) => s.rework += 1,
                Some(CheckStatus::Ng) => s.ng += 1,
                None => {}
            }
        }
        s.done = s.ok + s.rework + s.ng;
        if s.total > 0 {
            s.pct = ((s.done as u64 * 100) / s.total as u64) as u8;
        }
        s
    }

    pub fn is_complete(&self) -> bool {
        !self.checks.is_empty() && self.checks.iter().all(|c| c.status.is_some())
    }
}

/// A locally completed preview check, shown in History with a
/// "Local preview" tag. Never synced — Phase 2 replaces this with
/// Firestore-backed history.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompletedCheck {
    pub id: String,
    pub station: Station,
    pub part_ref: PartRef,
    pub ok: usize,
    pub rework: usize,
    pub ng: usize,
    pub total: usize,
    pub completed_at: String,
}

impl CompletedCheck {
    pub fn from_draft(id: String, draft: &AuditDraft, completed_at: String) -> Self {
        let s = draft.summary();
        CompletedCheck {
            id,
            station: draft.station,
            part_ref: draft.part_ref,
            ok: s.ok,
            rework: s.rework,
            ng: s.ng,
            total: s.total,
            completed_at,
        }
    }
}

// ===========================================================================
// Phase 1 test accounts — matricule -> email mapping (TEST-ONLY)
// ===========================================================================
//
// The live app signs in by matricule + password against production
// accounts. Phase 1 runs against the isolated TEST Firebase project
// `benteler-rust-spike` only, whose three test accounts are:
//   admin@test.local / Test123456  (matricule 001, role Admin)
//   manager@test.local / Test123456 (matricule 002, role Manager)
//   tech@test.local / Test123456    (matricule 003, role Technician)
// The login form takes a matricule and maps it to the test account email
// below. This mapping is TEST-ONLY and must be replaced by the real
// matricule->account resolution (Firestore lookup, as in the live app)
// before any production use. No production accounts exist in this tree.

/// Test-only matricule -> account email mapping. Leading zeros preserved:
/// matricules are strings, never numbers ("001" != "1").
pub fn test_email_for_matricule(matricule: &str) -> Option<&'static str> {
    match matricule.trim() {
        "001" => Some("admin@test.local"),
        "002" => Some("manager@test.local"),
        "003" => Some("tech@test.local"),
        _ => None,
    }
}

/// Normalise a matricule as typed: trim whitespace, keep leading zeros.
pub fn normalize_matricule(input: &str) -> String {
    input.trim().to_string()
}

// ===========================================================================
// Language + EN/FR strings
// ===========================================================================

/// App languages. EN/FR only — NO Arabic in the app (live-app rule).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Lang {
    En,
    Fr,
}

impl Lang {
    pub fn from_code(code: &str) -> Self {
        match code {
            "fr" => Lang::Fr,
            _ => Lang::En,
        }
    }

    pub fn code(&self) -> &'static str {
        match self {
            Lang::En => "en",
            Lang::Fr => "fr",
        }
    }

    /// localStorage key — same as the live app ("benteler_lang").
    pub const STORAGE_KEY: &'static str = "benteler_lang";
}

/// One UI string in both languages. Wording copies the live app's EN/FR
/// strings (~/workspace/benteler-github/js/auth-sync.js) where they exist;
/// strings new in Phase 1 are marked `// NEW` and written in both languages.
pub struct Str {
    pub key: &'static str,
    pub en: &'static str,
    pub fr: &'static str,
}

/// All UI strings of the Phase 1 shell. `strings_for` / `get` look them up;
/// the i18n coverage test asserts every EN key has an FR key (and vice
/// versa) so a new string can never ship half-translated.
pub const STRINGS: &[Str] = &[
    // --- header / nav (live wording) ---
    Str { key: "header.subtitle", en: "Quality Audit", fr: "Audit Qualité" },
    // 2026 overhaul: Kenitra Smart Plant is the primary brand in the
    // authenticated header; the BENTELER triangle is the endorser mark.
    Str { key: "header.brand", en: "Kenitra Smart Plant", fr: "Kenitra Smart Plant" },
    Str { key: "nav.home", en: "Home", fr: "Accueil" }, // NEW
    Str { key: "nav.account", en: "Account", fr: "Compte" }, // NEW
    Str { key: "nav.save", en: "Save", fr: "Enregistrer" },
    Str { key: "nav.history", en: "History", fr: "Historique" },
    Str { key: "nav.report", en: "Report", fr: "Rapport" },
    Str { key: "nav.menu", en: "Menu", fr: "Menu" },
    // --- modules (live wording) ---
    Str { key: "modules.audit", en: "Audit", fr: "Audit" },
    // Fix #4: tile is "Macro Lab" in both languages, as in the live app
    // (auth-sync.js: perm.macro / switch.macroTech = "Macro Lab" EN and FR).
    Str { key: "modules.macro", en: "Macro Lab", fr: "Macro Lab" },
    Str { key: "modules.dashboard", en: "Dashboard", fr: "Tableau de bord" },
    Str { key: "modules.history", en: "History", fr: "Historique" }, // NEW (live uses nav.history)
    Str { key: "menu.admin", en: "Admin Panel", fr: "Panneau Admin" },
    // --- module subtitles (2026 overhaul, honest one-liners) ---
    Str { key: "modules.auditSub", en: "OP 200, inline 3D & containment", fr: "OP 200, 3D en ligne et confinement" },
    Str { key: "modules.dashboardSub", en: "SPC, Cp/Cpk & KPIs", fr: "SPC, Cp/Cpk et KPI" },
    Str { key: "modules.macroSub", en: "Weld macrocut checks", fr: "Contrôles de macrographie des soudures" },
    Str { key: "modules.historySub", en: "Past audits & exports", fr: "Audits passés et exports" },
    Str { key: "modules.adminSub", en: "Users, roles & config", fr: "Utilisateurs, rôles et config" },
    // --- menu / switch view (live wording) ---
    Str { key: "menu.title", en: "Menu & Tools", fr: "Menu et outils" },
    Str { key: "menu.switch", en: "Switch View", fr: "Changer de vue" },
    Str { key: "menu.language", en: "Language", fr: "Langue" },
    Str { key: "menu.switchToAudit", en: "Switch to Audit", fr: "Basculer vers Audit" },
    Str { key: "menu.switchToMacro", en: "Switch to Macro Lab", fr: "Basculer vers Macro Lab" },
    // --- auth (live wording) ---
    // 2026 overhaul: sentence case everywhere — "Sign in", not "SIGN IN".
    Str { key: "auth.signin", en: "Sign in", fr: "Se connecter" },
    Str { key: "auth.kicker", en: "Daily Quality Audit", fr: "Audit qualité quotidien" },
    Str { key: "auth.matricule", en: "Matricule / Employee ID", fr: "Matricule / ID employé" },
    // v0.2.0-preview: segmented Matricule | Email toggle (replaces the
    // competing full-width "Use email instead" button). The matricule
    // placeholder must NEVER leak a real test matricule ("001").
    Str { key: "auth.segmentMatricule", en: "Matricule", fr: "Matricule" },
    Str { key: "auth.segmentEmail", en: "Email", fr: "E-mail" },
    Str { key: "auth.matriculePlaceholder", en: "e.g. 1042", fr: "p. ex. 1042" },
    Str { key: "auth.password", en: "Password", fr: "Mot de passe" },
    Str { key: "auth.forgot", en: "Forgot password?", fr: "Mot de passe oublié ?" },
    Str { key: "auth.forgotInfo", en: "Contact your plant admin to reset your password.", fr: "Contactez l'administrateur de votre usine pour réinitialiser votre mot de passe." },
    Str { key: "auth.showPassword", en: "Show password", fr: "Afficher le mot de passe" },
    Str { key: "auth.hidePassword", en: "Hide password", fr: "Masquer le mot de passe" },
    Str { key: "auth.errMatricule", en: "Please enter a valid Matricule / Employee ID.", fr: "Veuillez saisir un matricule / ID employé valide." },
    Str { key: "auth.errBadCreds", en: "Incorrect Matricule or Password.", fr: "Matricule ou mot de passe incorrect." },
    Str { key: "auth.useEmail", en: "Use email instead", fr: "Utiliser l'e-mail" }, // NEW
    Str { key: "auth.useMatricule", en: "Use matricule instead", fr: "Utiliser le matricule" }, // NEW
    Str { key: "auth.email", en: "Email", fr: "E-mail" }, // NEW
    // NOTE (fix #3): the old "auth.testOnly" string ("Test accounts only —
    // matricules 001 / 002 / 003.") was deleted on purpose — the login
    // screen must not advertise the test accounts. The matricule->email
    // mapping itself stays in test_email_for_matricule() above.
    Str { key: "auth.signingIn", en: "Signing in…", fr: "Connexion…" }, // NEW
    // --- my account (live wording) ---
    Str { key: "account.title", en: "My Account", fr: "Mon compte" },
    // v0.2.0-preview: "Matricule 001" — NO colon, .mono in the UI.
    Str { key: "account.matriculeLine", en: "Matricule {n}", fr: "Matricule {n}" },
    // v0.2.0-preview: sentence case — "Sign out", not "Sign Out".
    Str { key: "account.signOut", en: "Sign out", fr: "Se déconnecter" },
    // v0.2.0-preview: Appearance (System / Light / Dark) + gated
    // Developer tools disclosure (Environment + Diagnostics).
    Str { key: "account.appearance", en: "Appearance", fr: "Apparence" },
    Str { key: "account.themeSystem", en: "System", fr: "Système" },
    Str { key: "account.themeLight", en: "Light", fr: "Clair" },
    Str { key: "account.themeDark", en: "Dark", fr: "Sombre" },
    Str { key: "account.devTools", en: "Developer tools", fr: "Outils de développement" },
    Str { key: "account.switchView", en: "Switch view", fr: "Changer de vue" },
    Str { key: "account.online", en: "Online", fr: "En ligne" }, // NEW
    Str { key: "account.version", en: "Version", fr: "Version" }, // NEW
    Str { key: "account.environment", en: "Environment", fr: "Environnement" }, // NEW (corporate pivot: REAL MODE row in My Account)
    Str { key: "account.environmentShort", en: "Test · rust-spike", fr: "Test · rust-spike" }, // NEW (2026 overhaul: single-line Environment pill)
    Str { key: "account.diagnostics", en: "Diagnostics", fr: "Diagnostic" }, // NEW (2026 overhaul: export sample lives here)
    Str { key: "account.exportSample", en: "Export sample", fr: "Exporter un exemple" }, // NEW
    Str { key: "account.role", en: "Role", fr: "Rôle" }, // NEW
    // --- home / placeholders (NEW) ---
    Str { key: "home.title", en: "Modules", fr: "Modules" },
    // 2026 overhaul: sentence case — "Welcome back, {name}", not "WELCOME, …!".
    Str { key: "home.welcome", en: "Welcome back, {name}", fr: "Bon retour, {name}" },
    Str { key: "home.kicker", en: "Kenitra Plant", fr: "Kenitra Plant" },
    // v0.2.0-preview: the "--" shift strip is replaced by a Primary
    // Action Card (real local draft status, real Start/Resume trigger).
    // Zero fake KPI numbers — the card shows the current shift + what
    // the local draft actually holds.
    Str { key: "home.modulesPreview", en: "Phase 2 preview", fr: "Aperçu Phase 2" },
    Str { key: "home.comingPhase2", en: "Coming in Phase 2", fr: "Disponible dans la Phase 2" },
    Str { key: "home.synced", en: "Synced", fr: "Synchronisé" },
    Str { key: "home.offline", en: "Offline", fr: "Hors ligne" },
    Str { key: "home.localCount", en: "{n} local", fr: "{n} local" },
    Str { key: "home.actionReady", en: "Ready for shift audit", fr: "Prêt pour l'audit de poste" },
    Str { key: "home.actionDraft", en: "{n} checks recorded in local draft", fr: "{n} contrôles enregistrés dans le brouillon local" },
    Str { key: "home.startAudit", en: "Start Audit", fr: "Démarrer l'audit" },
    Str { key: "home.resumeAudit", en: "Resume Audit", fr: "Reprendre l'audit" },
    Str { key: "home.operations", en: "Operations", fr: "Opérations" },
    Str { key: "home.administration", en: "Administration", fr: "Administration" },
    // v0.2.0-preview: Audit workbench (local draft only) + History.
    Str { key: "audit.localDraft", en: "Local draft · Firestore sync in Phase 2", fr: "Brouillon local · synchro Firestore en Phase 2" },
    Str { key: "audit.station", en: "Station", fr: "Poste" },
    Str { key: "audit.part", en: "Part", fr: "Pièce" },
    Str { key: "audit.note", en: "Note", fr: "Note" },
    Str { key: "audit.notePlaceholder", en: "Add a note…", fr: "Ajouter une note…" },
    Str { key: "audit.qty", en: "Qty", fr: "Qté" },
    Str { key: "audit.resetDraft", en: "Reset draft", fr: "Réinitialiser le brouillon" },
    Str { key: "audit.complete", en: "Complete check", fr: "Terminer le contrôle" },
    Str { key: "audit.savedLocally", en: "Saved locally", fr: "Enregistré localement" },
    Str { key: "audit.completeToast", en: "Check completed and saved locally", fr: "Contrôle terminé et enregistré localement" },
    Str { key: "audit.ok", en: "OK", fr: "OK" },
    Str { key: "audit.rework", en: "Rework", fr: "Retouche" },
    Str { key: "audit.ng", en: "NG", fr: "NG" },
    Str { key: "history.empty", en: "No local checks yet — complete an audit to see it here.", fr: "Aucun contrôle local pour l'instant — terminez un audit pour le voir ici." },
    Str { key: "history.localTag", en: "Local preview", fr: "Aperçu local" },
    Str { key: "empty.dashboard", en: "Live SPC charts arrive in Phase 2.", fr: "Les graphiques SPC en direct arrivent en Phase 2." },
    Str { key: "empty.macro", en: "Macrocut entry arrives in Phase 2.", fr: "La saisie de macrographie arrive en Phase 2." },
    Str { key: "empty.admin", en: "User and role management arrives in Phase 2.", fr: "La gestion des utilisateurs et des rôles arrive en Phase 2." },
    Str { key: "common.back", en: "Back", fr: "Retour" },
    // NOTE (2026 overhaul): the old "home.phase2" micro-pill string was
    // deleted — the repeated Phase 2 badge on every module card is gone;
    // the section header carries one quiet "Phase 2 preview" note instead.
    Str { key: "home.open", en: "Open", fr: "Ouvrir" },
    Str { key: "home.back", en: "Back to modules", fr: "Retour aux modules" },
    Str { key: "home.exportSample", en: "Export (sample)", fr: "Export (exemple)" },
    Str { key: "home.exportSampleDesc", en: "Loads the export module on demand and generates a sample Daily Audit PDF + XLSX.", fr: "Charge le module d'export à la demande et génère un exemple de PDF + XLSX d'audit quotidien." },
    Str { key: "home.exportLoad", en: "Generate sample export", fr: "Générer l'export d'exemple" },
    Str { key: "home.exportLoading", en: "Loading export module…", fr: "Chargement du module d'export…" },
    Str { key: "home.exportDone", en: "Sample PDF + XLSX downloaded.", fr: "Exemple PDF + XLSX téléchargé." },
    Str { key: "home.exportFail", en: "Export failed — check your connection and try again.", fr: "Échec de l'export — vérifiez votre connexion et réessayez." },
    // --- common (live wording) ---
    Str { key: "common.close", en: "Close", fr: "Fermer" },
    Str { key: "common.cancel", en: "Cancel", fr: "Annuler" },
    Str { key: "common.save", en: "Save", fr: "Enregistrer" },
    Str { key: "common.pleaseWait", en: "Please wait...", fr: "Veuillez patienter…" },
    Str { key: "common.noData", en: "No data", fr: "Aucune donnée" },
    // --- footer / misc (NEW) ---
    // 2026 overhaul: Kenitra Smart Plant is the primary brand in the footer.
    Str { key: "footer.version", en: "Kenitra Smart Plant · v{version}", fr: "Kenitra Smart Plant · v{version}" },
    Str { key: "app.loading", en: "Loading…", fr: "Chargement…" },
    Str { key: "app.restoring", en: "Restoring your session…", fr: "Restauration de votre session…" },
];

/// Look up a string by key for a language. Unknown key -> a fixed
/// "(missing string)" sentinel (visible in the UI so a missing string is
/// caught, never silent, and never leaks the caller's input).
pub fn t(lang: Lang, key: &str) -> &'static str {
    for s in STRINGS {
        if s.key == key {
            return match lang {
                Lang::En => s.en,
                Lang::Fr => s.fr,
            };
        }
    }
    "(missing string)"
}

/// Format a string with `{name}` / `{n}` / `{version}` placeholders.
pub fn tf(lang: Lang, key: &str, name: &str, value: &str) -> String {
    t(lang, key)
        .replace("{name}", name)
        .replace("{n}", value)
        .replace("{version}", value)
}

/// Avatar initials from a display name (fix #7): first letter of the
/// first two words, upper-cased. "Test Admin" -> "TA", "Test Manager" ->
/// "TM", "Test Tech" -> "TT". A single word gives one initial, an empty
/// name gives "?". Previously the UI used only the first character, so
/// all three test users showed a plain "T".
pub fn avatar_initials(name: &str) -> String {
    let mut initials = String::new();
    for word in name.split_whitespace().take(2) {
        if let Some(ch) = word.chars().next() {
            initials.extend(ch.to_uppercase());
        }
    }
    if initials.is_empty() {
        "?".to_string()
    } else {
        initials
    }
}

/// Whether the debug Log panel may be shown (fix #2): only when the URL
/// query string carries `debug=1` (e.g. `?debug=1`). Default is off, so
/// normal users never see the diagnostic log. `query` is the raw
/// `window.location.search` value, with or without the leading `?`.
pub fn debug_mode_enabled(query: &str) -> bool {
    query
        .trim_start_matches('?')
        .split('&')
        .any(|pair| pair == "debug=1")
}

// ===========================================================================
// Unit tests
// ===========================================================================

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn gating_admin_sees_all_five() {
        assert_eq!(
            modules_for_role(Role::Admin),
            &[
                Module::Audit,
                Module::Dashboard,
                Module::MacroLab,
                Module::History,
                Module::AdminPanel,
            ]
        );
        assert!(can_see(Role::Admin, Module::AdminPanel));
        assert!(can_see(Role::Admin, Module::Dashboard));
        assert!(show_switch_view(Role::Admin));
    }

    #[test]
    fn gating_manager_no_admin_panel() {
        assert_eq!(
            modules_for_role(Role::Manager),
            &[
                Module::Audit,
                Module::Dashboard,
                Module::MacroLab,
                Module::History,
            ]
        );
        assert!(!can_see(Role::Manager, Module::AdminPanel));
        assert!(can_see(Role::Manager, Module::Dashboard));
        assert!(show_switch_view(Role::Manager));
    }

    #[test]
    fn gating_technician_no_dashboard_no_admin_panel() {
        assert_eq!(
            modules_for_role(Role::Technician),
            &[Module::Audit, Module::MacroLab, Module::History]
        );
        assert!(!can_see(Role::Technician, Module::Dashboard));
        assert!(!can_see(Role::Technician, Module::AdminPanel));
        assert!(can_see(Role::Technician, Module::Audit));
        assert!(can_see(Role::Technician, Module::MacroLab));
        assert!(can_see(Role::Technician, Module::History));
        assert!(show_switch_view(Role::Technician));
    }

    #[test]
    fn gating_every_role_has_at_least_two_modules() {
        // Switch View shows for every role in Phase 1 (all have >= 2).
        for role in [Role::Admin, Role::Manager, Role::Technician] {
            assert!(modules_for_role(role).len() >= 2);
            assert!(show_switch_view(role));
        }
    }

    #[test]
    fn gating_unknown_role_string_is_none() {
        assert_eq!(Role::from_str("admin"), None); // case-sensitive, like Firestore
        assert_eq!(Role::from_str(""), None);
        assert_eq!(Role::from_str("SuperAdmin"), None);
        assert_eq!(Role::from_str("Admin"), Some(Role::Admin));
        assert_eq!(Role::from_str("Manager"), Some(Role::Manager));
        assert_eq!(Role::from_str("Technician"), Some(Role::Technician));
    }

    #[test]
    fn gating_module_dom_ids_unique() {
        let ids: HashSet<&str> = [
            Module::Audit,
            Module::Dashboard,
            Module::MacroLab,
            Module::History,
            Module::AdminPanel,
        ]
        .iter()
        .map(|m| m.dom_id())
        .collect();
        assert_eq!(ids.len(), 5);
    }

    #[test]
    fn matricule_mapping_test_only() {
        assert_eq!(test_email_for_matricule("001"), Some("admin@test.local"));
        assert_eq!(test_email_for_matricule("002"), Some("manager@test.local"));
        assert_eq!(test_email_for_matricule("003"), Some("tech@test.local"));
        // Leading zeros preserved: "1" is NOT "001".
        assert_eq!(test_email_for_matricule("1"), None);
        assert_eq!(test_email_for_matricule("01"), None);
        assert_eq!(test_email_for_matricule("076"), None); // Adam's live matricule: NOT a test account
        assert_eq!(test_email_for_matricule(""), None);
        assert_eq!(test_email_for_matricule(" 003 "), Some("tech@test.local")); // trimmed
        assert_eq!(normalize_matricule(" 003 "), "003");
    }

    #[test]
    fn i18n_every_en_key_has_fr_key() {
        // Every key in STRINGS carries both languages by construction;
        // this test guards the table itself: no duplicate keys, no empty
        // translations, and both sides present for every key.
        let mut keys = HashSet::new();
        for s in STRINGS {
            assert!(keys.insert(s.key), "duplicate i18n key: {}", s.key);
            assert!(!s.en.is_empty(), "empty EN for {}", s.key);
            assert!(!s.fr.is_empty(), "empty FR for {}", s.key);
            // NOTE: some keys are legitimately identical in EN/FR
            // ("Audit", "Macro", "Menu" — same word in both languages,
            // as in the live app), so no EN != FR assertion here.
        }
        // Keys the shell actually uses must exist.
        for key in [
            "header.subtitle",
            "modules.audit",
            "modules.macro",
            "modules.dashboard",
            "modules.history",
            "menu.admin",
            "menu.switch",
            "menu.language",
            "auth.signin",
            "auth.matricule",
            "auth.password",
            "account.title",
            "account.signOut",
            "home.comingPhase2",
            "common.close",
        ] {
            assert!(keys.contains(key), "missing i18n key: {key}");
            assert_ne!(t(Lang::En, key), "(missing string)");
            assert_ne!(t(Lang::Fr, key), "(missing string)");
        }
    }

    #[test]
    fn i18n_fr_differs_where_live_differs() {
        // Spot-checks against the live app's FR wording (auth-sync.js).
        assert_eq!(t(Lang::Fr, "auth.signin"), "Se connecter");
        assert_eq!(t(Lang::Fr, "account.title"), "Mon compte");
        assert_eq!(t(Lang::Fr, "menu.switch"), "Changer de vue");
        assert_eq!(t(Lang::Fr, "modules.dashboard"), "Tableau de bord");
        assert_eq!(t(Lang::Fr, "auth.errBadCreds"), "Matricule ou mot de passe incorrect.");
        assert_eq!(t(Lang::En, "auth.errBadCreds"), "Incorrect Matricule or Password.");
    }

    #[test]
    fn i18n_lang_codes() {
        assert_eq!(Lang::from_code("fr"), Lang::Fr);
        assert_eq!(Lang::from_code("en"), Lang::En);
        assert_eq!(Lang::from_code("ar"), Lang::En); // no Arabic in the app
        assert_eq!(Lang::from_code(""), Lang::En);
        assert_eq!(Lang::En.code(), "en");
        assert_eq!(Lang::Fr.code(), "fr");
        assert_eq!(Lang::STORAGE_KEY, "benteler_lang");
    }

    #[test]
    fn macro_lab_label_both_languages() {
        // Fix #4: the tile is "Macro Lab" in EN and in FR, as in the live
        // app (auth-sync.js perm.macro / switch.macroTech).
        assert_eq!(t(Lang::En, "modules.macro"), "Macro Lab");
        assert_eq!(t(Lang::Fr, "modules.macro"), "Macro Lab");
        assert_eq!(
            t(Lang::En, Module::MacroLab.name_key()),
            "Macro Lab"
        );
        assert_eq!(t(Lang::En, "menu.switchToMacro"), "Switch to Macro Lab");
        assert_eq!(t(Lang::Fr, "menu.switchToMacro"), "Basculer vers Macro Lab");
    }

    #[test]
    fn no_test_account_advertising_string() {
        // Fix #3: no UI string may advertise the test accounts / matricules.
        for s in STRINGS {
            assert_ne!(s.key, "auth.testOnly");
            assert!(
                !s.en.contains("Test accounts only") && !s.fr.contains("Comptes de test"),
                "test-account advertising still present in {}",
                s.key
            );
            assert!(
                !s.en.contains("001 / 002 / 003") && !s.fr.contains("001 / 002 / 003"),
                "test matricules advertised in {}",
                s.key
            );
        }
    }

    #[test]
    fn avatar_initials_two_letters() {
        // Fix #7: proper initials, not a single "T" for every test user.
        assert_eq!(avatar_initials("Test Admin"), "TA");
        assert_eq!(avatar_initials("Test Manager"), "TM");
        assert_eq!(avatar_initials("Test Tech"), "TT");
        assert_eq!(avatar_initials("Adam"), "A");
        assert_eq!(avatar_initials(""), "?");
        assert_eq!(avatar_initials("  "), "?");
        assert_eq!(avatar_initials("omar boukhacha"), "OB");
        assert_eq!(avatar_initials("Jean-Luc Picard"), "JP");
    }

    #[test]
    fn debug_mode_only_with_debug_1() {
        // Fix #2: the Log panel is off by default, on only with ?debug=1.
        assert!(debug_mode_enabled("?debug=1"));
        assert!(debug_mode_enabled("debug=1"));
        assert!(debug_mode_enabled("?foo=2&debug=1"));
        assert!(!debug_mode_enabled(""));
        assert!(!debug_mode_enabled("?"));
        assert!(!debug_mode_enabled("?debug=0"));
        assert!(!debug_mode_enabled("?debug=true"));
        assert!(!debug_mode_enabled("?debug=12"));
    }

    #[test]
    fn version_is_stamped() {
        assert_eq!(APP_VERSION, "0.2.0-preview");
    }

    #[test]
    fn overhaul_sentence_case_no_shouting_titles() {
        // 2026 overhaul: sentence case everywhere — no ALL-CAPS titles.
        assert_eq!(t(Lang::En, "auth.signin"), "Sign in");
        assert_eq!(t(Lang::En, "auth.forgot"), "Forgot password?");
        assert_eq!(t(Lang::En, "home.welcome"), "Welcome back, {name}");
        assert_eq!(t(Lang::Fr, "home.welcome"), "Bon retour, {name}");
        assert_eq!(t(Lang::En, "header.brand"), "Kenitra Smart Plant");
        assert_eq!(t(Lang::En, "footer.version"), "Kenitra Smart Plant · v{version}");
        assert_eq!(tf(Lang::En, "footer.version", "", "0.2.0-preview"), "Kenitra Smart Plant · v0.2.0-preview");
        for s in STRINGS {
            assert!(
                !s.en.chars().any(|c| c.is_uppercase())
                    || s.en != s.en.to_uppercase()
                    || s.en.len() <= 3,
                "shouting ALL-CAPS string: {} = {:?}",
                s.key,
                s.en
            );
        }
    }

    #[test]
    fn overhaul_deleted_filler_and_phase2_pills() {
        // 2026 overhaul: the session-hint filler sentence is deleted, and
        // the repeated "Phase 2" micro-pill string is gone (one quiet
        // "Phase 2 preview" note in the section header replaces it).
        let keys: HashSet<&str> = STRINGS.iter().map(|s| s.key).collect();
        assert!(!keys.contains("auth.sessionHint"), "session-hint filler still present");
        assert!(!keys.contains("home.phase2"), "Phase 2 pill string still present");
        assert!(keys.contains("home.modulesPreview"));
        assert_eq!(t(Lang::En, "home.modulesPreview"), "Phase 2 preview");
        assert_eq!(t(Lang::Fr, "home.modulesPreview"), "Aperçu Phase 2");
    }

    #[test]
    fn overhaul_module_subtitles_both_languages() {
        // Every module has an honest one-line subtitle in EN and FR.
        for m in [
            Module::Audit,
            Module::Dashboard,
            Module::MacroLab,
            Module::History,
            Module::AdminPanel,
        ] {
            let key = m.subtitle_key();
            let en = t(Lang::En, key);
            let fr = t(Lang::Fr, key);
            assert_ne!(en, "(missing string)", "missing EN subtitle for {key}");
            assert_ne!(fr, "(missing string)", "missing FR subtitle for {key}");
            assert!(!en.is_empty() && !fr.is_empty(), "empty subtitle for {key}");
        }
        assert_eq!(t(Lang::En, "modules.auditSub"), "OP 200, inline 3D & containment");
        assert_eq!(t(Lang::En, "modules.macroSub"), "Weld macrocut checks");
        assert_eq!(t(Lang::Fr, "modules.macroSub"), "Contrôles de macrographie des soudures");
        // Macro Lab label itself is untouched by the overhaul.
        assert_eq!(t(Lang::En, "modules.macro"), "Macro Lab");
        assert_eq!(t(Lang::Fr, "modules.macro"), "Macro Lab");
    }

    #[test]
    fn overhaul_shift_strip_and_forgot_hint_copy() {
        // v0.2.0-preview: the "--" shift strip is gone — the Primary
        // Action Card replaces it (real draft status, real trigger).
        // The old shift-strip keys must be gone, not just unused.
        let keys: HashSet<&str> = STRINGS.iter().map(|s| s.key).collect();
        assert!(!keys.contains("home.shiftAudits"), "shift strip key still present");
        assert!(!keys.contains("home.shiftOkRate"), "shift strip key still present");
        assert!(!keys.contains("home.shiftOpenNg"), "shift strip key still present");
        assert!(!keys.contains("home.shiftAwaiting"), "shift strip key still present");
        assert!(!keys.contains("auth.signinSubtitle"), "login filler subtitle still present");
        assert_eq!(t(Lang::En, "home.actionReady"), "Ready for shift audit");
        assert_eq!(t(Lang::En, "home.startAudit"), "Start Audit");
        assert_eq!(t(Lang::En, "home.resumeAudit"), "Resume Audit");
        assert_eq!(t(Lang::Fr, "home.resumeAudit"), "Reprendre l'audit");
        assert_eq!(
            t(Lang::En, "auth.forgotInfo"),
            "Contact your plant admin to reset your password."
        );
        assert_eq!(t(Lang::En, "auth.showPassword"), "Show password");
        assert_eq!(t(Lang::En, "auth.hidePassword"), "Hide password");
        // Environment pill: single line, no newline, short "Test · rust-spike".
        let pill = t(Lang::En, "account.environmentShort");
        assert_eq!(pill, "Test · rust-spike");
        assert!(!pill.contains('\n'));
        assert_eq!(t(Lang::En, "account.diagnostics"), "Diagnostics");
        assert_eq!(t(Lang::En, "account.exportSample"), "Export sample");
        // Matricule line: NO colon ("Matricule 001"), Sign out sentence case.
        assert_eq!(tf(Lang::En, "account.matriculeLine", "", "001"), "Matricule 001");
        assert_eq!(t(Lang::En, "account.signOut"), "Sign out");
        assert_eq!(t(Lang::Fr, "account.signOut"), "Se déconnecter");
        // Segmented login toggle + placeholder must not leak "001".
        assert_eq!(t(Lang::En, "auth.matriculePlaceholder"), "e.g. 1042");
        assert!(!t(Lang::En, "auth.matriculePlaceholder").contains("001"));
    }

    #[test]
    fn shift_boundaries() {
        // Shift 1 · 06:00–14:00, Shift 2 · 14:00–22:00, Shift 3 · 22:00–06:00.
        assert_eq!(current_shift(0), Shift::Shift3);
        assert_eq!(current_shift(5), Shift::Shift3);
        assert_eq!(current_shift(6), Shift::Shift1);
        assert_eq!(current_shift(13), Shift::Shift1);
        assert_eq!(current_shift(14), Shift::Shift2);
        assert_eq!(current_shift(21), Shift::Shift2);
        assert_eq!(current_shift(22), Shift::Shift3);
        assert_eq!(current_shift(23), Shift::Shift3);
        assert_eq!(Shift::Shift1.number(), 1);
        assert_eq!(Shift::Shift2.number(), 2);
        assert_eq!(Shift::Shift3.number(), 3);
        assert_eq!(Shift::Shift1.label(), "Shift 1");
        assert_eq!(Shift::Shift1.window(), "06:00–14:00");
        assert_eq!(Shift::Shift2.window(), "14:00–22:00");
        assert_eq!(Shift::Shift3.window(), "22:00–06:00");
        assert_eq!(Shift::from_hour(255), Shift::Shift3); // out of range -> night, no panic
    }

    #[test]
    fn bottom_nav_tabs_per_role_and_view() {
        // Audit view: Admin/Manager get Dashboard, Technician gets Macro Lab.
        assert_eq!(
            bottom_nav_tabs(Role::Admin, ViewMode::Audit),
            &[Module::Audit, Module::Dashboard, Module::History]
        );
        assert_eq!(
            bottom_nav_tabs(Role::Manager, ViewMode::Audit),
            &[Module::Audit, Module::Dashboard, Module::History]
        );
        assert_eq!(
            bottom_nav_tabs(Role::Technician, ViewMode::Audit),
            &[Module::Audit, Module::MacroLab, Module::History]
        );
        // Macro view: Macro Lab first, for every role.
        for role in [Role::Admin, Role::Manager, Role::Technician] {
            assert_eq!(
                bottom_nav_tabs(role, ViewMode::Macro),
                &[Module::MacroLab, Module::History, Module::Audit]
            );
        }
        // Every tab is a module the role can actually see; Admin Panel is
        // never a tab.
        for role in [Role::Admin, Role::Manager, Role::Technician] {
            for view in [ViewMode::Audit, ViewMode::Macro] {
                let tabs = bottom_nav_tabs(role, view);
                assert_eq!(tabs.len(), 3);
                for m in tabs {
                    assert!(can_see(role, *m), "{role:?} cannot see tab {m:?}");
                    assert_ne!(*m, Module::AdminPanel, "Admin Panel must never be a tab");
                }
            }
        }
    }

    #[test]
    fn theme_resolution_and_codes() {
        assert_eq!(Theme::from_code("light"), Theme::Light);
        assert_eq!(Theme::from_code("dark"), Theme::Dark);
        assert_eq!(Theme::from_code("system"), Theme::System);
        assert_eq!(Theme::from_code(""), Theme::System);
        assert_eq!(Theme::from_code("bogus"), Theme::System);
        assert_eq!(Theme::Light.code(), "light");
        assert_eq!(Theme::Dark.code(), "dark");
        assert_eq!(Theme::System.code(), "system");
        assert_eq!(Theme::STORAGE_KEY, "ksp_theme");
        assert!(Theme::Dark.is_dark(false));
        assert!(!Theme::Light.is_dark(true));
        assert!(Theme::System.is_dark(true));
        assert!(!Theme::System.is_dark(false));
    }

    #[test]
    fn audit_draft_summary_and_station_switch() {
        // Every station has exactly 4 default checks.
        for station in Station::all() {
            assert_eq!(default_checks(station).len(), 4);
            let d = AuditDraft::fresh(station, PartRef::Flca);
            assert_eq!(d.checks.len(), 4);
            assert_eq!(d.summary(), DraftSummary { ok: 0, rework: 0, ng: 0, done: 0, total: 4, pct: 0 });
            assert!(!d.is_complete());
        }
        let mut d = AuditDraft::fresh(Station::Op200, PartRef::Flca);
        d.set_status("weld-seam", CheckStatus::Ok);
        d.set_status("dimensions", CheckStatus::Rework);
        d.set_status("surface", CheckStatus::Ng);
        let s = d.summary();
        assert_eq!((s.ok, s.rework, s.ng, s.done, s.total, s.pct), (1, 1, 1, 3, 4, 75));
        assert!(!d.is_complete());
        d.set_status("marking", CheckStatus::Ok);
        assert!(d.is_complete());
        assert_eq!(d.summary().pct, 100);
        // Unknown check id is ignored, never panics.
        d.set_status("no-such-check", CheckStatus::Ok);
        d.set_note("no-such-check", "x".to_string());
        d.set_qty("no-such-check", 5);
        assert_eq!(d.summary().done, 4);
        // Note + qty on a real check; qty clamps to 1..=99.
        d.set_note("surface", "Scratch LH".to_string());
        d.set_qty("surface", 0);
        assert_eq!(d.checks.iter().find(|c| c.check_id == "surface").unwrap().qty, 1);
        d.set_qty("surface", 500);
        assert_eq!(d.checks.iter().find(|c| c.check_id == "surface").unwrap().qty, 99);
        // Switching station rebuilds the check list; part is kept.
        d.set_station(Station::Macrocut);
        assert_eq!(d.station, Station::Macrocut);
        assert_eq!(d.part_ref, PartRef::Flca);
        assert_eq!(d.checks.len(), 4);
        assert_eq!(d.summary().done, 0);
        assert!(d.checks.iter().any(|c| c.check_id == "macro-etch"));
        // Completed entry carries the summary.
        let mut d2 = AuditDraft::fresh(Station::Gp12, PartRef::Rtb);
        d2.set_status("containment", CheckStatus::Ok);
        d2.set_status("dimensions", CheckStatus::Ok);
        d2.set_status("surface", CheckStatus::Ng);
        d2.set_status("marking", CheckStatus::Rework);
        let done = CompletedCheck::from_draft("c1".to_string(), &d2, "2026-12-27T10:00:00Z".to_string());
        assert_eq!((done.ok, done.rework, done.ng, done.total), (2, 1, 1, 4));
        assert_eq!(done.station, Station::Gp12);
        assert_eq!(done.part_ref, PartRef::Rtb);
        // Check labels are bilingual and fall back to the id.
        assert_eq!(check_label("weld-seam", Station::Op200, Lang::En), "Weld seam");
        assert_eq!(check_label("weld-seam", Station::Op200, Lang::Fr), "Cordon de soudure");
        assert_eq!(check_label("macro-etch", Station::Macrocut, Lang::Fr), "Attaque macro");
        assert_eq!(check_label("bogus", Station::Op200, Lang::En), "bogus");
        // Station / part labels.
        assert_eq!(Station::Op200.label(), "OP 200");
        assert_eq!(Station::Macrocut.label(), "Macrocut");
        assert_eq!(PartRef::FrontBumper.label(), "Front Bumper");
        assert_eq!(CheckStatus::Ng.as_str(), "NG");
    }
}
