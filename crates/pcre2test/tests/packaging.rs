//! A package of a crate contains only its own folder, so the crates that go
//! to crates.io keep copies of the licence and the list of authors of the
//! root. The copies must stay the same as the files of the root.

use std::path::Path;

#[test]
fn licence_copies_match_the_root() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    for name in ["LICENCE.md", "AUTHORS.md"] {
        let original = std::fs::read(root.join(name)).unwrap();
        for krate in [
            "pcre2",
            "pcre2-compat",
            "pcre2-capi",
            "pcre2-dll",
            "pcre2-jit",
        ] {
            let copy = std::fs::read(root.join("crates").join(krate).join(name)).unwrap();
            assert!(
                copy == original,
                "crates/{krate}/{name} differs from {name}"
            );
        }
    }
}

/// The example of the README is `examples/basic.rs` of the core, which CI
/// builds, so the README shows code that compiles.
#[test]
fn readme_example_is_the_basic_example() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    // A checkout on Windows may turn the newlines into CRLF.
    let read = |path: &str| {
        let text = std::fs::read_to_string(root.join(path)).unwrap();
        text.replace("\r\n", "\n")
    };
    let readme = read("README.md");
    let example = read("crates/pcre2/examples/basic.rs");
    let fence = "```rust\n";
    let start = readme.find(fence).expect("README has a Rust example") + fence.len();
    let end = start + readme[start..].find("```").unwrap();
    assert_eq!(readme[start..end], example);
}
