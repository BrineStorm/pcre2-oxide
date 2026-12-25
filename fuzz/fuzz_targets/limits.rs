// Searches with a work limit, with a function that stops the search and with
// a memory of failures. They are additions of the port. A limit gives the
// result of the search without it or the error for the limit, and it never
// gives another result. The memory only lets a search go further before it
// comes to a limit.

#![no_main]

mod common;

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use common::Input;
use libfuzzer_sys::fuzz_target;
use pcre2_oxide::raw::{
    compile, dfa_match, match_pattern, substitute, CodeUnit, MatchContext, MatchData,
    PCRE2_ERROR_DEPTHLIMIT, PCRE2_ERROR_HEAPLIMIT, PCRE2_ERROR_MATCHLIMIT, PCRE2_ERROR_PARTIAL,
    PCRE2_ERROR_TIMEOUT, PCRE2_ERROR_WORKLIMIT, PCRE2_SUBSTITUTE_EXTENDED, PCRE2_SUBSTITUTE_GLOBAL,
    PCRE2_SUBSTITUTE_LITERAL, PCRE2_SUBSTITUTE_MATCHED, PCRE2_SUBSTITUTE_OVERFLOW_LENGTH,
    PCRE2_SUBSTITUTE_REPLACEMENT_ONLY, PCRE2_SUBSTITUTE_UNKNOWN_UNSET,
    PCRE2_SUBSTITUTE_UNSET_EMPTY,
};

const SUBSTITUTE_OPTIONS: u32 = PCRE2_SUBSTITUTE_GLOBAL
    | PCRE2_SUBSTITUTE_EXTENDED
    | PCRE2_SUBSTITUTE_UNSET_EMPTY
    | PCRE2_SUBSTITUTE_UNKNOWN_UNSET
    | PCRE2_SUBSTITUTE_OVERFLOW_LENGTH
    | PCRE2_SUBSTITUTE_LITERAL
    | PCRE2_SUBSTITUTE_MATCHED
    | PCRE2_SUBSTITUTE_REPLACEMENT_ONLY;

/// A result code with the offsets or the text of the result.
type Found<U> = (i32, Vec<usize>, Vec<U>);

fn found<U: CodeUnit>(rc: i32, data: &MatchData<U>) -> Found<U> {
    let pairs = match rc {
        PCRE2_ERROR_PARTIAL => 1,
        rc => rc.max(0) as usize,
    };
    (rc, data.ovector()[..2 * pairs].to_vec(), Vec::new())
}

fn check<U: CodeUnit>(input: &Input<'_>, mut run: impl FnMut(&MatchContext<U>) -> Found<U>) {
    let plain = check_stops(input, 0, &mut run);
    // A small memory also gets full.
    let kibibytes = 1 + u32::from(input.callout) % 5;
    let remembered = check_stops(input, kibibytes, &mut run);
    let limits = [
        PCRE2_ERROR_MATCHLIMIT,
        PCRE2_ERROR_DEPTHLIMIT,
        PCRE2_ERROR_HEAPLIMIT,
        PCRE2_ERROR_WORKLIMIT,
    ];
    if plain == remembered || limits.contains(&remembered.0) {
        return;
    }
    // The memory went further than the limit. A search without it and with
    // a higher limit has to give the same result.
    let mut context = input.context();
    context.set_match_limit(1_000_000);
    let further = run(&context);
    assert!(
        further == remembered || limits.contains(&further.0),
        "{remembered:?} with {kibibytes} KiB, plain {plain:?}, further {further:?}"
    );
}

/// Compares the stopped searches with the plain one and gives its result.
fn check_stops<U: CodeUnit>(
    input: &Input<'_>,
    kibibytes: u32,
    run: &mut impl FnMut(&MatchContext<U>) -> Found<U>,
) -> Found<U> {
    let context = || {
        let mut context = input.context();
        // Each search runs many times.
        context.set_match_limit(2_000);
        context.set_failure_memory(kibibytes);
        context.set_failure_memory_start(0);
        context
    };
    let plain = run(&context());
    if plain.0 == PCRE2_ERROR_WORKLIMIT {
        return plain;
    }
    let mut stops = |limit| {
        let mut context = context();
        context.set_work_limit(limit);
        let result = run(&context);
        let stopped = result.0 == PCRE2_ERROR_WORKLIMIT;
        assert!(
            stopped || result == plain,
            "{limit}: {result:?}, plain {plain:?}"
        );
        stopped
    };
    let mut high = 1;
    while stops(high) {
        high *= 4;
    }
    let mut low = 0;
    while low < high {
        let middle = (low + high) / 2;
        if stops(middle) {
            low = middle + 1;
        } else {
            high = middle;
        }
    }
    assert!((0..high.min(4)).all(&mut stops), "a limit below {high}");
    assert!(!stops(high + 1), "a limit above {high}");

    // The function counts its calls. Then it stops the last one of them.
    let mut watched = |last| {
        let calls = Arc::new(AtomicU64::new(0));
        let seen = Arc::clone(&calls);
        let mut context = context();
        context.set_interrupt(Some(Arc::new(move || {
            if seen.fetch_add(1, Ordering::Relaxed) + 1 >= last {
                PCRE2_ERROR_TIMEOUT
            } else {
                0
            }
        })));
        (run(&context), calls.load(Ordering::Relaxed))
    };
    let (result, calls) = watched(u64::MAX);
    assert_eq!(result, plain, "with a function");
    if calls > 0 {
        let (result, stopped) = watched(calls);
        assert_eq!((result.0, stopped), (PCRE2_ERROR_TIMEOUT, calls));
    }
    assert_eq!(run(&context()), plain, "after the stopped searches");
    plain
}

fn run<U: CodeUnit>(input: &Input<'_>) {
    let context = common::compile_context();
    let Ok(code) = compile(&input.text::<U>(0), input.compile_options, Some(&context)) else {
        return;
    };
    let replacement = input.text::<U>(1);
    let subject = input.text::<U>(2);
    let start = input.start(&subject);
    // The matchers refuse the options of a substitution.
    let options = input.match_options & !SUBSTITUTE_OPTIONS;
    let mut data = MatchData::new(32);
    check(input, |context| {
        let rc = match_pattern(&code, &subject, start, options, &mut data, Some(context));
        found(rc, &data)
    });
    check(input, |context| {
        let space = &mut [0; 1_000];
        let context = Some(context);
        let rc = dfa_match(&code, &subject, start, options, &mut data, context, space);
        found(rc, &data)
    });
    check(input, |context| {
        let mut buffer = vec![U::default(); 1_024];
        let mut length = buffer.len();
        let rc = substitute(
            &code,
            &subject,
            start,
            input.match_options,
            None,
            Some(context),
            &replacement,
            &mut buffer,
            &mut length,
        );
        buffer.truncate(if rc < 0 { 0 } else { length });
        (rc, vec![length], buffer)
    });
}

fuzz_target!(|data: &[u8]| {
    if let Some(input) = common::split(data, 3) {
        in_its_width!(run, input);
    }
});
