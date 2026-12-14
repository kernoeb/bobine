use std::path::Path;

// The binary embeds the minified build in dist/. Tests embed a small fixture
// instead (feature `test-ui`), so `cargo test` works without Bun.
fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    if std::env::var_os("CARGO_FEATURE_TEST_UI").is_some() {
        println!("cargo::rerun-if-changed=tests/fixtures/dist");
        return;
    }
    // rust-embed does not notice added files, so rebuild when the folder changes.
    println!("cargo::rerun-if-changed=dist");
    if !Path::new("dist/index.html").is_file() {
        eprintln!(
            "dist/index.html is missing. Build the web page first: \
             run `bun install && bun scripts/build-ui.ts`, then build again."
        );
        std::process::exit(1);
    }
}
