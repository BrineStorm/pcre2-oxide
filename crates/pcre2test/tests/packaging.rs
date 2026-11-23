//! A package of a crate contains only its own folder, so the crates that go
//! to crates.io keep copies of the licence and the list of authors of the
//! root. The copies must stay the same as the files of the root.

use std::path::Path;

#[test]
fn licence_copies_match_the_root() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    for name in ["LICENCE.md", "AUTHORS.md"] {
        let original = std::fs::read(root.join(name)).unwrap();
        for krate in ["pcre2", "pcre2-compat"] {
            let copy = std::fs::read(root.join("crates").join(krate).join(name)).unwrap();
            assert!(
                copy == original,
                "crates/{krate}/{name} differs from {name}"
            );
        }
    }
}
