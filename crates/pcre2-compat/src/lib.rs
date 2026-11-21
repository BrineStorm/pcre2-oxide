//! The interface of the `pcre2` crate, version 0.2, over the pure Rust port
//! of PCRE2. Code written for that crate builds with this one unchanged.
//! The package has the name `pcre2`, so that a patch replaces the crate in
//! the dependencies of other crates too:
//!
//! ```toml
//! [patch.crates-io]
//! pcre2 = { path = "..." }
//! ```
//!
//! The port has no JIT. The functions about it behave as the `pcre2` crate
//! does over a build of PCRE2 without JIT. `is_jit_available()` gives
//! false, `RegexBuilder::jit(true)` makes `build` fail with an error of kind
//! `ErrorKind::JIT`, and `RegexBuilder::jit_if_available(true)` matches
//! without it.
#![forbid(unsafe_code)]
#![deny(missing_docs)]

pub mod bytes;
mod error;

pub use crate::error::{Error, ErrorKind};

/// Returns true if matching can use JIT. The port has none, so this is
/// always false.
pub fn is_jit_available() -> bool {
    false
}

/// Returns the major and minor version of PCRE2 that the port follows, such
/// as `(10, 49)`.
pub fn version() -> (u32, u32) {
    (pcre2_rs::PCRE2_MAJOR, pcre2_rs::PCRE2_MINOR)
}

/// Puts a backslash before every character of `pattern` that has a meaning
/// in a regular expression, so that the result matches `pattern` literally.
/// The set of characters is the one of the `pcre2` crate. `#` is among them
/// because it starts a comment in extended mode.
pub fn escape(pattern: &str) -> String {
    let mut quoted = String::with_capacity(pattern.len());
    for c in pattern.chars() {
        if matches!(
            c,
            '\\' | '.'
                | '+'
                | '*'
                | '?'
                | '('
                | ')'
                | '|'
                | '['
                | ']'
                | '{'
                | '}'
                | '^'
                | '$'
                | '#'
                | '-'
        ) {
            quoted.push('\\');
        }
        quoted.push(c);
    }
    quoted
}

#[cfg(test)]
mod tests {
    use super::{escape, is_jit_available, version};
    use crate::bytes::Regex;

    #[test]
    fn escaped_text_matches_itself() {
        let text = r"a.b+c*d?(e)|[f]{g}^h$i#j-k\l m";
        assert_eq!(
            escape(text),
            r"a\.b\+c\*d\?\(e\)\|\[f\]\{g\}\^h\$i\#j\-k\\l m"
        );
        let re = Regex::new(&escape(text)).unwrap();
        let m = re.find(text.as_bytes()).unwrap().unwrap();
        assert_eq!((m.start(), m.end()), (0, text.len()));
    }

    #[test]
    fn version_and_jit() {
        assert_eq!(version(), (10, 49));
        assert!(!is_jit_available());
    }
}
