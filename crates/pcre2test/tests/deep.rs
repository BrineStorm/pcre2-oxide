//! Deep patterns against the original, on a small stack.
//!
//! `tests/original_deep.txt` has patterns in which the passes after the
//! parser go deep, each with what the original compiles it to with its
//! default optimizations, in the three widths without options and in UTF
//! mode. In the original these passes are functions that
//! call themselves, and the port keeps their levels in arrays that it adds
//! as the depth grows. The patterns need several arrays, and two pairs of
//! them are at the two sides of a limit that the original counts over the
//! whole pass. The file is written by `maint/original_deep.py`, which
//! describes its format.

use std::collections::BTreeMap;
use std::path::Path;

use pcre2_oxide::raw::{compile, CodeUnit, PCRE2_UTF};

/// The flag of a pattern with a map of the code units that can start a
/// match.
const FIRSTMAPSET: u32 = 0x0000_0040;

/// The count of patterns in each width and options, three widths without
/// options and in UTF mode.
const PATTERNS_IN_A_GROUP: usize = 33;

/// The stack of the thread that compiles a pattern. The original compiles
/// every pattern of the file on a thread with half of it. An unoptimized
/// build takes about twice the stack of an optimized one, and on Windows
/// the handler of a stack overflow has 20 KiB of the stack of a thread for
/// itself. A pass that sets up all arrays of its list at once does not fit.
const STACK_SIZE: usize = 128 << 10;

fn hex(data: &[u8]) -> String {
    data.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// The FNV-1a hash of 64 bits, which the file gives for the code of 16
/// and 32 bits.
fn fnv1a(data: &[u8]) -> u64 {
    data.iter().fold(0xcbf2_9ce4_8422_2325, |hash, &byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
    })
}

/// What the port gives for a pattern of 8-bit text in a width, in the form
/// of the file.
fn result_of<U: CodeUnit>(options: u32, pattern: &[u8]) -> String {
    let units: Vec<U> = pattern.iter().map(|&c| U::from_u32(c.into())).collect();
    match compile(&units, options, None) {
        Err(error) => format!("E {} {}", error.code, error.offset),
        Ok(code) => {
            let re = code.real_code();
            let bytes: Vec<u8> = re
                .code
                .iter()
                .flat_map(|unit| unit.to_u32().to_le_bytes()[..U::WIDTH as usize / 8].to_vec())
                .collect();
            let code = if U::WIDTH == 8 {
                hex(&bytes)
            } else {
                format!("{}:{:016x}", bytes.len(), fnv1a(&bytes))
            };
            let bitmap = if re.flags & FIRSTMAPSET != 0 {
                hex(&re.start_bitmap)
            } else {
                "-".to_string()
            };
            format!(
                "C {:08x} {:08x} {} {} {} {} {:x} {:x} {bitmap} {code}",
                re.flags,
                re.overall_options,
                re.top_bracket,
                re.top_backref,
                re.max_lookbehind,
                re.minlength,
                re.first_codeunit,
                re.last_codeunit,
            )
        }
    }
}

#[test]
#[cfg_attr(target_endian = "big", ignore = "the record has little-endian code")]
fn deep_patterns_compile_on_a_small_stack_as_in_the_original() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let text = std::fs::read_to_string(root.join("tests/original_deep.txt"))
        .expect("tests/original_deep.txt is missing");

    let mut same = 0;
    let mut different = Vec::new();
    let mut groups = BTreeMap::new();
    for line in text.lines() {
        let (width, rest) = line.split_once(' ').expect("a width");
        let (options, rest) = rest.split_once(' ').expect("options");
        let (pattern, result) = rest.split_once(' ').expect("a pattern");
        let options = u32::from_str_radix(options, 16).expect("hex options");
        assert!(
            matches!(width, "8" | "16" | "32"),
            "a width of {width} bits"
        );
        *groups.entry((width, options)).or_insert(0) += 1;
        let pattern: Vec<u8> = (0..pattern.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&pattern[i..i + 2], 16).expect("hex digits"))
            .collect();

        let ours = std::thread::scope(|scope| {
            std::thread::Builder::new()
                .stack_size(STACK_SIZE)
                .spawn_scoped(scope, || match width {
                    "8" => result_of::<u8>(options, &pattern),
                    "16" => result_of::<u16>(options, &pattern),
                    _ => result_of::<u32>(options, &pattern),
                })
                .expect("a thread")
                .join()
                .expect("no panic")
        });
        if ours == result {
            same += 1;
        } else {
            // The lines are long, so the place of the first difference
            // tells more than the lines.
            let at = ours
                .bytes()
                .zip(result.bytes())
                .position(|(ours, theirs)| ours != theirs)
                .unwrap_or(ours.len().min(result.len()));
            let part =
                |text: &str| text[at.saturating_sub(40)..text.len().min(at + 40)].to_string();
            different.push(format!(
                "a pattern of {} bytes in {width} bits, options {options:x}, that starts with {:?} differs at {at}\n  ours:   {}\n  theirs: {}",
                pattern.len(),
                String::from_utf8_lossy(&pattern[..pattern.len().min(40)]),
                part(&ours),
                part(result)
            ));
        }
    }

    println!(
        "original deep: {same} of {} patterns are the same",
        same + different.len()
    );
    let expected: BTreeMap<_, _> = ["8", "16", "32"]
        .into_iter()
        .flat_map(|width| [(width, 0), (width, PCRE2_UTF)])
        .map(|group| (group, PATTERNS_IN_A_GROUP))
        .collect();
    assert_eq!(groups, expected, "patterns in each width and options");
    assert!(
        different.is_empty(),
        "{} patterns differ, the first ones:\n{}",
        different.len(),
        different[..different.len().min(5)].join("\n")
    );
}
