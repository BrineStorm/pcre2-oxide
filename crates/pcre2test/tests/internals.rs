//! Keeps the opcodes, the character tables and the internal constants of
//! the library in step with the sources of the original.

use std::collections::BTreeMap;
use std::path::Path;

use pcre2_oxide::raw::config::LINK_SIZE;
use pcre2_oxide::raw::internal::{IMM2_SIZE, OP_LENGTHS, OP_NAMES, OP_TABLE_LENGTH};

fn read(path: &str) -> String {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let bytes = std::fs::read(root.join(path))
        .unwrap_or_else(|_| panic!("{path} is missing, clone the original"));
    String::from_utf8_lossy(&bytes).into_owned()
}

/// Removes the C comments.
fn without_comments(source: &str) -> String {
    let mut text = String::new();
    let mut rest = source;
    while let Some(start) = rest.find("/*") {
        text.push_str(&rest[..start]);
        let end = rest[start..].find("*/").expect("a closed comment");
        rest = &rest[start + end + 2..];
    }
    text.push_str(rest);
    // clang-format also left `//` comments in the original.
    text.lines()
        .map(|line| line.split("//").next().unwrap())
        .collect::<Vec<_>>()
        .join("\n")
}

/// The body of a macro that runs over several lines, without the
/// backslashes that continue it.
fn macro_body(source: &str, name: &str) -> String {
    let mut lines = source
        .lines()
        .skip_while(|line| !line.starts_with(&format!("#define {name}")));
    let mut body = String::new();
    let mut continued = lines.next().is_some_and(|line| line.ends_with('\\'));
    while continued {
        let line = lines.next().expect("a continued line");
        continued = line.trim_end().ends_with('\\');
        body.push_str(line.trim_end().trim_end_matches('\\'));
        body.push('\n');
    }
    body
}

/// The string literals of a C text, with their escapes resolved.
fn string_literals(text: &str) -> Vec<String> {
    let mut literals = Vec::new();
    let mut characters = text.chars();
    while characters.any(|c| c == '"') {
        let mut literal = String::new();
        loop {
            match characters.next().expect("a closed string") {
                '"' => break,
                '\\' => literal.push(characters.next().expect("an escaped character")),
                c => literal.push(c),
            }
        }
        literals.push(literal);
    }
    literals
}

/// Evaluates a length of the `OP_LENGTHS` macro, a sum of products of
/// numbers and the two size constants.
fn length(expression: &str) -> usize {
    expression
        .replace("(32/sizeof(PCRE2_UCHAR))", "32")
        .split('+')
        .map(|term| {
            term.split('*')
                .map(|factor| match factor.trim() {
                    "IMM2_SIZE" => IMM2_SIZE,
                    "LINK_SIZE" => LINK_SIZE,
                    number => number
                        .parse()
                        .unwrap_or_else(|_| panic!("an unknown factor in {expression}")),
                })
                .product::<usize>()
        })
        .sum()
}

#[test]
fn opcodes_match_the_original() {
    let header = read("upstream/src/pcre2_internal.h");
    let first = header.find("\n  OP_END,").expect("the opcode enum");
    let start = header[..first].rfind("enum {").unwrap() + "enum {".len();
    let end = first + header[first..].find("OP_TABLE_LENGTH").unwrap();
    let theirs: Vec<String> = without_comments(&header[start..end])
        .split(',')
        .map(|name| name.trim().to_string())
        .filter(|name| !name.is_empty())
        .collect();
    assert_eq!(theirs.len(), OP_TABLE_LENGTH);

    // The opcodes of the port, with their numbers in order.
    let ours: Vec<(String, usize)> = read("crates/pcre2/src/opcodes.rs")
        .lines()
        .filter_map(|line| {
            let (name, value) = line.strip_prefix("pub const OP_")?.split_once(": u8 = ")?;
            let value = value.split(';').next()?.parse().expect("an opcode number");
            Some((format!("OP_{name}"), value))
        })
        .collect();
    let expected: Vec<(String, usize)> = theirs.into_iter().zip(0..).collect();
    assert_eq!(ours, expected);
}

#[test]
fn opcode_names_and_lengths_match_the_original() {
    let header = read("upstream/src/pcre2_internal.h");

    let names = string_literals(&macro_body(&header, "OP_NAME_LIST"));
    assert_eq!(names, OP_NAMES);

    let lengths: Vec<usize> = without_comments(&macro_body(&header, "OP_LENGTHS"))
        .split(',')
        .map(str::trim)
        .filter(|expression| !expression.is_empty())
        .map(length)
        .collect();
    assert_eq!(lengths, OP_LENGTHS);
}

#[test]
fn length_expressions_are_evaluated() {
    assert_eq!(length("1"), 1);
    assert_eq!(length("2+IMM2_SIZE"), 4);
    assert_eq!(length("1+2*IMM2_SIZE+1"), 6);
    assert_eq!(length("1+(32/sizeof(PCRE2_UCHAR))"), 33);
    assert_eq!(length("1+LINK_SIZE+IMM2_SIZE"), 5);
    assert_eq!(length("1+2*LINK_SIZE+1"), 6);
}

