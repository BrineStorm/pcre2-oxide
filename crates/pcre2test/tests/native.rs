//! The program of a pattern for native code, and the hook that runs it.
//!
//! The programs are made from the patterns of the test files of the
//! original in `tests/original_code.txt`. A test `Native` stands for the
//! code of a generator to check where `pcre2_match()` calls it.

use std::path::Path;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

use pcre2_oxide::raw::internal::{
    Attempt, Inst, Item, Native, NativeCode, Program, NATIVE_MATCH, NATIVE_NOMATCH, NONE,
};
use pcre2_oxide::raw::{
    compile, match_pattern, Code, MatchContext, MatchData, PCRE2_ANCHORED, PCRE2_CASELESS,
    PCRE2_ERROR_BADUTFOFFSET, PCRE2_ERROR_HEAPLIMIT, PCRE2_ERROR_MATCHLIMIT, PCRE2_ERROR_NOMATCH,
    PCRE2_ERROR_PARTIAL, PCRE2_ERROR_UTF8_ERR21, PCRE2_FIRSTLINE, PCRE2_MATCH_INVALID_UTF,
    PCRE2_NOTEMPTY_ATSTART, PCRE2_NO_JIT, PCRE2_NO_START_OPTIMIZE, PCRE2_NO_UTF_CHECK,
    PCRE2_PARTIAL_HARD, PCRE2_UNSET, PCRE2_UTF,
};

use crate::matching::bytes;

/// Checks the links of a program: each one is an instruction of the kind
/// that it names.
fn check_links(prog: &Program) -> Result<(), String> {
    let insts = prog.insts();
    let at = |i: u32| insts.get(i as usize).copied();
    let is_alt = |i: u32| i == NONE || matches!(at(i), Some(Inst::Alt { .. }));
    let is_bra = |i: u32| {
        matches!(
            at(i),
            Some(Inst::OuterBra { .. } | Inst::Bra { .. } | Inst::Group { .. })
        )
    };
    if insts.last() != Some(&Inst::End) || !matches!(insts.first(), Some(Inst::OuterBra { .. })) {
        return Err("no OuterBra first or End last".into());
    }
    for (i, inst) in insts.iter().enumerate() {
        let ok = match *inst {
            Inst::OuterBra { next } | Inst::Bra { next } | Inst::Group { next } => is_alt(next),
            Inst::Alt { ket, next } => is_alt(next) && matches!(at(ket), Some(Inst::Ket { .. })),
            Inst::Ket { bra, .. } => is_bra(bra) && (bra as usize) < i,
            Inst::Look { end, .. } => (end as usize) > i && at(end) == Some(Inst::LookEnd),
            Inst::BraZero { after } | Inst::BraMinZero { after } | Inst::SkipZero { after } => {
                is_bra(i as u32 + 1) && (after as usize) > i && at(after).is_some()
            }
            Inst::One(Item::Class(c))
            | Inst::Rep {
                item: Item::Class(c),
                ..
            } => usize::from(c) < prog.classes().len(),
            Inst::Rep { min, max, .. } => min <= max,
            _ => true,
        };
        if !ok {
            return Err(format!("{i}: {inst:?}"));
        }
    }
    Ok(())
}

#[test]
fn programs_of_the_test_patterns_link_up() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let text = std::fs::read_to_string(root.join("tests/original_code.txt")).expect("the corpus");
    let (mut programs, mut bad) = (0, Vec::new());
    for line in text.lines() {
        let mut fields = line.split(' ');
        let options = u32::from_str_radix(fields.next().unwrap(), 16).unwrap();
        let pattern = bytes(fields.next().unwrap());
        let Ok(code) = compile(&pattern, options, None) else {
            continue;
        };
        if let Some(prog) = Program::build(&code.real_code()) {
            programs += 1;
            if let Err(e) = check_links(&prog) {
                bad.push(format!("{:?}: {e}", String::from_utf8_lossy(&pattern)));
            }
        }
    }
    assert!(bad.is_empty(), "{}", bad[..bad.len().min(5)].join("\n"));
    // A change that leaves most patterns without a program shows here.
    assert!(programs > 1000, "only {programs} programs");
}

