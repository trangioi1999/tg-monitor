//! Rust AI Monitor: a lightweight desktop widget for AI coding agents.
//!
//! Status: stack validation. See `docs/ARCHITECTURE.md` and `examples/stack_probe.rs`.
//! The application itself is built once the windowing/rendering stack has been
//! validated on real Windows and macOS machines.

fn main() {
    println!(
        "rust-ai-monitor: stack validation phase; run `cargo run --example stack_probe -- native`"
    );
}
