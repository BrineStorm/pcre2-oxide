//! Substitution against the results of the original.
//!
//! `tests/original_substitute.txt` has replacement strings of the test
//! files of the original and what the original makes of them for a few
//! patterns and subjects. The file is written by
//! `maint/original_substitute.py`, which describes its format.

use std::path::Path;

use pcre2_oxide::raw::{compile, substitute, Code, PCRE2_UNSET};

fn bytes(hex: &str) -> Vec<u8> {
    if hex == "-" {
        return Vec::new();
    }
    (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).expect("hex digits"))
        .collect()
}

fn hex(data: &[u8]) -> String {
    if data.is_empty() {
        "-".to_string()
    } else {
        data.iter().map(|byte| format!("{byte:02x}")).collect()
    }
}

#[test]
fn substitutions_give_the_results_of_the_original() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let corpus = std::fs::read_to_string(root.join("tests/original_substitute.txt"))
        .expect("tests/original_substitute.txt, written by maint/original_substitute.py");

    let mut replacements: Vec<Vec<u8>> = Vec::new();
    let mut code: Option<Code> = None;
    let mut pattern = String::new();
    let mut subject = Vec::new();
    let mut checked = 0;
    let mut wrong = Vec::new();
    for line in corpus.lines() {
        let fields: Vec<&str> = line.split(' ').collect();
        match fields[0] {
            "T" => replacements.push(bytes(fields[1])),
            "P" => {
                let options = u32::from_str_radix(fields[1], 16).expect("hex options");
                pattern = String::from_utf8_lossy(&bytes(fields[2])).into_owned();
                code = Some(compile(&bytes(fields[2]), options, None).expect("a valid pattern"));
            }
            "S" => subject = bytes(fields[1]),
            "R" => {
                let code = code.as_ref().expect("a pattern before its results");
                let replacement = &replacements[fields[1].parse::<usize>().expect("a number")];
                let options = u32::from_str_radix(fields[2], 16).expect("hex options");
                let size = fields[3].parse::<usize>().expect("a size");
                let mut buffer = vec![0xcd; size];
                let mut length = 0;
                let rc = substitute(
                    code,
                    &subject,
                    0,
                    options,
                    None,
                    None,
                    replacement,
                    &mut buffer,
                    &mut length,
                );
                let passed = if length == PCRE2_UNSET {
                    "-".to_string()
                } else {
                    length.to_string()
                };
                let mut found = format!("R {} {options:x} {size} {rc} {passed}", fields[1]);
                if rc >= 0 {
                    found.push(' ');
                    found.push_str(&hex(&buffer[..length]));
                    assert_eq!(buffer[length], 0, "a zero ends the result");
                }
                checked += 1;
                if found != line {
                    wrong.push(format!(
                        "/{pattern}/ on {:?} with {:?}\n  original {line}\n  port     {found}",
                        String::from_utf8_lossy(&subject),
                        String::from_utf8_lossy(replacement),
                    ));
                }
            }
            _ => panic!("an unknown line: {line}"),
        }
    }

    assert!(checked > 10_000, "the corpus has {checked} substitutions");
    assert!(
        wrong.is_empty(),
        "{} of {checked} substitutions differ, the first ones:\n{}",
        wrong.len(),
        wrong[..wrong.len().min(8)].join("\n")
    );
}