/// A pattern of plain characters, which the test matches by itself and
/// sets the captures that `captures` names to the first character.
struct Literal {
    text: Vec<u8>,
    captures: usize,
    calls: Arc<AtomicU32>,
}

impl Native for Literal {
    fn attempt(&self, at: &mut Attempt<'_>) -> i32 {
        self.calls.fetch_add(1, Ordering::Relaxed);
        if at.calls >= at.match_limit {
            return PCRE2_ERROR_MATCHLIMIT;
        }
        at.calls += 1;
        if !at.subject[at.start..].starts_with(&self.text) {
            return NATIVE_NOMATCH;
        }
        let words = at.frames.words();
        for pair in words[..at.base].chunks_mut(2).take(self.captures) {
            pair[0].set_whole(at.start);
            pair[1].set_whole(at.start + 1);
        }
        at.end = at.start + self.text.len();
        at.otop = 2 * self.captures;
        NATIVE_MATCH
    }
}

fn with_literal(
    pattern: &str,
    options: u32,
    text: &str,
    captures: usize,
) -> (Code, Arc<AtomicU32>) {
    let code = compile(pattern.as_bytes(), options, None).unwrap();
    let prog = Program::build(&code.real_code()).unwrap();
    let calls = Arc::new(AtomicU32::new(0));
    let native = Literal {
        text: text.into(),
        captures,
        calls: calls.clone(),
    };
    assert!(code.set_native(NativeCode::new(&prog, Box::new(native))));
    (code, calls)
}

#[test]
fn a_match_runs_its_tries_in_the_native_code() {
    let (code, calls) = with_literal("(a)(b)?c|x", 0, "ac", 1);
    let mut data = MatchData::from_pattern(&code);
    assert_eq!(match_pattern(&code, b"zzac", 0, 0, &mut data, None), 2);
    assert_eq!(data.ovector()[..6], [2, 4, 2, 3, PCRE2_UNSET, PCRE2_UNSET]);
    // The start optimizations skip "zz", so one try ran.
    assert_eq!(calls.load(Ordering::Relaxed), 1);
    assert_eq!(
        match_pattern(&code, b"zz", 0, 0, &mut data, None),
        PCRE2_ERROR_NOMATCH
    );
}

#[test]
fn a_plain_match_calls_the_native_code_where_the_pattern_starts() {
    // The starts at "za" and "zo" fail on the characters of the pattern.
    let (code, calls) = with_literal("zeb", 0, "zeb", 0);
    let mut data = MatchData::from_pattern(&code);
    let rc = match_pattern(&code, b"zazozeb", 0, 0, &mut data, None);
    assert_eq!((rc, calls.load(Ordering::Relaxed)), (1, 1));
    assert_eq!(data.ovector()[..2], [4, 7]);
    // A caseless character matches its other case.
    let (code, calls) = with_literal("zeb", PCRE2_CASELESS, "ZEB", 0);
    let rc = match_pattern(&code, b"zaZEB", 0, 0, &mut data, None);
    assert_eq!((rc, calls.load(Ordering::Relaxed)), (1, 1));
    // Under a match limit of one each start goes to the native code.
    let (code, calls) = with_literal("zeb", 0, "zeb", 0);
    let mut context = MatchContext::new();
    context.set_match_limit(1);
    let rc = match_pattern(&code, b"zazozeb", 0, 0, &mut data, Some(&context));
    assert_eq!((rc, calls.load(Ordering::Relaxed)), (1, 3));
}

/// Notes the starts that each call may try, and tries none of them.
struct Starts(Arc<Mutex<Vec<(usize, usize)>>>);

