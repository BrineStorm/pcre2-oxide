//! The DFA matcher against the results of the original.
//!
//! `tests/original_dfa.txt` has patterns of the DFA test files of the
//! original, each with the code that the original compiles it to and with
//! what its DFA matcher finds in their subjects. The file is written by
//! `maint/original_dfa.py`, which describes its format. The matcher runs
//! on the code of the original, so it is checked apart from the compiler.

use std::path::Path;

use pcre2_oxide::raw::{
    dfa_match, Code, MatchContext, MatchData, PCRE2_ERROR_DEPTHLIMIT, PCRE2_ERROR_HEAPLIMIT,
    PCRE2_ERROR_MATCHLIMIT, PCRE2_ERROR_PARTIAL,
};

use crate::matching::{bytes, code_of};

/// The size of the workspace and the pairs of the vector of offsets that
/// the record was made with.
const WORKSPACE: usize = 1000;
const PAIRS: u32 = 10;

/// A DFA match of the port, as the return code and an R line.
fn run(
    code: &Code,
    subject: &[u8],
    options: u32,
    offset: usize,
    workspace: &mut [i32],
    context: Option<&MatchContext>,
) -> (i32, String) {
    let mut data = MatchData::new(PAIRS);
    let rc = dfa_match(
        code, subject, offset, options, &mut data, context, workspace,
    );
    let pairs = match rc {
        PCRE2_ERROR_PARTIAL => 1,
        0 => PAIRS as usize,
        rc if rc > 0 => rc as usize,
        _ => return (rc, format!("R {rc}")),
    };
    let offsets: Vec<String> = data.ovector()[..2 * pairs]
        .iter()
        .map(usize::to_string)
        .collect();
    let line = format!(
        "R {rc} {} {} {} {}",
        offsets.join(" "),
        data.startchar(),
        data.leftchar(),
        data.rightchar()
    );
    (rc, line)
}

/// A DFA match with a match limit, a depth limit and a heap limit, in a
/// workspace of its own.
fn limited(code: &Code, subject: &[u8], limits: [u32; 3]) -> (i32, String) {
    let mut context = MatchContext::new();
    context.set_match_limit(limits[0]);
    context.set_depth_limit(limits[1]);
    context.set_heap_limit(limits[2]);
    run(code, subject, 0, 0, &mut [0; WORKSPACE], Some(&context))
}

#[test]
#[cfg_attr(target_endian = "big", ignore = "the record has little-endian code")]
fn dfa_matches_are_the_matches_of_the_original() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let text = std::fs::read_to_string(root.join("tests/original_dfa.txt"))
        .expect("tests/original_dfa.txt is missing");

    let mut same = 0;
    let mut different = Vec::new();
    let mut pattern = String::new();
    let mut code = None;
    // The matches of a pattern share a workspace, which a restart after a
    // partial match goes on from.
    let mut workspace = [0; WORKSPACE];
    let mut lines = text.lines().peekable();
    while let Some(line) = lines.next() {
        match &line[..1] {
            "P" => pattern = line.to_string(),
            "C" => {
                code = Some(code_of(line));
                workspace = [0; WORKSPACE];
            }
            "S" => {
                let code = code.as_ref().expect("a C line before an S line");
                let fields: Vec<&str> = line.split(' ').collect();
                let options = u32::from_str_radix(fields[1], 16).expect("hex options");
                let offset = fields[2].parse().expect("an offset");
                let subject = bytes(fields[3]);
                let expected = lines.next().expect("an R line after an S line");
                let limits = lines.next_if(|next| next.starts_with('K'));

                let (_, ours) = run(code, &subject, options, offset, &mut workspace, None);
                let mut problem = (ours != expected).then(|| format!("ours: {ours}"));

                // The least limits of the original give the same result,
                // and one less fails. So the count and the depth of the
                // calls of the internal function and the memory for them
                // are the same.
                if let Some(limits) = limits.filter(|_| problem.is_none()) {
                    let fields: Vec<&str> = limits.split(' ').collect();
                    let errors = [
                        PCRE2_ERROR_MATCHLIMIT,
                        PCRE2_ERROR_DEPTHLIMIT,
                        PCRE2_ERROR_HEAPLIMIT,
                    ];
                    for (which, error) in errors.into_iter().enumerate() {
                        if fields[1] == "-" || problem.is_some() {
                            break;
                        }
                        let least: u32 = fields[1 + which].parse().expect("a limit");
                        let mut limits = [u32::MAX; 3];
                        limits[which] = least;
                        let (_, got) = limited(code, &subject, limits);
                        if got != ours {
                            problem = Some(format!("with the limits {limits:?}, ours: {got}"));
                        }
                        // A least limit of zero has nothing below it.
                        if let Some(less) = least.checked_sub(1) {
                            limits[which] = less;
                            let (rc, got) = limited(code, &subject, limits);
                            if rc != error {
                                problem = Some(format!(
                                    "with the limits {limits:?}, ours: {got}, theirs: {error}"
                                ));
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
        "original DFA matches: {same} of {} are the same",
        same + different.len()
    );
    assert!(
        different.is_empty(),
        "{} DFA matches differ, the first ones:\n{}",
        different.len(),
        different[..different.len().min(8)].join("\n")
    );
}