#[test]
fn default_tables_match_the_distributed_ones() {
    let source = read("upstream/src/pcre2_chartables.c.dist");
    let start = source
        .find("PRIV(default_tables)[] = {")
        .expect("the default tables");
    let body = &source[start..];
    let body = &body[body.find('{').unwrap() + 1..body.find("};").unwrap()];
    let theirs: Vec<u8> = without_comments(body)
        .split(',')
        .map(str::trim)
        .filter(|number| !number.is_empty())
        .map(|number| match number.strip_prefix("0x") {
            Some(hex) => u8::from_str_radix(hex, 16).expect("a hex byte"),
            None => number.parse().expect("a decimal byte"),
        })
        .collect();
    assert_eq!(theirs, pcre2_oxide::raw::internal::DEFAULT_TABLES);
}

/// Parses a number of a C definition or of a Rust constant.
fn number(text: &str) -> Option<u64> {
    let text = text.replace('_', "");
    let text = text.trim_end_matches(['u', 'U', 'L']);
    match text.strip_prefix("0x") {
        Some(hex) => u64::from_str_radix(hex, 16).ok(),
        None => text.parse().ok(),
    }
}

/// The numeric definitions of a C text with their names in upper case. A
/// name can be defined more than once, for the code unit widths.
fn definitions(source: &str) -> BTreeMap<String, Vec<u64>> {
    let mut found: BTreeMap<String, Vec<u64>> = BTreeMap::new();
    for line in source.lines() {
        let mut words = line.split_whitespace();
        if words.next() != Some("#define") {
            continue;
        }
        let (Some(name), Some(value)) = (words.next(), words.next()) else {
            continue;
        };
        if let Some(value) = number(value) {
            found.entry(name.to_uppercase()).or_default().push(value);
        }
    }
    found
}

/// The part of a text from one marker up to another.
fn section<'a>(source: &'a str, from: &str, to: &str) -> &'a str {
    let start = source.find(from).unwrap_or_else(|| panic!("no {from}"));
    let length = source[start..]
        .find(to)
        .unwrap_or_else(|| panic!("no {to}"));
    &source[start..start + length]
}

/// The constants of internal.rs that are built from other constants, with
/// their values.
const EXPRESSIONS: &[(&str, u64)] = &[
    ("PCRE2_OPTIMIZATION_ALL", 7),
    ("PCRE2_MODE_MASK", 7),
    ("CTYPES_OFFSET", 832),
    ("TABLES_LENGTH", 1088),
];

/// The constants that the original defines once for every code unit width,
/// with the value for 8 bits.
const PER_WIDTH: &[(&str, u64)] = &[("IMM2_SIZE", 2), ("XCL_LIST", 0x10)];

/// The constants that the port has and the original lacks.
const PORT_ONLY: &[&str] = &[];

#[test]
fn internal_constants_match_the_original() {
    let header = read("upstream/src/pcre2_internal.h");
    let mut theirs = definitions(&header);
    theirs.extend(definitions(&read("upstream/src/pcre2_intmodedep.h")));

    // The constants of the port. A value that is no plain number must be
    // listed as an expression.
    let mut ours: BTreeMap<String, u64> = BTreeMap::new();
    for line in read("crates/pcre2/src/internal.rs").lines() {
        let Some(definition) = line.strip_prefix("pub const ") else {
            continue;
        };
        let (name, rest) = definition.split_once(':').expect("a typed constant");
        if PORT_ONLY.contains(&name) {
            continue;
        }
        let (_, value) = rest.split_once('=').expect("a constant with a value");
        let value = value.split(';').next().unwrap().trim();
        match number(value) {
            Some(value) => {
                ours.insert(name.to_string(), value);
            }
            None => assert!(
                EXPRESSIONS
                    .iter()
                    .any(|&(expression, _)| expression == name),
                "{name} is neither a number nor a listed expression"
            ),
        }
    }

    // Every constant of the port has the value of the original.
    for (name, value) in &ours {
        let expected = match PER_WIDTH.iter().find(|(per_width, _)| per_width == name) {
            Some(&(_, expected)) => vec![expected],
            None => theirs
                .get(name)
                .unwrap_or_else(|| panic!("{name} is absent from the original"))
                .clone(),
        };
        assert_eq!(expected, [*value], "{name}");
    }

    // The sections that the port has in full lack nothing.
    let flags = section(
        &header,
        "Private flags containing information about the compiled pattern",
        "Values for the matchedby field",
    );
    let tables = section(
        &header,
        "Offsets for the bitmap tables",
        "Character and string names",
    );
    let mut required = definitions(flags);
    required.extend(definitions(tables));
    assert_eq!(required.len(), 48, "the sections were not parsed");
    for (name, values) in &required {
        let ours = ours
            .get(name)
            .copied()
            .or_else(|| {
                EXPRESSIONS
                    .iter()
                    .find(|(expression, _)| expression == name)
                    .map(|&(_, value)| value)
            })
            .unwrap_or_else(|| panic!("{name} is absent from the port"));
        assert_eq!(values, &[ours], "{name}");
    }

    use pcre2_oxide::raw::internal as port;
    assert_eq!(u64::from(port::PCRE2_OPTIMIZATION_ALL), 7);
    assert_eq!(u64::from(port::PCRE2_MODE_MASK), 7);
    assert_eq!(port::CTYPES_OFFSET, 832);
    assert_eq!(port::TABLES_LENGTH, 1088);
}

#[test]
fn numbers_of_definitions_are_parsed() {
    assert_eq!(number("0x50435245UL"), Some(0x5043_5245));
    assert_eq!(number("0x0100_0000"), Some(0x0100_0000));
    assert_eq!(number("320"), Some(320));
    assert_eq!(number("(cbits_offset"), None);
    assert_eq!(number("1 << 4"), None);
}
