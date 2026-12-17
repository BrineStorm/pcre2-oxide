// Compiles a pattern and searches a subject with both matchers. The library
// must neither panic nor run past its limits on any input.

#![no_main]

mod common;

use libfuzzer_sys::fuzz_target;
use pcre2_oxide::raw::{
    compile, dfa_match, match_pattern, next_match, CodeUnit, MatchData, PCRE2_DFA_RESTART,
    PCRE2_ERROR_PARTIAL,
};

fn run<U: CodeUnit>(input: &common::Input<'_>) {
    let Ok(code) = compile(&input.text::<U>(0), input.compile_options, None) else {
        return;
    };
    let subject = input.text::<U>(1);
    let options = input.match_options;
    let context = input.context();
    let mut data = MatchData::new(32);

    // A few matches of a global search.
    let mut next = Some((input.start(&subject), options));
    for _ in 0..4 {
        let Some((start, options)) = next else {
            break;
        };
        let rc = match_pattern(&code, &subject, start, options, &mut data, Some(&context));
        let pairs = usize::try_from(rc).unwrap_or(0);
        let mut set = data.ovector()[..2 * pairs].iter();
        assert!(set.all(|&offset| offset <= subject.len() || offset == usize::MAX));
        next = next_match(&data, &code, &subject).map(|(start, more)| (start, options | more));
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
