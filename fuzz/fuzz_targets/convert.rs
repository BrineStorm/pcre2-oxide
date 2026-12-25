// Converts a glob or a POSIX pattern and compiles the result.

#![no_main]

mod common;

use libfuzzer_sys::fuzz_target;
use pcre2_oxide::raw::{compile, pattern_convert, CodeUnit, ConvertContext};

fn run<U: CodeUnit>(input: &common::Input<'_>) {
    // The match options are free here and choose the kind of pattern. The
    // start offset is free too and chooses the characters of a glob. A
    // character that is not allowed leaves the one of the system.
    let mut context = ConvertContext::new();
    let [escape, separator] = input.start.to_le_bytes();
    context.set_glob_escape(escape.into());
    context.set_glob_separator(b"/\\."[usize::from(separator % 3)].into());
    let options = input.match_options;
    if let Ok(pattern) = pattern_convert(&input.text::<U>(0), options, Some(&context)) {
        let context = common::compile_context();
        let _ = compile(&pattern, input.compile_options, Some(&context));
    }
}

fuzz_target!(|data: &[u8]| {
    if let Some(input) = common::split(data, 1) {
        in_its_width!(run, input);
    }
});
