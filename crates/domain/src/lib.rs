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
    Str { key: "auth.signinSubtitle", en: "Sign in to continue", fr: "Connectez-vous pour continuer" },
    Str { key: "auth.matricule", en: "Matricule / Employee ID", fr: "Matricule / ID employé" },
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
    Str { key: "account.matriculeLine", en: "Matricule: {n}", fr: "Matricule : {n}" },
    Str { key: "account.signOut", en: "Sign Out / Switch Account", fr: "Se déconnecter / Changer de compte" },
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
    // 2026 overhaul: honest shift strip — placeholder "--" values only,
    // never invented KPI numbers. Caption says the feed is not live yet.
    Str { key: "home.shiftAudits", en: "Audits", fr: "Audits" },
    Str { key: "home.shiftOkRate", en: "OK Rate", fr: "Taux OK" },
    Str { key: "home.shiftOpenNg", en: "Open NG", fr: "NG ouvertes" },
    Str { key: "home.shiftAwaiting", en: "Awaiting Phase 2 live feed", fr: "En attente du flux en direct de la Phase 2" },
    Str { key: "home.modulesPreview", en: "Phase 2 preview", fr: "Aperçu Phase 2" },
    Str { key: "home.comingPhase2", en: "Coming in Phase 2", fr: "Disponible dans la Phase 2" },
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
        assert_eq!(APP_VERSION, "0.1.0");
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
        assert_eq!(tf(Lang::En, "footer.version", "", "0.1.0"), "Kenitra Smart Plant · v0.1.0");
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
        // Honest shift strip: labels + awaiting caption, no fake numbers
        // anywhere in the copy (values are "--" in the UI, not strings).
        assert_eq!(t(Lang::En, "home.shiftAudits"), "Audits");
        assert_eq!(t(Lang::En, "home.shiftOkRate"), "OK Rate");
        assert_eq!(t(Lang::En, "home.shiftOpenNg"), "Open NG");
        assert_eq!(t(Lang::En, "home.shiftAwaiting"), "Awaiting Phase 2 live feed");
        assert_eq!(t(Lang::Fr, "home.shiftAwaiting"), "En attente du flux en direct de la Phase 2");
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
    }
}
