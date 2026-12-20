//! The work limit, the function that stops a search and the memory of
//! failures, on the patterns and subjects of the test files of the original
//! in each width.

use std::path::Path;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;

use pcre2_oxide::raw::{
    compile, dfa_match, match_pattern, substitute, Code, CodeUnit, MatchContext, MatchData,
    PCRE2_ERROR_CANCELLED, PCRE2_ERROR_MATCHLIMIT, PCRE2_ERROR_PARTIAL, PCRE2_ERROR_TIMEOUT,
    PCRE2_ERROR_WORKLIMIT, PCRE2_UTF,
};

use crate::matching::bytes;

/// A pattern of the corpus with its subjects.
pub(super) struct Entry {
    pub options: u32,
    pub pattern: Vec<u8>,
    /// The match options, the start offset and the subject.
    pub searches: Vec<(u32, usize, Vec<u8>)>,
}

/// The patterns of a file that `maint/original_match.py` or
/// `maint/original_dfa.py` wrote.
pub(super) fn entries(file: &str) -> Vec<Entry> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let text = std::fs::read_to_string(root.join("tests").join(file)).expect("a corpus file");
    let mut entries: Vec<Entry> = Vec::new();
    for line in text.lines() {
        let fields: Vec<&str> = line.split(' ').collect();
        let options = || u32::from_str_radix(fields[1], 16).expect("hex options");
        match fields[0] {
            "P" => entries.push(Entry {
                options: options(),
                pattern: bytes(fields[2]),
                searches: Vec::new(),
            }),
            "S" => {
                let offset = fields[2].parse().expect("an offset");
                let entry = entries.last_mut().expect("a pattern before its subjects");
                entry.searches.push((options(), offset, bytes(fields[3])));
            }
            _ => {}
        }
    }
    assert!(entries.len() > 1_000, "{file} has {}", entries.len());
    entries
}

/// The text of the corpus in another width. The flag tells whether it is
/// UTF. Invalid UTF becomes one code unit for each byte.
pub(super) type Widen<U> = fn(&[u8], bool) -> Vec<U>;

pub(super) fn to_8(text: &[u8], _: bool) -> Vec<u8> {
    text.to_vec()
}

pub(super) fn to_16(text: &[u8], utf: bool) -> Vec<u16> {
    match std::str::from_utf8(text) {
        Ok(text) if utf => text.encode_utf16().collect(),
        _ => text.iter().map(|&unit| unit.into()).collect(),
    }
}

pub(super) fn to_32(text: &[u8], utf: bool) -> Vec<u32> {
    match std::str::from_utf8(text) {
        Ok(text) if utf => text.chars().map(u32::from).collect(),
        _ => text.iter().map(|&unit| unit.into()).collect(),
    }
}

/// What a search gives. The offsets are empty after an error.
#[derive(Debug, PartialEq)]
struct Found<U> {
    rc: i32,
    offsets: Vec<usize>,
    places: [usize; 3],
    mark: Option<Vec<U>>,
}

fn found<U: CodeUnit>(rc: i32, data: &MatchData<U>, code: &Code<U>) -> Found<U> {
    let (pairs, places) = match rc {
        PCRE2_ERROR_PARTIAL => (1, true),
        0 => (data.ovector_count() as usize, true),
        rc if rc > 0 => (rc as usize, true),
        _ => (0, false),
    };
    Found {
        rc,
        offsets: data.ovector()[..2 * pairs].to_vec(),
        places: match places {
            true => [data.startchar(), data.leftchar(), data.rightchar()],
            false => [0; 3],
        },
        mark: data.mark(code).map(<[U]>::to_vec),
    }
}

/// The match limit of all searches here. It ends the few heavy ones of the
/// corpus early, as each search runs many times.
const MATCH_LIMIT: u32 = 2_000;

fn context<U: CodeUnit>() -> MatchContext<U> {
    let mut context = MatchContext::default();
    context.set_match_limit(MATCH_LIMIT);
    context
}

/// A context with a work limit.
fn limited<U: CodeUnit>(limit: u64) -> MatchContext<U> {
    let mut context = context();
    context.set_work_limit(limit);
    context
}

/// A context with a function that gives `rc` from its call `last` on, and
/// the count of its calls.
fn stopping<U: CodeUnit>(last: u32, rc: i32) -> (MatchContext<U>, Arc<AtomicU32>) {
    let calls = Arc::new(AtomicU32::new(0));
    let seen = Arc::clone(&calls);
    let mut context = context();
    context.set_interrupt(Some(Arc::new(move || {
        match seen.fetch_add(1, Ordering::Relaxed) + 1 {
            call if call >= last => rc,
            _ => 0,
        }
    })));
    (context, calls)
}

