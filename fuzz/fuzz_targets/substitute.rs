// Replaces the matches of a pattern in a subject. The replacement syntax has
// its own parser, so it gets a target of its own.

#![no_main]

mod common;

use libfuzzer_sys::fuzz_target;
use pcre2_oxide::raw::{compile, substitute};

fuzz_target!(|data: &[u8]| {
    let Some(input) = common::split(data, 3) else {
        return;
    };
    let pattern = input.parts[0];
    let replacement = input.parts.get(1).copied().unwrap_or_default();
    let subject = input.parts.get(2).copied().unwrap_or_default();
    let Ok(code) = compile(pattern, input.compile_options, None) else {
        return;
    };
    let context = common::context();
    let mut buffer = [0u8; 4_096];
    let mut length = buffer.len();
    substitute(
        &code,
        subject,
        0,
        input.match_options,
        None,
        Some(&context),
        replacement,
        &mut buffer,
        &mut length,
    );
});
