// Compiles a pattern and searches a subject with both matchers. The library
// must neither panic nor run past its limits on any input.

#![no_main]

mod common;

use libfuzzer_sys::fuzz_target;
use pcre2_oxide::raw::{compile, dfa_match, match_pattern, MatchData};

fuzz_target!(|data: &[u8]| {
    let Some(input) = common::split(data, 2) else {
        return;
    };
    let pattern = input.parts[0];
    let subject = input.parts.get(1).copied().unwrap_or_default();
    let Ok(code) = compile(pattern, input.compile_options, None) else {
        return;
    };
    let context = common::context();
    let mut match_data = MatchData::new(32);
    match_pattern(
        &code,
        subject,
        0,
        input.match_options,
        &mut match_data,
        Some(&context),
    );
    let mut workspace = [0i32; 1_000];
    dfa_match(
        &code,
        subject,
        0,
        input.match_options,
        &mut match_data,
        Some(&context),
        &mut workspace,
    );
});
