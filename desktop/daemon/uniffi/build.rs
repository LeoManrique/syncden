//! Link the Android library for 16 KB memory pages.
//!
//! Android 15+ devices may run with 16 KB pages and refuse to load a library
//! whose segments are aligned for 4 KB. The NDK's own build systems pass these
//! flags by default; a cargo build does not go through them, so it passes them
//! itself.

fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("android") {
        println!("cargo::rustc-link-arg-cdylib=-Wl,-z,max-page-size=16384");
        println!("cargo::rustc-link-arg-cdylib=-Wl,-z,common-page-size=16384");
    }
}
