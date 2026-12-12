//! Wire protocol for V380 / Macrovideo cameras.
//!
//! Everything in this module is pure (std + crypto) and has no dependency on
//! Tauri, so it can be exercised by unit tests and the headless CLI.

pub mod crypto;
pub mod discovery;
pub mod login;
