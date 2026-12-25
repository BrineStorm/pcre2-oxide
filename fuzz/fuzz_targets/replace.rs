// Replaces the matches of a pattern in a subject. The replacement syntax has
// its own parser, so it gets a target of its own.

#![no_main]

mod common;

use libfuzzer_sys::fuzz_target;
use pcre2_oxide::raw::{compile, substitute, CodeUnit, PCRE2_ERROR_NOMEMORY};

fn run<U: CodeUnit>(input: &common::Input<'_>) {
    let context = common::compile_context();
    let Ok(code) = compile(&input.text::<U>(0), input.compile_options, Some(&context)) else {
        return;
    };
    let replacement = input.text::<U>(1);
    let subject = input.text::<U>(2);
    let replaced = |size: usize| {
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
        buffer.truncate(if rc < 0 { 0 } else { length });
        (rc, buffer)
    };
    // The small buffer is too short for most results.
    let (large, small) = (replaced(4_096), replaced(8));
    if large.0 < 0 {
        assert!(small.0 < 0, "{} and {}", large.0, small.0);
    } else if small.0 == PCRE2_ERROR_NOMEMORY {
        // A callout can take a replacement back after it was written.
        assert!(large.1.len() >= 8 || input.callout != 0, "{}", large.0);
    } else {
        assert!(small == large, "{} and {}", large.0, small.0);
    }
}

fuzz_target!(|data: &[u8]| {
    if let Some(input) = common::split(data, 3) {
        in_its_width!(run, input);
    }
});
