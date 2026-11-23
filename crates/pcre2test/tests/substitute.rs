//! Substitution against the results of the original.
//!
//! `tests/original_substitute.txt` has replacement strings of the test
//! files of the original and what the original makes of them for a few
//! patterns and subjects. The file is written by
//! `maint/original_substitute.py`, which describes its format.

use std::path::Path;

use pcre2_oxide::raw::{compile, substitute, Code, PCRE2_ERROR_NOMEMORY, PCRE2_UNSET};
use pcre2_oxide::{ErrorKind, Regex, RegexBuilder};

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

/// `Regex::substitute` on the cases of the corpus. A buffer that was too
/// small for the original is no case here, as the method grows its buffer.
#[test]
fn regex_substitute_gives_the_results_of_the_original() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let corpus = std::fs::read_to_string(root.join("tests/original_substitute.txt"))
        .expect("tests/original_substitute.txt, written by maint/original_substitute.py");

    let mut replacements: Vec<Vec<u8>> = Vec::new();
    let mut regex: Option<Regex> = None;
    let mut subject = Vec::new();
    let (mut checked, mut longer, mut shorter) = (0, 0, 0);
    let mut wrong = Vec::new();
    for line in corpus.lines() {
        let fields: Vec<&str> = line.split(' ').collect();
        match fields[0] {
            "T" => replacements.push(bytes(fields[1])),
            "P" => {
                let options = u32::from_str_radix(fields[1], 16).expect("hex options");
                regex = String::from_utf8(bytes(fields[2])).ok().map(|pattern| {
                    RegexBuilder::new()
                        .options(options)
                        .build(&pattern)
                        .expect("a valid pattern")
                });
            }
            "S" => subject = bytes(fields[1]),
            "R" => {
                let rc: i32 = fields[4].parse().expect("a return code");
                let Some(regex) = regex.as_ref().filter(|_| rc != PCRE2_ERROR_NOMEMORY) else {
                    continue;
                };
                let replacement = &replacements[fields[1].parse::<usize>().expect("a number")];
                let options = u32::from_str_radix(fields[2], 16).expect("hex options");
                let ours = regex.substitute(&subject, replacement, options);
                let fits = match &ours {
                    Ok(result) if rc >= 0 => {
                        // The first buffer has room for the subject and the
                        // replacement.
                        if result.len() > subject.len() + replacement.len() {
                            longer += 1;
                        } else {
                            shorter += 1;
                        }
                        *result == bytes(fields[6])
                    }
                    Err(error) if rc < 0 => {
                        error.code() == rc
                            && (fields[5] == "-"
                                || (error.kind() == ErrorKind::Substitute
                                    && error.offset().map(|at| at.to_string()).as_deref()
                                        == Some(fields[5])))
                    }
                    _ => false,
                };
                checked += 1;
                if !fits {
                    wrong.push(format!(
                        "/{}/ on {:?} with {:?}\n  original {line}\n  port     {ours:?}",
                        regex.as_str(),
                        String::from_utf8_lossy(&subject),
                        String::from_utf8_lossy(replacement),
                    ));
                }
            }
            _ => panic!("an unknown line: {line}"),
        }
    }

    println!("Regex::substitute: {checked} cases, {longer} longer than the first buffer");
    assert!(checked > 5_000, "the corpus has {checked} substitutions");
    assert!(
        longer > 100 && shorter > 100,
        "{longer} longer, {shorter} shorter"
    );
    assert!(
        wrong.is_empty(),
        "{} of {checked} substitutions differ, the first ones:\n{}",
        wrong.len(),
        wrong[..wrong.len().min(8)].join("\n")
    );
}