/// Runs a search with every kind of work limit. Each limit below the work
/// of the search gives the error for it, and each other one gives the plain
/// result. `run` uses the same match data for all of its calls. `name` is
/// for the message of a failure.
fn check_limits<U: CodeUnit, R: PartialEq + std::fmt::Debug>(
    mut run: impl FnMut(&MatchContext<U>) -> R,
    rc: impl Fn(&R) -> i32,
    name: &dyn Fn() -> String,
) -> u64 {
    let plain = run(&context());
    let mut stops = |limit: u64| {
        let result = run(&limited(limit));
        let stopped = rc(&result) == PCRE2_ERROR_WORKLIMIT;
        assert!(
            stopped || result == plain,
            "{} with the work limit {limit}\n  gives {result:?}\n  and not {plain:?}",
            name()
        );
        stopped
    };
    let mut enough = 1;
    while stops(enough) {
        enough *= 2;
    }
    let mut low = 0;
    let mut least = enough;
    while low < least {
        let middle = (low + least) / 2;
        match stops(middle) {
            true => low = middle + 1,
            false => least = middle,
        }
    }
    for limit in (0..least.min(16)).chain(least.checked_sub(1)) {
        assert!(stops(limit), "{}: {limit} is below {least}", name());
    }
    for limit in [least, least + 1, 3 * least, 1 << 40] {
        assert!(!stops(limit), "{}: {limit} is from {least} on", name());
    }
    // No stopped search leaves anything behind for the next one.
    assert_eq!(
        run(&context()),
        plain,
        "{} after the stopped searches",
        name()
    );
    least
}

/// `kibibytes` are for the memory of failures, 0 for none.
fn check_matches<U: CodeUnit>(widen: Widen<U>, kibibytes: u32) {
    let mut checked = 0;
    let mut work = 0;
    for entry in entries("original_match.txt") {
        let utf = entry.options & PCRE2_UTF != 0;
        let Ok(code) = compile(&widen(&entry.pattern, utf), entry.options, None) else {
            continue;
        };
        let mut data = MatchData::from_pattern(&code);
        for (options, offset, subject) in &entry.searches {
            let subject = widen(subject, utf);
            work += check_limits(
                |context| {
                    let mut context = context.clone();
                    context.set_failure_memory(kibibytes);
                    context.set_failure_memory_start(0);
                    let context = Some(&context);
                    let rc = match_pattern(&code, &subject, *offset, *options, &mut data, context);
                    found(rc, &data, &code)
                },
                |found| found.rc,
                &|| describe(&entry, &subject),
            );
            checked += 1;
        }
    }
    assert!(checked > 25_000, "{checked} searches");
    assert!(work > 10 * checked, "{work} units of work");
}

fn describe<U: CodeUnit>(entry: &Entry, subject: &[U]) -> String {
    format!(
        "/{}/ with the options {:x} on {subject:?}",
        entry.pattern.escape_ascii(),
        entry.options
    )
}

#[test]
fn a_work_limit_changes_no_match_of_8_bits() {
    check_matches(to_8, 0);
}

#[test]
fn a_work_limit_changes_no_match_with_a_memory_of_failures() {
    check_matches(to_8, 64);
}

#[test]
fn a_work_limit_changes_no_match_of_16_bits() {
    check_matches(to_16, 0);
}

#[test]
fn a_work_limit_changes_no_match_of_32_bits() {
    check_matches(to_32, 0);
}

/// The memory of failures from the first frame on gives the plain results.
/// Only a match that reaches its match limit can come further. The matcher
/// looks at less of the subject, so the characters of the search on the left
/// and on the right can differ.
fn check_failure_memory<U: CodeUnit>(widen: Widen<U>) {
    let (mut checked, mut further) = (0, 0);
    let mut remembering = context();
    remembering.set_failure_memory(64);
    remembering.set_failure_memory_start(0);
    for entry in entries("original_match.txt") {
        let utf = entry.options & PCRE2_UTF != 0;
        let Ok(code) = compile(&widen(&entry.pattern, utf), entry.options, None) else {
            continue;
        };
        let mut data = MatchData::from_pattern(&code);
        for (options, offset, subject) in &entry.searches {
            let subject = widen(subject, utf);
            let mut run = |context: &MatchContext<U>| {
                let rc =
                    match_pattern(&code, &subject, *offset, *options, &mut data, Some(context));
                let mut found = found(rc, &data, &code);
                found.places[1..].fill(0);
                found
            };
            let (plain, other) = (run(&context()), run(&remembering));
            checked += 1;
            if plain == other {
                continue;
            }
            assert_eq!(
                plain.rc,
                PCRE2_ERROR_MATCHLIMIT,
                "{} gives {other:?} with the memory",
                describe(&entry, &subject)
            );
            further += 1;
        }
    }
    assert!(checked > 25_000, "{checked} searches");
    assert!(further > 0, "no search came further");
}

#[test]
fn a_memory_of_failures_changes_no_match_of_8_bits() {
    check_failure_memory(to_8);
}

#[test]
fn a_memory_of_failures_changes_no_match_of_16_bits() {
    check_failure_memory(to_16);
}

#[test]
fn a_memory_of_failures_changes_no_match_of_32_bits() {
    check_failure_memory(to_32);
}

