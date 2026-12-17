// Replaces the matches of a pattern in a subject. The replacement syntax has
// its own parser, so it gets a target of its own.

#![no_main]

mod common;

use libfuzzer_sys::fuzz_target;
use pcre2_oxide::raw::{compile, substitute, CodeUnit};

fn run<U: CodeUnit>(input: &common::Input<'_>) {
    let Ok(code) = compile(&input.text::<U>(0), input.compile_options, None) else {
        return;
    };
    let replacement = input.text::<U>(1);
    let subject = input.text::<U>(2);
    // The small buffer is too short for most results.
    for size in [4_096, 8] {
        let mut buffer = vec![U::default(); size];
        let mut length = size;
        let rc = substitute(
            &code,
            &subject,
            input.start(&subject),
            input.match_options,
            None,
            Some(&input.context()),
            &replacement,
            &mut buffer,
            &mut length,
        );
        assert!(rc < 0 || length < size, "{length} units in {size}");
    }
}

fuzz_target!(|data: &[u8]| {
    if let Some(input) = common::split(data, 3) {
        in_its_width!(run, input);
    }
});
