//! The interface of the `pcre2` crate 0.2.11 over the pure Rust port of
//! PCRE2. Code written for that crate builds with this one unchanged when
//! the dependency takes the old name.
//!
//! ```
//! use pcre2_oxide_compat::bytes::RegexBuilder;
//!
//! let word = RegexBuilder::new().caseless(true).build(r"\bfoo\b").unwrap();
//! assert!(word.is_match(b"say FOO now").unwrap());
//! let spans: Vec<(usize, usize)> = word
//!     .find_iter(b"foo food Foo")
//!     .map(|m| m.map(|m| (m.start(), m.end())).unwrap())
//!     .collect();
//! assert_eq!(spans, [(0, 3), (9, 12)]);
//! ```
//!
//! ```toml
//! [dependencies]
//! pcre2 = { package = "pcre2-oxide-compat", version = "..." }
//! ```
//!
//! A crate that depends on `pcre2` through other crates, such as ripgrep
//! through `grep-pcre2`, needs a patch instead. Cargo patches a crate only
//! with a package of the same name, so the package `pcre2` in
//! `crates/pcre2-patch` of the repository of the port gives this crate
//! under that name.
//!
//! ```toml
//! [patch.crates-io]
//! pcre2 = { git = "..." }
//! ```
//!
//! This crate has no JIT. The functions about it behave as the `pcre2` crate
//! does over a build of PCRE2 without JIT. `is_jit_available()` gives
//! false, `RegexBuilder::jit(true)` makes `build` fail with an error of kind
//! `ErrorKind::JIT`, and `RegexBuilder::jit_if_available(true)` matches
//! without it.
#![forbid(unsafe_code)]
#![deny(missing_docs)]

pub mod bytes;
mod error;

pub use crate::error::{Error, ErrorKind};

/// Returns true if matching can use JIT. This crate has none, so this is
/// always false.
pub fn is_jit_available() -> bool {
    false
}

/// Returns the major and minor version of PCRE2 that the port follows, such
/// as `(10, 50)`.
pub fn version() -> (u32, u32) {
    (pcre2_oxide::raw::PCRE2_MAJOR, pcre2_oxide::raw::PCRE2_MINOR)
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
        assert_eq!(version(), (10, 50));
        assert!(!is_jit_available());
    }
}
