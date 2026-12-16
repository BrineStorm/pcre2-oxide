// Searches with a work limit and with a function that stops the search. They
// are additions of the port. A limit gives the result of the search without
// it or the error for the limit, and it never gives another result.

#![no_main]

mod common;

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use libfuzzer_sys::fuzz_target;
use pcre2_oxide::raw::{
    compile, dfa_match, match_pattern, substitute, MatchContext, MatchData, PCRE2_ERROR_PARTIAL,
    PCRE2_ERROR_TIMEOUT, PCRE2_ERROR_WORKLIMIT,
};

fn context() -> MatchContext {
    let mut context = common::context();
    // Each search runs many times.
    context.set_match_limit(2_000);
    context
}

/// A result code with the offsets or the text of the result.
type Found = (i32, Vec<usize>, Vec<u8>);

fn found(rc: i32, data: &MatchData) -> Found {
    let pairs = match rc {
        PCRE2_ERROR_PARTIAL => 1,
        rc => rc.max(0) as usize,
    };
    (rc, data.ovector()[..2 * pairs].to_vec(), Vec::new())
}

fn check(mut run: impl FnMut(&MatchContext) -> Found) {
    let plain = run(&context());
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
}

fuzz_target!(|data: &[u8]| {
    let Some(input) = common::split(data, 3) else {
        return;
    };
    let pattern = input.parts[0];
    let replacement = input.parts.get(1).copied().unwrap_or_default();
    let subject = input.parts.get(2).copied().unwrap_or_default();
    let options = input.match_options;
    let Ok(code) = compile(pattern, input.compile_options, None) else {
        return;
    };
    let mut match_data = MatchData::new(32);
    check(|context| {
        let rc = match_pattern(&code, subject, 0, options, &mut match_data, Some(context));
        found(rc, &match_data)
    });
    check(|context| {
        let space = &mut [0; 1_000];
        let context = Some(context);
        let rc = dfa_match(&code, subject, 0, options, &mut match_data, context, space);
        found(rc, &match_data)
    });
    check(|context| {
        let mut buffer = vec![0; 1_024];
        let mut length = buffer.len();
        let rc = substitute(
            &code,
            subject,
            0,
            options,
            None,
            Some(context),
            replacement,
            &mut buffer,
            &mut length,
        );
        buffer.truncate(if rc < 0 { 0 } else { length });
        (rc, vec![length], buffer)
    });
});
