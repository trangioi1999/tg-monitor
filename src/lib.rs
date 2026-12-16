//! Rust AI Monitor: a lightweight native desktop widget for AI coding agents.
//!
//! The shared modules (`core`, `monitor`, `providers`, `storage`, `ui`, `app`) use no
//! OS APIs. Everything OS-specific lives in `platform`, chosen at compile time.

pub mod app;
pub mod core;
pub mod monitor;
pub mod platform;
pub mod providers;
pub mod storage;
pub mod ui;
