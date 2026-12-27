//! Integration tests: role gating end-to-end through the mock backend.
//!
//! Signs in as each of the three Phase 1 test accounts against
//! `Backend::mock` (same code path the real mode uses, minus the network),
//! reads the role from the seeded `users/{uid}` doc, and asserts the UI
//! gating (`benteler-domain`) shows exactly the permitted modules.
//! Run with `cargo test` (native, no browser, no network).

use benteler_domain::{can_see, modules_for_role, show_switch_view, Module, Role};
use benteler_firebase::Backend;

#[test]
fn mock_sign_in_admin_sees_all_five_modules() {
    let backend = Backend::mock();
    let sess =
        futures::executor::block_on(backend.sign_in("admin@test.local", "Test123456")).unwrap();
    assert_eq!(sess.email, "admin@test.local");
    let role = futures::executor::block_on(backend.role_for_uid(&sess.uid)).unwrap();
    assert_eq!(role, "Admin");
    let role = Role::from_str(&role).unwrap();
    assert_eq!(modules_for_role(role).len(), 5);
    assert!(can_see(role, Module::AdminPanel));
    assert!(can_see(role, Module::Dashboard));
    assert!(show_switch_view(role));
}

#[test]
fn mock_sign_in_manager_sees_four_no_admin_panel() {
    let backend = Backend::mock();
    let sess =
        futures::executor::block_on(backend.sign_in("manager@test.local", "Test123456")).unwrap();
    let role = futures::executor::block_on(backend.role_for_uid(&sess.uid)).unwrap();
    assert_eq!(role, "Manager");
    let role = Role::from_str(&role).unwrap();
    assert_eq!(
        modules_for_role(role),
        &[Module::Audit, Module::Dashboard, Module::MacroLab, Module::History]
    );
    assert!(!can_see(role, Module::AdminPanel));
    assert!(can_see(role, Module::Dashboard));
    assert!(show_switch_view(role));
}

#[test]
fn mock_sign_in_technician_sees_three_no_dashboard_no_admin_panel() {
    let backend = Backend::mock();
    let sess =
        futures::executor::block_on(backend.sign_in("tech@test.local", "Test123456")).unwrap();
    let role = futures::executor::block_on(backend.role_for_uid(&sess.uid)).unwrap();
    assert_eq!(role, "Technician");
    let role = Role::from_str(&role).unwrap();
    assert_eq!(
        modules_for_role(role),
        &[Module::Audit, Module::MacroLab, Module::History]
    );
    assert!(!can_see(role, Module::Dashboard));
    assert!(!can_see(role, Module::AdminPanel));
    assert!(can_see(role, Module::Audit));
    assert!(can_see(role, Module::MacroLab));
    assert!(can_see(role, Module::History));
    assert!(show_switch_view(role));
}

#[test]
fn mock_sign_in_wrong_password_denied_for_all_roles() {
    let backend = Backend::mock();
    for email in ["admin@test.local", "manager@test.local", "tech@test.local"] {
        assert!(
            futures::executor::block_on(backend.sign_in(email, "wrong-password")).is_err(),
            "{email} must not sign in with a wrong password"
        );
    }
}

#[test]
fn mock_profile_docs_carry_matricule_and_name() {
    // The My Account sheet shows name + matricule from users/{uid}.
    let backend = Backend::mock();
    for (email, want_matricule) in [
        ("admin@test.local", "001"),
        ("manager@test.local", "002"),
        ("tech@test.local", "003"),
    ] {
        let sess =
            futures::executor::block_on(backend.sign_in(email, "Test123456")).unwrap();
        let doc = futures::executor::block_on(backend.read_doc(&format!("users/{}", sess.uid)))
            .unwrap();
        assert_eq!(doc.get_str("matricule"), Some(want_matricule));
        assert!(doc.get_str("name").is_some_and(|n| !n.is_empty()));
        assert_eq!(
            doc.get_str("role"),
            Some(match want_matricule {
                "001" => "Admin",
                "002" => "Manager",
                _ => "Technician",
            })
        );
    }
}

#[test]
fn unknown_role_string_grants_nothing() {
    // A users/{uid} doc with an unknown role must not default to any
    // module set — the UI shows nothing rather than guessing.
    assert_eq!(Role::from_str("admin"), None);
    assert_eq!(Role::from_str("superuser"), None);
}
