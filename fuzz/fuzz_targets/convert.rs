// Converts a glob or a POSIX pattern and compiles the result.

#![no_main]

mod common;

use libfuzzer_sys::fuzz_target;
use pcre2_oxide::raw::{compile, pattern_convert, CodeUnit, PCRE2_CONVERT_NO_UTF_CHECK};

fn run<U: CodeUnit>(input: &common::Input<'_>) {
    // The match options are free here and choose the kind of pattern. The
    // promise of valid UTF is left out, as in common.rs.
    let options = input.match_options & !PCRE2_CONVERT_NO_UTF_CHECK;
    if let Ok(pattern) = pattern_convert(&input.text::<U>(0), options, None) {
        let _ = compile(&pattern, input.compile_options, None);
    }
}

fuzz_target!(|data: &[u8]| {
    if let Some(input) = common::split(data, 1) {
        in_its_width!(run, input);
    }
});
