//! The length of the code that the first run of the code generator counts,
//! against the original in the three widths.
//!
//! `tests/original_lengths.txt`, written by `maint/original_lengths.py`,
//! has for each pattern of `tests/original_code.txt` the least
//! `max_pattern_compiled_length` with which the original compiles it. The
//! limit is the size of the block before the code plus the counted length,
//! so the port has to compile the pattern under that limit and refuse it
//! under one less.

use std::path::Path;

use pcre2_oxide::raw::{
    compile, CodeUnit, CompileContext, PCRE2_ERROR_PATTERN_COMPILED_SIZE_TOO_BIG, PCRE2_UTF,
};

fn bytes(hex: &str) -> Vec<u8> {
    if hex == "-" {
        return Vec::new();
    }
    (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).expect("hex digits"))
        .collect()
}

/// The code units of a pattern of the file, as the script makes them.
fn units<U: CodeUnit>(pattern: &[u8], options: u32) -> Vec<U> {
    if U::WIDTH == 8 || options & PCRE2_UTF == 0 {
        return pattern.iter().map(|&b| U::from_u32(u32::from(b))).collect();
    }
    let text = std::str::from_utf8(pattern).expect("UTF-8 where the file has a limit");
    if U::WIDTH == 16 {
        text.encode_utf16()
            .map(|u| U::from_u32(u32::from(u)))
            .collect()
    } else {
        text.chars().map(|c| U::from_u32(u32::from(c))).collect()
    }
}

/// What the port does with the limit of the original, or `None` when it
/// agrees.
fn check<U: CodeUnit>(pattern: &[u8], options: u32, least: usize) -> Option<String> {
    let units = units::<U>(pattern, options);
    let mut context = CompileContext::new();
    context.set_max_pattern_compiled_length(least);
    if let Err(error) = compile(&units, options, Some(&context)) {
        return Some(format!("error {} under the limit {least}", error.code));
    }
    if least == 0 {
        return None;
    }
    context.set_max_pattern_compiled_length(least - 1);
    match compile(&units, options, Some(&context)) {
        Ok(_) => Some(format!("compiles under the limit {}", least - 1)),
        Err(error) if error.code == PCRE2_ERROR_PATTERN_COMPILED_SIZE_TOO_BIG => None,
        Err(error) => Some(format!(
            "error {} under the limit {}",
            error.code,
            least - 1
        )),
    }
}

#[test]
fn the_first_run_counts_the_length_of_the_original_in_every_width() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let text = std::fs::read_to_string(root.join("tests/original_lengths.txt"))
        .expect("tests/original_lengths.txt");
    let mut checked = 0;
    let mut different = Vec::new();
    for line in text.lines() {
        let fields: Vec<&str> = line.split(' ').collect();
        let options = u32::from_str_radix(fields[0], 16).expect("hex options");
        let pattern = bytes(fields[1]);
        for (width, limit) in [8, 16, 32].into_iter().zip(&fields[2..5]) {
            let Ok(least) = limit.parse::<usize>() else {
                continue;
            };
            checked += 1;
            let problem = match width {
                8 => check::<u8>(&pattern, options, least),
                16 => check::<u16>(&pattern, options, least),
                _ => check::<u32>(&pattern, options, least),
            };
            if let Some(problem) = problem {
                different.push(format!(
                    "{width} bits, options {options:#x}, {:?}: {problem}",
                    String::from_utf8_lossy(&pattern)
                ));
            }
        }
    }
    assert!(checked > 11_000, "only {checked} limits");
    assert!(
        different.is_empty(),
        "{} of {checked} differ, the first:\n{}",
        different.len(),
        different[..different.len().min(10)].join("\n")
    );
}
