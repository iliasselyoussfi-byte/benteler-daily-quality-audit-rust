//! Pure-Rust core: deterministic IDs, sync queue, conflict rules.
//!
//! No `wasm32`, no `web-sys`, no I/O. Everything here runs under plain
//! `cargo test` on native. The WASM store/sync layers call into this.

pub mod conflict;
pub mod ids;
pub mod queue;
