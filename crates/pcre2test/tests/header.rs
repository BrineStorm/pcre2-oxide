//! Keeps the constants of the library in step with the public header of the
//! original.

use std::collections::BTreeMap;
use std::path::Path;

/// The numeric definitions of the header that the library leaves out or
/// keeps elsewhere.
const HEADER_ONLY: &[&str] = &["PCRE2_MAJOR", "PCRE2_MINOR", "PCRE2_LOCAL_WIDTH"];

/// The constants that the header defines with an expression.
const EXPRESSIONS: &[&str] = &["PCRE2_SIZE_MAX", "PCRE2_ZERO_TERMINATED", "PCRE2_UNSET"];

/// The errors of the additions of the port, which the original does not have.
const PORT_ONLY: &[&str] = &[
    "PCRE2_ERROR_WORKLIMIT",
    "PCRE2_ERROR_TIMEOUT",
    "PCRE2_ERROR_CANCELLED",
];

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
                .filter(|name| !header.contains_key(*name) && !PORT_ONLY.contains(&name.as_str()))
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
    assert_eq!(header_number("(~(PCRE2_SIZE)0)"), None);
    assert_eq!(rust_number("0x8000_0000"), Some(0x8000_0000));
    assert_eq!(rust_number("-76"), Some(-76));
    assert_eq!(rust_number("usize::MAX"), None);
}

/// The values that pcre2_error.c inserts into its messages.
fn inserts() -> [(&'static str, String); 3] {
    [
        ("XSTRING(PCRE2_CODE_UNIT_WIDTH)", "8".to_string()),
        (
            "XSTRING(MAX_NAME_SIZE)",
            pcre2_oxide::raw::config::MAX_NAME_SIZE.to_string(),
        ),
        (
            "XSTRING(MAX_NAME_COUNT)",
            pcre2_oxide::raw::config::MAX_NAME_COUNT.to_string(),
        ),
    ]
}

/// Reads the text of one message, which is a sequence of string literals
/// and inserts.
fn message_of_text(body: &str, inserts: &[(&str, String)]) -> String {
    let mut text = String::new();
    let mut rest = body.trim();
    while !rest.is_empty() {
        if let Some(literal) = rest.strip_prefix('"') {
            let mut characters = literal.char_indices();
            let end = loop {
                match characters.next() {
                    Some((index, '"')) => break index,
                    Some((_, '\\')) => match characters.next() {
                        Some((_, c)) => text.push(c),
                        None => panic!("an unfinished escape in {body}"),
                    },
                    Some((_, c)) => text.push(c),
                    None => panic!("an unfinished string in {body}"),
                }
            };
            rest = literal[end + 1..].trim_start();
        } else {
            let (name, value) = inserts
                .iter()
                .find(|(name, _)| rest.starts_with(name))
                .unwrap_or_else(|| panic!("an unknown insert in {body}"));
            text.push_str(value);
            rest = rest[name.len()..].trim_start();
        }
    }
    text
}

/// The messages of one list of pcre2_error.c, such as
/// `COMPILE_ERROR_TEXTS`, by their numbers. The list is a macro with an
/// `X(eNNN, text)` entry on each line. The numbers of the match errors
/// are written without their sign.
fn original_messages(source: &str, list: &str) -> Vec<(i32, String)> {
    // The message of `\c` is a macro of its own, and a build that is not
    // for EBCDIC takes its first definition.
    let backslash_c = source
        .lines()
        .find_map(|line| line.strip_prefix("#define PCRE2_ERROR_BACKSLASH_C_SYNTAX_MESSAGE "))
        .expect("the message of \\c");
    let mut inserts = inserts().to_vec();
    inserts.push((
        "PCRE2_ERROR_BACKSLASH_C_SYNTAX_MESSAGE",
        message_of_text(backslash_c, &[]),
    ));
    source
        .lines()
        .skip_while(|line| !line.starts_with(&format!("#define {list} ")))
        .skip(1)
        .map_while(|line| {
            // Some entries have a comment after them.
            let entry = line.split(" /*").next().unwrap();
            let entry = entry.trim().trim_end_matches('\\').trim_end();
            let entry = entry.strip_prefix("X(e")?.strip_suffix(')')?;
            let (number, body) = entry.split_once(',').expect("a numbered message");
            Some((
                number.parse().expect("a number"),
                message_of_text(body, &inserts),
            ))
        })
        .collect()
}

#[test]
fn error_messages_match_the_original() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let source = std::fs::read_to_string(root.join("upstream/src/pcre2_error.c"))
        .expect("upstream/src/pcre2_error.c is missing, clone the original");

    let compile = original_messages(&source, "COMPILE_ERROR_TEXTS");
    assert!(compile.len() > 100, "the compile messages were not parsed");
    for ((number, message), expected) in compile.iter().zip(100..) {
        assert_eq!(*number, expected, "the compile messages are out of order");
        assert_eq!(
            pcre2_oxide::raw::error_message(*number),
            Some(message.as_str())
        );
    }
    assert_eq!(
        pcre2_oxide::raw::error_message(100 + compile.len() as i32),
        None
    );

    let matching = original_messages(&source, "MATCH_ERROR_TEXTS");
    assert!(matching.len() > 70, "the match messages were not parsed");
    for ((number, message), expected) in matching.iter().zip(0..) {
        assert_eq!(*number, expected, "the match messages are out of order");
        assert_eq!(
            pcre2_oxide::raw::error_message(-*number),
            Some(message.as_str())
        );
    }
    assert_eq!(
        pcre2_oxide::raw::error_message(-(matching.len() as i32)),
        None
    );
}

#[test]
fn message_lines_are_decoded() {
    assert_eq!(
        message_of_text(r#" "\\ at end of pattern""#, &[]),
        "\\ at end of pattern"
    );
    assert_eq!(
        message_of_text(
            r#" "too long (maximum " XSTRING(MAX_NAME_SIZE) " code units)""#,
            &inserts()
        ),
        "too long (maximum 128 code units)"
    );
}