fn check_dfa_matches<U: CodeUnit>(widen: Widen<U>) {
    let mut checked = 0;
    for entry in entries("original_dfa.txt") {
        let utf = entry.options & PCRE2_UTF != 0;
        let Ok(code) = compile(&widen(&entry.pattern, utf), entry.options, None) else {
            continue;
        };
        let mut data = MatchData::from_pattern(&code);
        // A restart after a partial match goes on from the workspace.
        let mut workspace = [0; 1_000];
        for (options, offset, subject) in &entry.searches {
            let subject = widen(subject, utf);
            let before = workspace;
            check_limits(
                |context| {
                    workspace = before;
                    let rc = dfa_match(
                        &code,
                        &subject,
                        *offset,
                        *options,
                        &mut data,
                        Some(context),
                        &mut workspace,
                    );
                    found(rc, &data, &code)
                },
                |found| found.rc,
                &|| describe(&entry, &subject),
            );
            checked += 1;
        }
    }
    assert!(checked > 15_000, "{checked} searches");
}

#[test]
fn a_work_limit_changes_no_dfa_match() {
    check_dfa_matches(to_8);
    check_dfa_matches(to_16);
    check_dfa_matches(to_32);
}

/// Long subjects reach the calls of the function. A search that it stops at
/// any of its calls gives the error for that, and never a result.
fn check_stops<U: CodeUnit>(widen: Widen<U>, first: usize) {
    // Enough work for a few calls.
    const WORK: u64 = 15_000;
    let mut looked = 0;
    // The widths share the patterns, as each one runs for long.
    for entry in entries("original_match.txt").iter().skip(first).step_by(3) {
        let utf = entry.options & PCRE2_UTF != 0;
        let Ok(code) = compile(&widen(&entry.pattern, utf), entry.options, None) else {
            continue;
        };
        let Some((_, _, subject)) = entry.searches.iter().max_by_key(|search| search.2.len())
        else {
            continue;
        };
        let subject = widen(subject, utf);
        let subject = subject.repeat(6_000 / subject.len().max(1));
        let mut data = MatchData::from_pattern(&code);
        let mut run = |last, rc| {
            let (mut context, calls) = stopping(last, rc);
            context.set_work_limit(WORK);
            let rc = match_pattern(&code, &subject, 0, 0, &mut data, Some(&context));
            (found(rc, &data, &code), calls.load(Ordering::Relaxed))
        };
        let (full, count) = run(u32::MAX, 0);
        let mut context = context();
        context.set_work_limit(WORK);
        let mut other = MatchData::from_pattern(&code);
        let rc = match_pattern(&code, &subject, 0, 0, &mut other, Some(&context));
        let name = || describe(entry, &subject[..subject.len().min(40)]);
        assert_eq!(full, found(rc, &other, &code), "{}", name());
        if count == 0 {
            continue;
        }
        looked += 1;
        for last in [1, count / 2 + 1, count] {
            for (given, want) in [
                (PCRE2_ERROR_TIMEOUT, PCRE2_ERROR_TIMEOUT),
                (1, PCRE2_ERROR_CANCELLED),
            ] {
                let (stopped, calls) = run(last, given);
                assert_eq!((stopped.rc, calls), (want, last), "{}", name());
            }
        }
        assert_eq!(run(u32::MAX, 0), (full, count), "{}", name());
    }
    assert!(looked > 200, "{looked} searches called the function");
}

#[test]
fn a_stop_at_any_look_is_an_error_and_no_result() {
    check_stops(to_8, 0);
    check_stops(to_16, 1);
    check_stops(to_32, 2);
}

#[test]
fn a_work_limit_changes_no_substitution() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let text =
        std::fs::read_to_string(root.join("tests/original_substitute.txt")).expect("a corpus file");
    let mut replacements = Vec::new();
    let mut code = None;
    let mut subject = Vec::new();
    let mut checked = 0;
    for line in text.lines() {
        let fields: Vec<&str> = line.split(' ').collect();
        let hex = |i: usize| u32::from_str_radix(fields[i], 16).expect("hex options");
        match fields[0] {
            "T" => replacements.push(bytes(fields[1])),
            "P" => code = Some(compile(&bytes(fields[2]), hex(1), None).expect("a pattern")),
            "S" => subject = bytes(fields[1]),
            _ => {
                let code = code.as_ref().expect("a pattern before its results");
                let replacement = &replacements[fields[1].parse::<usize>().expect("a number")];
                let size = fields[3].parse::<usize>().expect("a size");
                check_limits(
                    |context| {
                        let mut buffer = vec![0; size];
                        let mut length = 0;
                        let rc = substitute(
                            code,
                            &subject,
                            0,
                            hex(2),
                            None,
                            Some(context),
                            replacement,
                            &mut buffer,
                            &mut length,
                        );
                        if rc >= 0 {
                            buffer.truncate(length);
                        } else {
                            buffer.clear();
                        }
                        (rc, length, buffer)
                    },
                    |result| result.0,
                    &|| line.to_string(),
                );
                checked += 1;
            }
        }
    }
    assert!(checked > 10_000, "{checked} substitutions");
}
