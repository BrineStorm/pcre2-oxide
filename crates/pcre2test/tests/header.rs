//! Keeps the constants of the library in step with the public header of the
//! original.

use std::collections::BTreeMap;
use std::path::Path;

/// The numeric definitions of the header that the library leaves out or
/// keeps elsewhere.
const HEADER_ONLY: &[&str] = &["PCRE2_MAJOR", "PCRE2_MINOR", "PCRE2_LOCAL_WIDTH"];

/// The constants that the header defines with an expression.
const EXPRESSIONS: &[&str] = &["PCRE2_SIZE_MAX", "PCRE2_ZERO_TERMINATED", "PCRE2_UNSET"];

/// Parses a number of the header, such as `12`, `(-3)` or `0x00000010u`.
fn header_number(text: &str) -> Option<i64> {
    let text = text.trim_start_matches('(').trim_end_matches(')');
    match text.strip_prefix("0x") {
        Some(hex) => i64::from_str_radix(hex.trim_end_matches('u'), 16).ok(),
        None => text.parse().ok(),
    }
}

/// Parses a number of the constants file, such as `12`, `-3` or
/// `0x0000_0010`.
fn rust_number(text: &str) -> Option<i64> {
    let text = text.replace('_', "");
    match text.strip_prefix("0x") {
        Some(hex) => i64::from_str_radix(hex, 16).ok(),
        None => text.parse().ok(),
    }
}

fn header_constants(header: &str) -> BTreeMap<String, i64> {
    let mut constants = BTreeMap::new();
    for line in header.lines() {
        let mut words = line.split_whitespace();
        if words.next() != Some("#define") {
            continue;
        }
        let (Some(name), Some(value)) = (words.next(), words.next()) else {
            continue;
        };
        if !name.starts_with("PCRE2_") || HEADER_ONLY.contains(&name) {
            continue;
        }
        if let Some(number) = header_number(value) {
            let previous = constants.insert(name.to_string(), number);
            assert!(previous.is_none(), "{name} is defined twice in the header");
        }
    }
    constants
}

fn rust_constants(source: &str) -> BTreeMap<String, i64> {
    let mut constants = BTreeMap::new();
    for line in source.lines() {
        let Some(definition) = line.strip_prefix("pub const ") else {
            continue;
        };
        let (name, rest) = definition.split_once(':').expect("a typed constant");
        if EXPRESSIONS.contains(&name) {
            continue;
        }
        let (_, value) = rest.split_once('=').expect("a constant with a value");
        let number = rust_number(value.trim().trim_end_matches(';'))
            .unwrap_or_else(|| panic!("{name} has a value that is no plain number"));
        constants.insert(name.to_string(), number);
    }
    constants
}

#[test]
fn constants_match_the_header_of_the_original() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let header = std::fs::read_to_string(root.join("upstream/src/pcre2.h.generic"))
        .expect("upstream/src/pcre2.h.generic is missing, clone the original");
    let source = std::fs::read_to_string(root.join("crates/pcre2/src/consts.rs")).unwrap();

    let header = header_constants(&header);
    let rust = rust_constants(&source);
    assert!(header.len() > 300, "the header was not parsed");

    let differences: Vec<String> = header
        .iter()
        .filter(|&(name, value)| rust.get(name) != Some(value))
        .map(|(name, value)| format!("{name} is {value} in the header"))
        .chain(
            rust.keys()
                .filter(|name| !header.contains_key(*name))
                .map(|name| format!("{name} is absent from the header")),
        )
        .collect();
    assert!(differences.is_empty(), "{}", differences.join("\n"));
}

#[test]
fn numbers_of_both_files_are_parsed() {
    assert_eq!(header_number("0x80000000u"), Some(0x8000_0000));
    assert_eq!(header_number("(-76)"), Some(-76));
    assert_eq!(header_number("101"), Some(101));
    assert_eq!(header_number("SIZE_MAX"), None);
    assert_eq!(header_number("2026-09-28"), None);
    assert_eq!(rust_number("0x8000_0000"), Some(0x8000_0000));
    assert_eq!(rust_number("-76"), Some(-76));
    assert_eq!(rust_number("usize::MAX"), None);
}
