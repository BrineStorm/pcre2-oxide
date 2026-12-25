// Compiles a pattern and searches a subject with both matchers. The library
// must neither panic nor run past its limits on any input.

#![no_main]

mod common;

use libfuzzer_sys::fuzz_target;
use pcre2_oxide::raw::{
    compile, dfa_match, match_pattern, next_match, CodeUnit, MatchData, PCRE2_DFA_RESTART,
    PCRE2_DFA_SHORTEST, PCRE2_ERROR_PARTIAL,
};

fn run<U: CodeUnit>(input: &common::Input<'_>) {
    let context = common::compile_context();
    let Ok(code) = compile(&input.text::<U>(0), input.compile_options, Some(&context)) else {
        return;
    };
    let subject = input.text::<U>(1);
    let options = input.match_options;
    let context = input.context();
    let mut data = MatchData::new(32);

    // A few matches of a global search.
    let mut next = Some((input.start(&subject), 0));
    for _ in 0..4 {
        let Some((start, more)) = next else {
            break;
        };
        // This matcher refuses the options of the other one.
        let options = options & !(PCRE2_DFA_RESTART | PCRE2_DFA_SHORTEST) | more;
        let rc = match_pattern(&code, &subject, start, options, &mut data, Some(&context));
        let pairs = match rc {
            // More groups than pairs.
            0 => data.ovector().len() / 2,
            PCRE2_ERROR_PARTIAL => 1,
            rc => usize::try_from(rc).unwrap_or(0),
        };
        let mut set = data.ovector()[..2 * pairs].iter();
        assert!(set.all(|&offset| offset <= subject.len() || offset == usize::MAX));
        next = next_match(&data, &code, &subject);
    }

    let mut workspace = [0; 1_000];
    let mut search = |start, options| {
        let context = Some(&context);
        let space = &mut workspace;
        dfa_match(&code, &subject, start, options, &mut data, context, space)
    };
    if search(input.start(&subject), options) == PCRE2_ERROR_PARTIAL {
        search(0, options | PCRE2_DFA_RESTART);
    }
}

fuzz_target!(|data: &[u8]| {
    if let Some(input) = common::split(data, 2) {
        in_its_width!(run, input);
    }
});
