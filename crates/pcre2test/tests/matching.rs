//! The matching engine against the results of the original.
//!
//! `tests/original_match.txt` has patterns of the test files of the
//! original, each with the code that the original compiles it to and with
//! what the original finds in its subjects. The file is written by
//! `maint/original_match.py`, which describes its format. The engine runs
//! on the code of the original, so it is checked apart from the compiler.

use std::path::Path;

use pcre2_oxide::raw::internal::{Header, DEFAULT_TABLES};
use pcre2_oxide::raw::Tables;
use pcre2_oxide::raw::{
    match_pattern, next_match, Code, MatchContext, MatchData, PCRE2_ERROR_DEPTHLIMIT,
    PCRE2_ERROR_MATCHLIMIT, PCRE2_ERROR_NOMATCH, PCRE2_ERROR_PARTIAL, PCRE2_UNSET,
};
use pcre2_oxide::{Regex, RegexBuilder};

pub(crate) fn bytes(hex: &str) -> Vec<u8> {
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
pub(crate) fn code_of(line: &str) -> Code {
    let fields: Vec<&str> = line.split(' ').collect();
    let flag = |i: usize| u32::from_str_radix(fields[i], 16).expect("a hex field");
    let count = |i: usize| fields[i].parse::<u16>().expect("a number");
    let names_and_lists = bytes(fields[19]);
    let names = usize::from(count(16)) * usize::from(count(17));
    let header = Header {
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
        ..Header::default()
    };
    // The bytes before the code are the names and then the lists.
    Code::from_parts(
        header,
        Tables::Static(&DEFAULT_TABLES),
        &names_and_lists[..names],
        &names_and_lists[names..],
        &bytes(fields[20]),
    )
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
    let mark = data.mark(code).map_or("-".to_string(), hex);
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
#[cfg_attr(target_endian = "big", ignore = "the record has little-endian code")]
fn matches_are_the_matches_of_the_original() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let text = std::fs::read_to_string(root.join("tests/original_match.txt"))
        .expect("tests/original_match.txt is missing");

    let mut same = 0;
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

                let (_, ours) = run(code, &subject, options, offset, None);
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
        "original matches: {same} of {} are the same",
        same + different.len()
    );
    assert!(
        different.is_empty(),
        "{} matches differ, the first ones:\n{}",
        different.len(),
        different[..different.len().min(5)].join("\n")
    );
}

/// The matches of a global search on the code of the original, with the
/// error that ends it, if any.
fn global(code: &Code, subject: &[u8]) -> Vec<Result<(usize, usize), i32>> {
    let mut data = MatchData::from_pattern(code);
    let mut found = Vec::new();
    let (mut offset, mut options) = (0, 0);
    loop {
        let rc = match_pattern(code, subject, offset, options, &mut data, None);
        if rc < 0 {
            if rc != PCRE2_ERROR_NOMATCH {
                found.push(Err(rc));
            }
            return found;
        }
        found.push(Ok((data.ovector()[0], data.ovector()[1])));
        match next_match(&data, code, subject) {
            Some(next) => (offset, options) = next,
            None => return found,
        }
    }
}

#[test]
#[cfg_attr(target_endian = "big", ignore = "the record has little-endian code")]
fn find_iter_gives_the_matches_of_a_global_search() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let text = std::fs::read_to_string(root.join("tests/original_match.txt"))
        .expect("tests/original_match.txt is missing");

    let (mut checked, mut matches) = (0, 0);
    let mut different = Vec::new();
    let mut pattern: Option<(String, u32)> = None;
    let mut blocks: Option<(Regex, Code)> = None;
    for line in text.lines() {
        let fields: Vec<&str> = line.split(' ').collect();
        match fields[0] {
            "P" => {
                let options = u32::from_str_radix(fields[1], 16).expect("hex options");
                pattern = String::from_utf8(bytes(fields[2]))
                    .ok()
                    .map(|text| (text, options));
                blocks = None;
            }
            // The first code of a pattern has the default optimizations.
            "C" if blocks.is_none() => {
                let Some((text, options)) = &pattern else {
                    continue;
                };
                let extra = u32::from_str_radix(fields[3], 16).expect("hex options");
                blocks = RegexBuilder::new()
                    .options(*options)
                    .extra_options(extra)
                    .build(text)
                    .ok()
                    .map(|regex| (regex, code_of(line)));
            }
            "S" if fields[1] == "0" && fields[2] == "0" => {
                let Some((regex, code)) = &blocks else {
                    continue;
                };
                let subject = bytes(fields[3]);
                let theirs = global(code, &subject);
                let ours: Vec<_> = regex
                    .find_iter(&subject)
                    .map(|found| found.map(|m| (m.start(), m.end())).map_err(|e| e.code()))
                    .collect();
                checked += 1;
                matches += theirs.len();
                if ours != theirs {
                    different.push(format!(
                        "/{}/ on {:?}\n  theirs {theirs:?}\n  ours   {ours:?}",
                        regex.as_str(),
                        String::from_utf8_lossy(&subject)
                    ));
                }
            }
            _ => {}
        }
    }

    println!("global searches: {checked} subjects, {matches} matches");
    assert!(checked > 2_000, "{checked} subjects");
    assert!(matches > 5_000, "{matches} matches");
    assert!(
        different.is_empty(),
        "{} of {checked} subjects differ, the first ones:\n{}",
        different.len(),
        different[..different.len().min(5)].join("\n")
    );
}
