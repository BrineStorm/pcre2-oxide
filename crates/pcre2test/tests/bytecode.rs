//! The code generator against the code of the original.
//!
//! `tests/original_code.txt` has the patterns of the test files of the
//! original, each with the code that the original compiles it to. The file
//! is written by `maint/original_code.py`, which describes its format.

use std::path::Path;

use pcre2_rs::internal::ERROR_NOT_IMPLEMENTED;
use pcre2_rs::{
    compile, PCRE2_ANCHORED, PCRE2_NO_AUTO_POSSESS, PCRE2_NO_DOTSTAR_ANCHOR,
    PCRE2_NO_START_OPTIMIZE,
};

/// The optimizations that run after the code generator. The file was made
/// without them.
const PLAIN: u32 = PCRE2_NO_AUTO_POSSESS | PCRE2_NO_DOTSTAR_ANCHOR | PCRE2_NO_START_OPTIMIZE;

fn bytes(hex: &str) -> Vec<u8> {
    if hex == "-" {
        return Vec::new();
    }
    (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).expect("hex digits"))
        .collect()
}

/// What the port gives for a line of the file, in the form of the file.
/// The anchoring that the original finds after the code generator is
/// absent so far, so the option for it is left out on both sides.
fn result_of(options: u32, pattern: &[u8]) -> Option<String> {
    match compile(pattern, options | PLAIN, None) {
        Err(error) if error.code == ERROR_NOT_IMPLEMENTED => None,
        Err(error) => Some(format!("E {} {}", error.code, error.offset)),
        Ok(code) => {
            let re = code.real_code();
            let hex = |data: &[u8]| {
                if data.is_empty() {
                    "-".to_string()
                } else {
                    data.iter().map(|byte| format!("{byte:02x}")).collect()
                }
            };
            Some(format!(
                "C {:08x} {:08x} {} {} {} {} {} {} {}",
                re.flags,
                re.overall_options & !PCRE2_ANCHORED,
                re.top_bracket,
                re.top_backref,
                re.max_lookbehind,
                re.name_entry_size,
                re.name_count,
                hex(&re.name_table),
                hex(&re.code)
            ))
        }
    }
}

/// The result of a line of the file without the option for anchoring.
fn expected_of(result: &str) -> String {
    let mut fields: Vec<String> = result.split(' ').map(str::to_string).collect();
    if fields[0] == "C" {
        let overall = u32::from_str_radix(&fields[2], 16).expect("hex options");
        fields[2] = format!("{:08x}", overall & !PCRE2_ANCHORED);
    }
    fields.join(" ")
}

#[test]
fn code_is_the_code_of_the_original() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let text = std::fs::read_to_string(root.join("tests/original_code.txt"))
        .expect("tests/original_code.txt is missing");

    let mut same = 0;
    let mut absent = 0;
    let mut different = Vec::new();
    for line in text.lines() {
        let (options, rest) = line.split_once(' ').expect("options");
        let (pattern, result) = rest.split_once(' ').expect("a pattern");
        let options = u32::from_str_radix(options, 16).expect("hex options");
        let pattern = bytes(pattern);

        match result_of(options, &pattern) {
            None => absent += 1,
            Some(ours) if ours == expected_of(result) => same += 1,
            Some(ours) => different.push(format!(
                "{:?} with options {options:#x}\n  ours:   {ours}\n  theirs: {}",
                String::from_utf8_lossy(&pattern),
                expected_of(result)
            )),
        }
    }

    println!(
        "original code: {same} of {} patterns are the same, {absent} need absent parts",
        same + absent + different.len()
    );
    assert!(
        different.is_empty(),
        "{} patterns differ, the first ones:\n{}",
        different.len(),
        different[..different.len().min(5)].join("\n")
    );
}
