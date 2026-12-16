//! Embeds the Windows application manifest: Common Controls v6 (themed tooltip
//! and menus), per-monitor v2 DPI awareness, UTF-8 code page, long paths.
fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var_os("CARGO_CFG_WINDOWS").is_some() {
        use embed_manifest::{embed_manifest, new_manifest};
        embed_manifest(new_manifest("RustAIMonitor.Widget")).expect("cannot embed the Windows manifest");
    }
}
