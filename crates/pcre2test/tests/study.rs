//! Where a match can start, against the original.
//!
//! `tests/original_study.txt` has the patterns of the test files of the
//! original, each with what the passes after the code generator and the
//! study of the original find: the least length of a match, the first and
//! the required code unit, the anchoring and the map of the code units that
//! can start a match. The file is written by `maint/original_study.py`,
//! which describes its format.

use std::path::Path;

use pcre2_rs::compile;
use pcre2_rs::internal::ERROR_NOT_IMPLEMENTED;

/// The flags of the start of a match: FIRSTSET, FIRSTCASELESS, FIRSTMAPSET,
/// LASTSET, LASTCASELESS and STARTLINE.
const START_FLAGS: u32 = 0x0000_03f0;
const FIRSTMAPSET: u32 = 0x0000_0040;

/// The count of patterns that need parts of the compiler that are absent.
/// It may only go down.
const MOST_ABSENT: usize = 599;

/// What the port finds for a pattern, in the form of the file, or nothing
/// for a pattern that needs a part of the port that is absent.
fn result_of(options: u32, pattern: &[u8]) -> Option<String> {
    let code = match compile(pattern, options, None) {
        Err(error) if error.code == ERROR_NOT_IMPLEMENTED => return None,
        Err(_) => return Some("E".to_string()),
        Ok(code) => code,
    };
    let re = code.real_code();
    let flags = re.flags & START_FLAGS;
    let bitmap = if flags & FIRSTMAPSET != 0 {
        re.start_bitmap
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect()
    } else {
        "-".to_string()
    };
    let anchored = if re.overall_options & pcre2_rs::PCRE2_ANCHORED != 0 {
        "A"
    } else {
        "-"
    };
    Some(format!(
        "S {} {flags:x} {:x} {:x} {anchored} {bitmap}",
        re.minlength, re.first_codeunit, re.last_codeunit
    ))
}

fn bytes(hex: &str) -> Vec<u8> {
    if hex == "-" {
        return Vec::new();
    }
    (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).expect("hex digits"))
        .collect()
}

#[test]
fn start_of_a_match_is_the_one_of_the_original() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let text = std::fs::read_to_string(root.join("tests/original_study.txt"))
        .expect("tests/original_study.txt is missing");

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
            Some(ours) if ours == result => same += 1,
            Some(ours) => different.push(format!(
                "{:?} with options {options:#x}\n  ours:   {ours}\n  theirs: {result}",
                String::from_utf8_lossy(&pattern)
            )),
        }
    }

    println!(
        "original study: {same} of {} patterns are the same, {absent} need absent parts",
        same + absent + different.len()
    );
    assert!(
        different.is_empty(),
        "{} patterns differ, the first ones:\n{}",
        different.len(),
        different[..different.len().min(5)].join("\n")
    );
    assert!(
        absent <= MOST_ABSENT,
        "{absent} patterns need absent parts, more than the {MOST_ABSENT} before"
    );
}
