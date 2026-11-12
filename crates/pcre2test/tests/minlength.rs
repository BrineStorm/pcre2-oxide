//! The least length of a match against the one of the original.
//!
//! `tests/original_minlength.txt` has the patterns of the test files of the
//! original, each with the least length that the original finds for it. The
//! file is written by `maint/original_minlength.py`, which describes its
//! format.

use std::path::Path;

use pcre2_rs::compile;
use pcre2_rs::internal::ERROR_NOT_IMPLEMENTED;

fn bytes(hex: &str) -> Vec<u8> {
    if hex == "-" {
        return Vec::new();
    }
    (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).expect("hex digits"))
        .collect()
}

/// How the port compares with the original for a line of the file.
enum Outcome {
    Same,
    /// The pattern needs a part of the port that is absent.
    Absent,
    /// The original has a length of one from its map of the code units that
    /// can start a match. The port has no such map so far.
    FromMap,
    Different(String),
}

fn outcome_of(options: u32, pattern: &[u8], result: &str) -> Outcome {
    let ours = match compile(pattern, options, None) {
        Err(error) if error.code == ERROR_NOT_IMPLEMENTED => return Outcome::Absent,
        Err(_) if result == "E" => return Outcome::Same,
        Err(error) => return Outcome::Different(format!("error {}", error.code)),
        Ok(code) => code.real_code().minlength,
    };
    let mut fields = result.split(' ');
    if fields.next() != Some("L") {
        return Outcome::Different(ours.to_string());
    }
    let theirs: u16 = fields
        .next()
        .and_then(|field| field.parse().ok())
        .expect("a least length");
    let mapped = fields.next() == Some("M");
    if ours == theirs {
        Outcome::Same
    } else if mapped && theirs == 1 && ours == 0 {
        Outcome::FromMap
    } else {
        Outcome::Different(ours.to_string())
    }
}

#[test]
fn least_length_is_the_one_of_the_original() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let text = std::fs::read_to_string(root.join("tests/original_minlength.txt"))
        .expect("tests/original_minlength.txt is missing");

    let mut same = 0;
    let mut absent = 0;
    let mut from_map = 0;
    let mut different = Vec::new();
    for line in text.lines() {
        let (options, rest) = line.split_once(' ').expect("options");
        let (pattern, result) = rest.split_once(' ').expect("a pattern");
        let options = u32::from_str_radix(options, 16).expect("hex options");
        let pattern = bytes(pattern);

        match outcome_of(options, &pattern, result) {
            Outcome::Same => same += 1,
            Outcome::Absent => absent += 1,
            Outcome::FromMap => from_map += 1,
            Outcome::Different(ours) => different.push(format!(
                "{:?} with options {options:#x}\n  ours:   {ours}\n  theirs: {result}",
                String::from_utf8_lossy(&pattern)
            )),
        }
    }

    println!(
        "original least length: {same} of {} patterns are the same, {absent} need absent parts, \
         {from_map} have a length from the map of starting code units",
        same + absent + from_map + different.len()
    );
    assert!(
        different.is_empty(),
        "{} patterns differ, the first ones:\n{}",
        different.len(),
        different[..different.len().min(5)].join("\n")
    );
    // A part that the port had and lost would only count as absent.
    assert!(
        absent <= MOST_ABSENT,
        "{absent} patterns need absent parts, more than the {MOST_ABSENT} before"
    );
    assert!(
        from_map <= MOST_FROM_MAP,
        "{from_map} patterns lack the length from the map, more than the {MOST_FROM_MAP} before"
    );
}

/// The count of patterns that need parts of the port that are absent. It
/// may only go down.
const MOST_ABSENT: usize = 599;

/// The count of patterns whose least length of one comes from the map of
/// starting code units of the original. It goes to zero when the port
/// makes the map.
const MOST_FROM_MAP: usize = 6;
