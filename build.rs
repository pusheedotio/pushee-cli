fn main() {
    // The target triple names the release archive `pushee update` downloads.
    println!(
        "cargo:rustc-env=PUSHEE_TARGET={}",
        std::env::var("TARGET").unwrap_or_default()
    );
    println!("cargo:rerun-if-changed=build.rs");
}
