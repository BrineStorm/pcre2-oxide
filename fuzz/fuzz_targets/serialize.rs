// Damages a serialized pattern and reads it back. The check of the data
// refuses it or gives a pattern that both matchers can run. The original
// trusts the data.

#![no_main]

mod common;

use libfuzzer_sys::fuzz_target;
use pcre2_oxide::raw::{
    compile, dfa_match, match_pattern, serialize_decode, serialize_encode, CodeUnit, MatchData,
};

/// The size of the header and of the character tables. The pattern follows.
const BLOCK: usize = 16 + 1_088;

fn run<U: CodeUnit>(input: &common::Input<'_>) {
    let context = common::compile_context();
    let Ok(code) = compile(&input.text::<U>(0), input.compile_options, Some(&context)) else {
        return;
    };
    let mut data = serialize_encode(&[&code]).expect("a pattern to serialize");
    // Each change has an offset of two bytes and the new byte.
    for change in input.bytes(2).as_chunks::<3>().0 {
        let offset = usize::from(u16::from_le_bytes([change[0], change[1]]));
        let block = data.len() - BLOCK;
        data[BLOCK + offset % block] = change[2];
    }
    let Ok(codes) = serialize_decode::<U>(&data, 1) else {
        return;
    };
    let subject = input.text::<U>(1);
    let start = input.start(&subject);
    let options = input.match_options;
    let context = input.context();
    let mut results = MatchData::new(32);
    for code in &codes {
        let context = Some(&context);
        match_pattern(code, &subject, start, options, &mut results, context);
        let space = &mut [0; 1_000];
        dfa_match(code, &subject, start, options, &mut results, context, space);
    }
}

fuzz_target!(|data: &[u8]| {
    if let Some(input) = common::split(data, 3) {
        in_its_width!(run, input);
    }
});