impl Native for Starts {
    fn attempt(&self, at: &mut Attempt<'_>) -> i32 {
        self.0.lock().unwrap().push((at.start, at.last_start));
        at.start = at.last_start;
        NATIVE_NOMATCH
    }
}

/// The starts of the calls of the native code in a match, which fails.
fn starts(pattern: &str, options: u32, subject: &[u8], moptions: u32) -> Vec<(usize, usize)> {
    let code = compile(pattern.as_bytes(), options, None).unwrap();
    let prog = Program::build(&code.real_code()).unwrap();
    let seen = Arc::new(Mutex::new(Vec::new()));
    assert!(code.set_native(NativeCode::new(&prog, Box::new(Starts(seen.clone())))));
    let mut data = MatchData::from_pattern(&code);
    let rc = match_pattern(&code, subject, 0, moptions, &mut data, None);
    assert_eq!(rc, PCRE2_ERROR_NOMATCH);
    let seen = seen.lock().unwrap().clone();
    seen
}

#[test]
fn the_native_code_gets_the_starts_that_it_may_try_by_itself() {
    let no_opt = PCRE2_NO_START_OPTIMIZE;
    // All the starts but the one at the end of the subject.
    assert_eq!(starts(r"\w*\d", no_opt, b"abcdef", 0), [(0, 5), (6, 6)]);
    // The minimum length of 3.
    assert_eq!(starts(r"\w\w\d", 0, b"abcdef", 0), [(0, 3)]);
    // The required code unit, after the first one or at the start.
    assert_eq!(starts(r"a\w*9", 0, b"aaa9aa", 0), [(0, 2)]);
    assert_eq!(starts(r"\w9", 0, b"aaa9aa", 0), [(0, 3)]);
    // The native code skips runs at the start of the pattern by itself.
    assert_eq!(starts(r"\w*9", 0, b"aaa9aa", 0), [(0, 3)]);
    // One start at a time.
    assert_eq!(
        starts(r"\w+\d", PCRE2_FIRSTLINE, b"abc", 0),
        [(0, 0), (1, 1)]
    );
    assert_eq!(starts(r"\w+\d", 0, b"abc", PCRE2_ANCHORED), [(0, 0)]);
    let at_start = starts(r"\w*\d", no_opt, b"abc", PCRE2_NOTEMPTY_ATSTART);
    assert_eq!(at_start, [(0, 0), (1, 2), (3, 3)]);
}

#[test]
fn the_native_code_gets_the_limits_of_the_match() {
    let (code, calls) = with_literal("ab", PCRE2_NO_START_OPTIMIZE, "ab", 0);
    let mut data = MatchData::from_pattern(&code);
    let mut context = MatchContext::new();
    // Each try counts from 0, so a limit of 1 lets all five pass.
    context.set_match_limit(1);
    let rc = match_pattern(&code, b"xxxxab", 0, 0, &mut data, Some(&context));
    assert_eq!((rc, calls.load(Ordering::Relaxed)), (1, 5));
    // The native code gets the limit.
    context.set_match_limit(0);
    let rc = match_pattern(&code, b"ab", 0, 0, &mut data, Some(&context));
    assert_eq!(
        (rc, calls.load(Ordering::Relaxed)),
        (PCRE2_ERROR_MATCHLIMIT, 6)
    );
}

