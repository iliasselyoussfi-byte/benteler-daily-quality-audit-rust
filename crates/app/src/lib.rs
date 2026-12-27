//! benteler-app — Phase 1 shell (Leptos CSR + Trunk).
//!
//! Login (matricule, test accounts only) -> home with role-gated module
//! tiles -> My Account sheet -> sign out. Phase 2 modules (Audit entry,
//! Dashboard, Macro Lab) are PLACEHOLDER cards only ("coming in Phase 2").
//!
//! The UI is wasm-only (`src/app.rs`); on native targets this crate is
//! empty so `cargo check` / `cargo test` on the host still cover the
//! workspace (domain + firebase + offline pure logic).

#[cfg(target_arch = "wasm32")]
pub mod app;
