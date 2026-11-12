//! The matching engine against the results of the original.
//!
//! `tests/original_match.txt` has patterns of the test files of the
//! original, each with the code that the original compiles it to and with
//! what the original finds in its subjects. The file is written by
//! `maint/original_match.py`, which describes its format. The engine runs
//! on the code of the original, so it is checked apart from the compiler.

use std::path::Path;

use pcre2_rs::internal::{RealCode, DEFAULT_TABLES, ERROR_MATCH_NOT_IMPLEMENTED};
use pcre2_rs::{
    match_pattern, Code, MatchContext, MatchData, PCRE2_ERROR_DEPTHLIMIT, PCRE2_ERROR_MATCHLIMIT,
    PCRE2_ERROR_PARTIAL, PCRE2_UNSET,
};

/// The most matches that may need parts of the engine that are absent so
/// far, the extended classes and the repeats of properties and of
/// character types in UTF mode. The number only goes down.
const MOST_ABSENT: usize = 6116;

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

/// The compiled pattern of a C line.
fn code_of(line: &str) -> Code {
    let fields: Vec<&str> = line.split(' ').collect();
    let flag = |i: usize| u32::from_str_radix(fields[i], 16).expect("a hex field");
    let count = |i: usize| fields[i].parse::<u16>().expect("a number");
    Code::from_real_code(RealCode {
        tables: &DEFAULT_TABLES,
        start_bitmap: bytes(fields[18]).try_into().expect("a bitmap of 32 bytes"),
        compile_options: 0,
        overall_options: flag(2),
        extra_options: flag(3),
        flags: flag(1),
        limit_heap: flag(5),
        limit_match: flag(6),
        limit_depth: flag(7),
        first_codeunit: flag(8),
        last_codeunit: flag(9),
        newline_convention: count(10),
        bsr_convention: count(11),
        max_lookbehind: count(12),
        minlength: count(13),
        top_bracket: count(14),
        top_backref: count(15),
        name_entry_size: count(16),
        name_count: count(17),
        optimization_flags: flag(4),
        name_table: bytes(fields[19]),
        code: bytes(fields[20]),
    })
}

/// A match of the port, as the return code and an R line.
fn run(
    code: &Code,
    subject: &[u8],
    options: u32,
    offset: usize,
    context: Option<&MatchContext>,
) -> (i32, String) {
    let mut data = MatchData::from_pattern(code);
    let rc = match_pattern(code, subject, offset, options, &mut data, context);
    let mark = data.mark().map_or("-".to_string(), hex);
    if rc < 0 && rc != PCRE2_ERROR_PARTIAL {
        return (rc, format!("R {rc} {mark}"));
    }
    let pairs = if rc > 0 { rc as usize } else { 1 };
    let offsets: Vec<String> = data.ovector()[..2 * pairs]
        .iter()
        .map(|&offset| {
            if offset == PCRE2_UNSET {
                "-".to_string()
            } else {
                offset.to_string()
            }
        })
        .collect();
    let line = format!(
        "R {rc} {} {} {} {} {mark}",
        offsets.join(" "),
        data.startchar(),
        data.leftchar(),
        data.rightchar()
    );
    (rc, line)
}

/// A match with a match limit and a depth limit.
fn limited(code: &Code, subject: &[u8], match_limit: u32, depth_limit: u32) -> (i32, String) {
    let mut context = MatchContext::new();
    context.set_match_limit(match_limit);
    context.set_depth_limit(depth_limit);
    run(code, subject, 0, 0, Some(&context))
}

#[test]
fn matches_are_the_matches_of_the_original() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let text = std::fs::read_to_string(root.join("tests/original_match.txt"))
        .expect("tests/original_match.txt is missing");

    let mut same = 0;
    let mut absent = 0;
    let mut different = Vec::new();
    let mut pattern = String::new();
    let mut code = None;
    let mut lines = text.lines().peekable();
    while let Some(line) = lines.next() {
        match &line[..1] {
            "P" => pattern = line.to_string(),
            "C" => code = Some(code_of(line)),
            "S" => {
                let code = code.as_ref().expect("a C line before an S line");
                let fields: Vec<&str> = line.split(' ').collect();
                let options = u32::from_str_radix(fields[1], 16).expect("hex options");
                let offset = fields[2].parse().expect("an offset");
                let subject = bytes(fields[3]);
                let expected = lines.next().expect("an R line after an S line");
                let limits = lines.next_if(|next| next.starts_with('K'));

                let (rc, ours) = run(code, &subject, options, offset, None);
                if rc == ERROR_MATCH_NOT_IMPLEMENTED {
                    absent += 1;
                    continue;
                }
                let mut problem = (ours != expected).then(|| format!("ours: {ours}"));

                // The least limits of the original give the same result,
                // and one less fails. So the count and the depth of the
                // frames are the same.
                if let Some(limits) = limits.filter(|_| problem.is_none()) {
                    let fields: Vec<&str> = limits.split(' ').collect();
                    if fields[1] != "-" {
                        let least_match: u32 = fields[1].parse().expect("a limit");
                        let least_depth: u32 = fields[2].parse().expect("a limit");
                        // A least limit of zero has nothing below it. The
                        // match did not run.
                        let checks = [
                            Some((least_match, u32::MAX, Ok(&ours))),
                            least_match
                                .checked_sub(1)
                                .map(|limit| (limit, u32::MAX, Err(PCRE2_ERROR_MATCHLIMIT))),
                            Some((u32::MAX, least_depth, Ok(&ours))),
                            least_depth
                                .checked_sub(1)
                                .map(|limit| (u32::MAX, limit, Err(PCRE2_ERROR_DEPTHLIMIT))),
                        ];
                        for (match_limit, depth_limit, want) in checks.into_iter().flatten() {
                            let (rc, got) = limited(code, &subject, match_limit, depth_limit);
                            let fits = match want {
                                Ok(line) => got == *line,
                                Err(code) => rc == code,
                            };
                            if !fits {
                                problem = Some(format!(
                                    "with match limit {match_limit} and depth limit \
                                     {depth_limit}, ours: {got}, theirs: {want:?}"
                                ));
                                break;
                            }
                        }
                    }
                }

                match problem {
                    None => same += 1,
                    Some(problem) => different.push(format!(
                        "{pattern}\n  {line}\n  theirs: {expected}\n  {problem}"
                    )),
                }
            }
            _ => panic!("an unknown line: {line}"),
        }
    }

    println!(
        "original matches: {same} of {} are the same, {absent} need absent parts",
        same + absent + different.len()
    );
    assert!(
        different.is_empty(),
        "{} matches differ, the first ones:\n{}",
        different.len(),
        different[..different.len().min(5)].join("\n")
    );
    // A part that the engine lost would only count as absent, so the count
    // must not grow.
    assert!(
        absent <= MOST_ABSENT,
        "{absent} matches need absent parts, more than {MOST_ABSENT}"
    );
}