#[test]
fn partial_and_no_jit_matches_leave_the_native_code_out() {
    let (code, calls) = with_literal("ab", 0, "zz", 0);
    let mut data = MatchData::from_pattern(&code);
    let rc = match_pattern(&code, b"xa", 0, PCRE2_PARTIAL_HARD, &mut data, None);
    assert_eq!(rc, PCRE2_ERROR_PARTIAL);
    assert_eq!(
        match_pattern(&code, b"ab", 0, PCRE2_NO_JIT, &mut data, None),
        1
    );
    assert_eq!(calls.load(Ordering::Relaxed), 0);
    // The budget of work, the function that stops a match and the memory
    // of failures are counted by the interpreter alone.
    let mut context = MatchContext::new();
    context.set_work_limit(1000);
    let rc = match_pattern(&code, b"xa", 0, 0, &mut data, Some(&context));
    let mut context = MatchContext::new();
    context.set_interrupt(Some(Arc::new(|| 0)));
    let rc2 = match_pattern(&code, b"xa", 0, 0, &mut data, Some(&context));
    let mut context = MatchContext::new();
    context.set_failure_memory(1024);
    let rc3 = match_pattern(&code, b"xa", 0, 0, &mut data, Some(&context));
    assert_eq!([rc, rc2, rc3], [PCRE2_ERROR_NOMATCH; 3]);
    assert_eq!(calls.load(Ordering::Relaxed), 0);
    // A copy of a pattern has no native code, as with JIT code.
    let copy = code.clone();
    assert!(code.has_native() && !copy.has_native());
}

/// A try that pushes points until the buffer stops growing.
struct Deep;

impl Native for Deep {
    fn attempt(&self, at: &mut Attempt<'_>) -> i32 {
        let mut top = at.base;
        for depth in 1..=1 << 20 {
            if let Err(rc) = at.frames.room(depth, top, 4) {
                return rc;
            }
            let words = &mut at.frames.words()[top..top + 4];
            words.iter_mut().for_each(|w| w.set_whole(depth));
            top += 4;
        }
        NATIVE_NOMATCH
    }
}

#[test]
fn points_of_native_code_stop_at_the_heap_limit() {
    let code = compile(b"(a)b", 0, None).unwrap();
    let prog = Program::build(&code.real_code()).unwrap();
    assert!(code.set_native(NativeCode::new(&prog, Box::new(Deep))));
    let mut data = MatchData::from_pattern(&code);
    let mut context = MatchContext::new();
    context.set_heap_limit(100);
    let rc = match_pattern(&code, b"ab", 0, 0, &mut data, Some(&context));
    assert_eq!(rc, PCRE2_ERROR_HEAPLIMIT);
}

#[test]
fn native_code_gets_valid_utf_and_starts_at_characters() {
    let run = |options, subject: &[u8], start, match_options| {
        // The first pattern has a first code unit and the second one has
        // none, so that each start is a try.
        ["é€", "(?:x?)é€"].map(|pattern| {
            let (code, calls) = with_literal(pattern, options, "é€", 0);
            let mut data = MatchData::from_pattern(&code);
            let rc = match_pattern(&code, subject, start, match_options, &mut data, None);
            let found = (rc > 0).then(|| data.ovector()[0]);
            (rc, found, calls.load(Ordering::Relaxed) > 0)
        })
    };
    let text = "λé é€ λ".as_bytes();
    let invalid = [text, b"\xff"].concat();
    let both = PCRE2_UTF | PCRE2_MATCH_INVALID_UTF;
    for options in [PCRE2_UTF, both] {
        assert_eq!(run(options, text, 0, 0), [(1, Some(5), true); 2]);
        assert_eq!(run(options, text, 2, 0), [(1, Some(5), true); 2]);
        let no_check = run(options, text, 0, PCRE2_NO_UTF_CHECK);
        assert_eq!(no_check, [(1, Some(5), true); 2]);
    }
    // Only the interpreter takes invalid UTF and a start inside a character.
    let error = (PCRE2_ERROR_UTF8_ERR21, None, false);
    assert_eq!(run(PCRE2_UTF, &invalid, 0, 0), [error; 2]);
    assert_eq!(run(both, &invalid, 0, 0), [(1, Some(5), false); 2]);
    let error = (PCRE2_ERROR_BADUTFOFFSET, None, false);
    assert_eq!(run(PCRE2_UTF, text, 1, 0), [error; 2]);
    assert_eq!(run(both, text, 1, 0), [(1, Some(5), false); 2]);
}
